use crate::anyc::{self, row_map, Rows};
use crate::blob::{self, Blob};
use crate::flow::{self, Flow};
use crate::shapes::{self, MAX_SHAPES};
use crate::shelf;
use crate::squeeze;
use crate::{Error, Result};
use rand::Rng;
use sha2::Digest;
use rusqlite::types::Value as Sql;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Params, TransactionBehavior};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod approval;
mod review;
use approval::{stamp, unstamp, Said};

/// Seconds a claim lasts after the last sign of life of its agent (claim, `set_step`, or its chat long-polling the inbox): the
/// value of ANYFEEDBACK_CLAIM_TTL when it is a positive number, 900 otherwise.
pub fn claim_ttl() -> f64 {
    std::env::var("ANYFEEDBACK_CLAIM_TTL").ok().and_then(|v| v.parse::<f64>().ok()).filter(|v| *v > 0.0).unwrap_or(900.0)
}
/// Seconds a chat counts as listening after it last long-polled the inbox (see `Store::hear`).
pub const LISTEN_TTL: f64 = 40.0;
/// Most chats `Store::hear` remembers at once; while that many are remembered, a new chat is not recorded.
pub const HEARD_MAX: usize = 1000;
pub const MAX_FLOW_FILES: usize = 5000;
const LIVE: &str = "v.deleted_at IS NULL AND NOT EXISTS (SELECT 1 FROM files t WHERE t.id=v.file_id AND t.deleted_at IS NOT NULL)";
pub const MIN_FLOW_FILE_BYTES: u64 = 4096;
pub const TRASH_TTL: f64 = 14.0 * 86400.0;
pub const MAX_VERSIONS: i64 = 20;
const HELD: &str = "c.canvas_id=v.id AND c.parent_id IS NULL AND c.state IN ('claimed','doing') AND MAX(COALESCE(c.claimed_at, 0), COALESCE(c.step_at, 0), \
                    COALESCE((SELECT MAX(r.created_at) FROM comments r WHERE r.parent_id=c.id AND r.author='agent'), 0)) > ?2";
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT);
CREATE TABLE IF NOT EXISTS canvases (
  id TEXT PRIMARY KEY, title TEXT, chat_id TEXT, chat_label TEXT,
  status_text TEXT DEFAULT '', status_artboards TEXT DEFAULT '[]', status_until REAL DEFAULT 0,
  next_number INTEGER DEFAULT 1, created_at REAL, flow_dir TEXT);
CREATE TABLE IF NOT EXISTS artboards (
  id TEXT PRIMARY KEY, canvas_id TEXT, label TEXT, html TEXT, state TEXT, rev INTEGER,
  width INTEGER, height INTEGER, pos INTEGER, updated_at REAL, x REAL, y REAL);
CREATE TABLE IF NOT EXISTS links (canvas_id TEXT, key TEXT, artboard_id TEXT, selector TEXT);
CREATE TABLE IF NOT EXISTS comments (
  id INTEGER PRIMARY KEY AUTOINCREMENT, canvas_id TEXT, artboard_id TEXT, parent_id INTEGER,
  number INTEGER, anchor TEXT, text TEXT, author TEXT, files TEXT DEFAULT '[]',
  state TEXT, claimed_by TEXT, claimed_at REAL, reason TEXT, created_at REAL, seq INTEGER DEFAULT 0, meta TEXT DEFAULT '{}', delivered_at REAL);
CREATE INDEX IF NOT EXISTS comments_on_canvas ON comments(canvas_id);
DROP INDEX IF EXISTS comments_canvas;
CREATE TABLE IF NOT EXISTS comments_canvas (closed INTEGER);
CREATE INDEX IF NOT EXISTS comments_state ON comments(canvas_id, state, parent_id, created_at);
CREATE INDEX IF NOT EXISTS comments_claimed ON comments(claimed_at) WHERE state='claimed';
CREATE INDEX IF NOT EXISTS comments_parent ON comments(parent_id) WHERE parent_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS comments_by ON comments(claimed_by) WHERE claimed_by IS NOT NULL;
CREATE INDEX IF NOT EXISTS canvases_chat ON canvases(chat_id);
CREATE INDEX IF NOT EXISTS artboards_updated ON artboards(canvas_id, updated_at);
CREATE TABLE IF NOT EXISTS files (id TEXT PRIMARY KEY, title TEXT, chat_id TEXT, created_at REAL);
CREATE TABLE IF NOT EXISTS folders (id TEXT PRIMARY KEY, name TEXT, created_at REAL);
CREATE TABLE IF NOT EXISTS blobs (sha TEXT PRIMARY KEY, mime TEXT, data BLOB);
CREATE TABLE IF NOT EXISTS refs (artboard_id TEXT, sha TEXT, PRIMARY KEY (artboard_id, sha));
CREATE INDEX IF NOT EXISTS refs_sha ON refs(sha);
CREATE TABLE IF NOT EXISTS versions (artboard_id TEXT, rev INTEGER, at REAL, html TEXT, PRIMARY KEY (artboard_id, rev));
CREATE TRIGGER IF NOT EXISTS versions_ref AFTER DELETE ON versions BEGIN DELETE FROM refs WHERE artboard_id='v:'||OLD.artboard_id||':'||OLD.rev; END;
CREATE TABLE IF NOT EXISTS approvals (canvas_id TEXT, artboard_id TEXT, rev INTEGER, at REAL, author TEXT, words TEXT, comment_id INTEGER, PRIMARY KEY (canvas_id, artboard_id));
CREATE TABLE IF NOT EXISTS imported (canvas_id TEXT, artboard_id TEXT, PRIMARY KEY (canvas_id, artboard_id));
CREATE TRIGGER IF NOT EXISTS imported_over AFTER INSERT ON approvals BEGIN DELETE FROM imported WHERE canvas_id=NEW.canvas_id AND artboard_id=NEW.artboard_id; END;
CREATE TRIGGER IF NOT EXISTS imported_gone AFTER DELETE ON canvases BEGIN DELETE FROM imported WHERE canvas_id=OLD.id; END;
CREATE TRIGGER IF NOT EXISTS approvals_gone AFTER DELETE ON canvases BEGIN DELETE FROM approvals WHERE canvas_id=OLD.id; END;
CREATE TRIGGER IF NOT EXISTS dated_new AFTER INSERT ON canvases BEGIN INSERT OR IGNORE INTO meta VALUES ('dated:'||NEW.id, '1'); END;
CREATE TRIGGER IF NOT EXISTS dated_gone AFTER DELETE ON canvases BEGIN DELETE FROM meta WHERE k='dated:'||OLD.id; END;
CREATE TRIGGER IF NOT EXISTS versions_gone AFTER DELETE ON artboards BEGIN DELETE FROM versions WHERE artboard_id=OLD.id; END;
";

/// Return the file extension of image media type `mime`: png, jpg, webp or gif, and "bin" for any other.
fn ext_of(mime: &str) -> &'static str {
    match mime { "image/png" => "png", "image/jpeg" => "jpg", "image/webp" => "webp", "image/gif" => "gif", _ => "bin" }
}

pub struct Store {
    path: PathBuf,
    wal: bool,
    flows: Mutex<HashMap<String, (Option<Vec<(PathBuf, shelf::Stat)>>, Flow)>>,
    turns: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    reader: Mutex<Option<Connection>>,
    files: Mutex<Option<(i64, String, bool, Value)>>,
    heard: Mutex<HashMap<String, f64>>,
    arrivals: Mutex<HashMap<String, Arrivals>>,
    troubles: Mutex<HashMap<(String, String), (Value, String)>>,
}

struct Arrivals {
    list: Vec<Value>,
    stopped: bool,
    again: bool,
    until: f64,
}

const ARRIVAL_TTL: f64 = 20.0;
const MAX_ARRIVALS: usize = 500;

/// Return the current time in seconds since the epoch.
pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Return a random lowercase alphanumeric id of 8 characters.
pub fn new_id() -> String {
    const CH: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut r = rand::thread_rng();
    (0..8).map(|_| CH[r.gen_range(0..CH.len())] as char).collect()
}

/// Serializes the handovers of this process, so two of them never release the same artboard.
static HANDOVER: Mutex<()> = Mutex::new(());

/// Return (canvas id, artboard id) of every artboard in `list`, `pages` of a release or of `Store::handover_plan`, sorted.
fn named(list: &Value) -> Vec<(String, String)> {
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    let mut out: Vec<(String, String)> = list.as_array().into_iter().flatten()
        .flat_map(|p| p["artboards"].as_array().into_iter().flatten().map(move |a| (text(&p["canvas_id"]), text(if a.is_object() { &a["id"] } else { a })))).collect();
    out.sort();
    out
}

/// Return whether a release whose comment is in `state` ended: the agent finished it or gave it up. An answer alone does not end it.
fn ended(state: &str) -> bool {
    ["resolved", "delivered", "failed"].contains(&state)
}

/// Add a top-level comment (see `Store::add_comment_with`) inside the open transaction `tx` and return its id; fail with
/// `NotFound` for an unknown canvas.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_arguments)]
fn insert_comment(tx: &Connection, canvas_id: &str, artboard_id: Option<&str>, anchor: &Value, text: &str, author: &str, held: bool, meta: &Value, key: Option<&str>) -> Result<i64> {
    let n: i64 = tx.query_row("SELECT next_number FROM canvases WHERE id=?", params![canvas_id], |r| r.get(0)).optional()?
        .ok_or_else(|| Error::NotFound(canvas_id.into()))?;
    tx.execute("UPDATE canvases SET next_number=? WHERE id=?", params![n + 1, canvas_id])?;
    let seq = next_seq(tx)?;
    let meta = if meta.is_object() { meta.to_string() } else { "{}".into() };
    tx.execute("INSERT INTO comments (canvas_id, artboard_id, number, anchor, text, author, state, created_at, seq, meta, sent) VALUES (?,?,?,?,?,?,?,?,?,?,?)",
               params![canvas_id, artboard_id, n, anchor.to_string(), text, author, if held { "held" } else { "open" }, now(), seq, meta, key])?;
    Ok(tx.last_insert_rowid())
}

/// Return the id of the comment or reply a page already sent under `key`, or None without a key or when none came.
fn sent_as(db: &Connection, key: Option<&str>) -> Result<Option<i64>> {
    let Some(k) = key else { return Ok(None) };
    Ok(db.query_row("SELECT id FROM comments WHERE sent=?", params![k], |r| r.get(0)).optional()?)
}

/// Add a reply by `author` under the comment `parent`, listing the JSON `files`, and return its id.
fn insert_reply(tx: &Connection, parent: &Value, text: &str, author: &str, files: &str, key: Option<&str>) -> Result<i64> {
    tx.execute("INSERT INTO comments (canvas_id, artboard_id, parent_id, number, anchor, text, author, files, state, created_at, sent) \
                VALUES (?,?,?,?,'{}',?,?,?,'reply',?,?)",
               params![parent["canvas_id"].as_str(), parent["artboard_id"].as_str(), parent["id"].as_i64(), parent["number"].as_i64(), text, author, files, now(), key])?;
    Ok(tx.last_insert_rowid())
}

/// Send every top-level comment matching `where_` back to open with a fresh inbox sequence and return the id and the canvas of each.
fn reopen_rows(tx: &Connection, where_: &str, args: Vec<Sql>) -> Result<Vec<(i64, String)>> {
    let rows: Vec<(i64, String)> = {
        let mut q = tx.prepare(&format!("SELECT id, canvas_id FROM comments WHERE parent_id IS NULL AND {where_} ORDER BY id"))?;
        let r = q.query_map(params_from_iter(args), |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        r
    };
    for (id, _) in &rows {
        let seq = next_seq(tx)?;
        tx.execute("UPDATE comments SET state='open', claimed_by=NULL, claimed_at=NULL, delivered_at=NULL, meta=json_remove(CASE WHEN json_valid(meta) THEN meta ELSE '{}' END, '$.stopped'), seq=? WHERE id=?", params![seq, id])?;
    }
    Ok(rows)
}

/// Return the part of `text` around the first place it says `what` (in lower case), whatever the case of `text`: up to 60 characters
/// on each side, "…" where it was cut; None when it does not say it.
fn around(text: &str, what: &str) -> Option<String> {
    let low = text.to_lowercase();
    let at = low[..low.find(what)?].chars().count();
    let all: Vec<char> = text.chars().collect();
    let (from, to) = (at.saturating_sub(60).min(all.len()), (at + what.chars().count() + 60).min(all.len()));
    Some(format!("{}{}{}", if from > 0 { "…" } else { "" }, all[from..to].iter().collect::<String>().trim(), if to < all.len() { "…" } else { "" }))
}

/// Return the id of the version of `arts` that shows for screen `screen`: its chosen variant, or the screen itself.
pub(crate) fn lead(arts: &[Value], screen: &str) -> String {
    arts.iter().find(|a| a["group"] == screen && a["state"] == "chosen").and_then(|a| a["id"].as_str()).unwrap_or(screen).to_string()
}

/// Return what the AnyFeedback database `db` and the .anyc files `packed` keep that is no longer kept, as {database, canvases: how many were read, found, unread}, changing
/// nothing: `found` lists {in: "app" or the path of the .anyc, canvas, title, trash?, artboard, file, kind, field} for each text typed by a fill step (kind "fill", the
/// selector in `field`) and each saved session (kind "session"), without the text or the session, and `unread` {in, error} what could not be read. The
/// database is opened read-only, with no file made beside it unless the app is using it; a missing one counts as holding nothing.
pub fn stored_secrets(db: &Path, packed: &[PathBuf]) -> Result<Value> {
    let (mut found, mut unread, mut read) = (Vec::new(), Vec::new(), 0);
    let mut add = |at: &str, canvas: &str, title: &str, trash: bool, list: Vec<Value>| for mut x in list {
        (x["in"], x["canvas"], x["title"]) = (json!(at), json!(canvas), json!(title));
        if trash { x["trash"] = json!(true); }
        found.push(x);
    };
    if db.is_file() {
        let quoted = db.to_string_lossy().replace('\\', "/").replace('%', "%25").replace('?', "%3f").replace('#', "%23");
        let alone = !db.with_extension("db-wal").exists();
        let c = Connection::open_with_flags(format!("file:{}{quoted}?mode=ro{}", if quoted.starts_with('/') { "" } else { "/" }, if alone { "&immutable=1" } else { "" }),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI)?;
        let all = |sql: &str, p: &str| -> Result<Rows> {
            let mut st = c.prepare(sql)?;
            let rows = st.query_map(params![p], anyc::row_map)?.collect::<rusqlite::Result<Rows>>()?;
            Ok(rows)
        };
        for r in all("SELECT * FROM canvases WHERE ?1=?1", "")? {
            read += 1;
            let (cid, title, trash) = (s(&r, "id"), s(&r, "title"), r.get("deleted_at").is_some_and(|d| !d.is_null()));
            let dir = s(&r, "flow_dir");
            let files = if dir == shelf::APP {
                (|| -> Result<Vec<(String, Vec<u8>)>> {
                    let mut st = c.prepare("SELECT f.path, d.* FROM flow_files f JOIN flow_data d ON d.sha=f.sha WHERE f.canvas_id=?")?;
                    let mut rows = st.query(params![cid])?;
                    let mut out = Vec::new();
                    while let Some(r) = rows.next()? {
                        let rel: String = r.get(0)?;
                        if !flow::is_asset(&rel) { out.push((rel, shelf::data(&c, r)?)); }
                    }
                    Ok(out)
                })()
            } else if dir.is_empty() { Ok(Vec::new()) } else { flow::suspects(Path::new(&dir)).map_err(Error::from) };
            match files {
                Ok(f) => add("app", &cid, &title, trash, flow::secrets(&f)),
                Err(e) => unread.push(json!({"in": "app", "canvas": cid, "error": e.to_string()})),
            }
            for m in all("SELECT a.id, m.v FROM artboards a JOIN meta m ON m.k='source:'||a.id WHERE a.canvas_id=?", &cid)? {
                let mut list = flow::secrets(&[("source.json".into(), s(&m, "v").into_bytes())]);
                for x in &mut list { (x["artboard"], x["file"]) = (m["id"].clone(), Value::Null); }
                add("app", &cid, &title, trash, list);
            }
        }
    }
    for p in packed {
        let at = p.to_string_lossy().into_owned();
        match std::fs::read(p).map_err(Error::from).and_then(|b| anyc::unpack(&b)) {
            Ok(d) => for c in &d.canvases {
                read += 1;
                let files: Vec<(String, Vec<u8>)> = d.flow_files.iter().filter(|f| f["canvas_id"] == c["id"] && !flow::is_asset(&s(f, "path")))
                    .filter_map(|f| Some((s(f, "path"), d.assets.iter().find(|b| b.sha == s(f, "sha"))?.data.clone()))).collect();
                add(&at, &s(c, "id"), &s(c, "title"), false, flow::secrets(&files));
            },
            Err(e) => unread.push(json!({"in": at, "error": e.to_string()})),
        }
    }
    Ok(json!({"database": db.to_string_lossy(), "canvases": read, "found": found, "unread": unread}))
}

/// Delete in `db` canvas `id` with its artboards, their earlier versions, links, comments, images and every record kept of it or of them in `meta`, and return its id and
/// those of its artboards; the blobs nobody names any more stay for the caller to delete.
fn erase(db: &Connection, id: &str) -> Result<Vec<String>> {
    let mut gone = vec![id.to_string()];
    gone.extend(db.prepare("SELECT id FROM artboards WHERE canvas_id=?")?.query_map(params![id], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?);
    db.execute("DELETE FROM refs WHERE artboard_id IN (SELECT id FROM artboards WHERE canvas_id=?1 UNION SELECT 'c:'||id FROM comments WHERE canvas_id=?1)", params![id])?;
    db.execute("DELETE FROM meta WHERE k IN (SELECT k FROM (SELECT k, substr(k, instr(k, ':')+1) of FROM meta WHERE instr(k, ':')>0) WHERE of=?1 OR substr(of, 1, length(?1)+1)=?1||'/' \
                OR of IN (SELECT id FROM artboards WHERE canvas_id=?1))", params![id])?;
    for t in ["comments", "links", "artboards"] { db.execute(&format!("DELETE FROM {t} WHERE canvas_id=?1"), params![id])?; }
    db.execute("DELETE FROM canvases WHERE id=?1", params![id])?;
    Ok(gone)
}

/// The number, kept as the `user_version` of the database, of the format this version reads and writes.
const FORMAT: i64 = 2;

/// Return how many bytes this user may still write on the disk of the folder `dir`, or None when the system does not say.
#[cfg(windows)]
fn room(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    let ok = unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(free)
}

/// Return how many bytes this user may still write on the disk of the folder `dir`, or None when the system does not say.
#[cfg(unix)]
fn room(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    let ok = unsafe { libc::statvfs(path.as_ptr(), &mut s) } == 0;
    ok.then(|| s.f_bavail as u64 * s.f_frsize as u64)
}

/// Index, on each column that holds stored pages (see `crate::squeeze`), the base each names, and drop a base in the
/// transaction in which the last row naming it goes or changes.
const BASES: &str = "CREATE INDEX IF NOT EXISTS artboards_base ON artboards(substr(html,5,32)) WHERE typeof(html)='blob'; \
    CREATE TRIGGER IF NOT EXISTS artboards_base_gone AFTER DELETE ON artboards WHEN typeof(OLD.html)='blob' BEGIN DELETE FROM bases WHERE sha=substr(OLD.html,5,32) AND NOT EXISTS (SELECT 1 FROM artboards WHERE typeof(html)='blob' AND substr(html,5,32)=bases.sha) AND NOT EXISTS (SELECT 1 FROM versions WHERE typeof(html)='blob' AND substr(html,5,32)=bases.sha) AND NOT EXISTS (SELECT 1 FROM flow_data WHERE typeof(data)='blob' AND substr(data,5,32)=bases.sha); END; \
    CREATE TRIGGER IF NOT EXISTS artboards_base_changed AFTER UPDATE OF html ON artboards WHEN typeof(OLD.html)='blob' BEGIN DELETE FROM bases WHERE sha=substr(OLD.html,5,32) AND NOT EXISTS (SELECT 1 FROM artboards WHERE typeof(html)='blob' AND substr(html,5,32)=bases.sha) AND NOT EXISTS (SELECT 1 FROM versions WHERE typeof(html)='blob' AND substr(html,5,32)=bases.sha) AND NOT EXISTS (SELECT 1 FROM flow_data WHERE typeof(data)='blob' AND substr(data,5,32)=bases.sha); END; \
    CREATE INDEX IF NOT EXISTS versions_base ON versions(substr(html,5,32)) WHERE typeof(html)='blob'; \
    CREATE TRIGGER IF NOT EXISTS versions_base_gone AFTER DELETE ON versions WHEN typeof(OLD.html)='blob' BEGIN DELETE FROM bases WHERE sha=substr(OLD.html,5,32) AND NOT EXISTS (SELECT 1 FROM artboards WHERE typeof(html)='blob' AND substr(html,5,32)=bases.sha) AND NOT EXISTS (SELECT 1 FROM versions WHERE typeof(html)='blob' AND substr(html,5,32)=bases.sha) AND NOT EXISTS (SELECT 1 FROM flow_data WHERE typeof(data)='blob' AND substr(data,5,32)=bases.sha); END; \
    CREATE TRIGGER IF NOT EXISTS versions_base_changed AFTER UPDATE OF html ON versions WHEN typeof(OLD.html)='blob' BEGIN DELETE FROM bases WHERE sha=substr(OLD.html,5,32) AND NOT EXISTS (SELECT 1 FROM artboards WHERE typeof(html)='blob' AND substr(html,5,32)=bases.sha) AND NOT EXISTS (SELECT 1 FROM versions WHERE typeof(html)='blob' AND substr(html,5,32)=bases.sha) AND NOT EXISTS (SELECT 1 FROM flow_data WHERE typeof(data)='blob' AND substr(data,5,32)=bases.sha); END; \
    CREATE INDEX IF NOT EXISTS flow_data_base ON flow_data(substr(data,5,32)) WHERE typeof(data)='blob'; \
    CREATE TRIGGER IF NOT EXISTS flow_data_base_gone AFTER DELETE ON flow_data WHEN typeof(OLD.data)='blob' BEGIN DELETE FROM bases WHERE sha=substr(OLD.data,5,32) AND NOT EXISTS (SELECT 1 FROM artboards WHERE typeof(html)='blob' AND substr(html,5,32)=bases.sha) AND NOT EXISTS (SELECT 1 FROM versions WHERE typeof(html)='blob' AND substr(html,5,32)=bases.sha) AND NOT EXISTS (SELECT 1 FROM flow_data WHERE typeof(data)='blob' AND substr(data,5,32)=bases.sha); END; \
    CREATE TRIGGER IF NOT EXISTS flow_data_base_changed AFTER UPDATE OF data ON flow_data WHEN typeof(OLD.data)='blob' BEGIN DELETE FROM bases WHERE sha=substr(OLD.data,5,32) AND NOT EXISTS (SELECT 1 FROM artboards WHERE typeof(html)='blob' AND substr(html,5,32)=bases.sha) AND NOT EXISTS (SELECT 1 FROM versions WHERE typeof(html)='blob' AND substr(html,5,32)=bases.sha) AND NOT EXISTS (SELECT 1 FROM flow_data WHERE typeof(data)='blob' AND substr(data,5,32)=bases.sha); END;";

/// Return what the reply `text` of the person to a difference decides: true for Accept, false for Refuse, in English or in Portuguese, in any case and
/// with a full stop or an exclamation mark at the end or without; None for any other text.
pub fn decision(text: &str) -> Option<bool> {
    match text.trim().trim_end_matches(['.', '!']).trim_end().to_lowercase().as_str() {
        "accept" | "accepted" | "aceito" | "aceitar" | "aceita" => Some(true),
        "refuse" | "refused" | "recuso" | "recusar" | "recusado" | "recusada" => Some(false),
        _ => None,
    }
}

/// Return where the person stands on each artboard on show of `canvas` (as `Store::get_canvas` gives it), as {approved, rejected,
/// commented, to_see}, each a list of {id, label} in canvas order: approved holds the delivered ones too, the chosen ones the person approved and the developing ones, both when they did not change after the approval, commented the ones with a
/// comment of the person and no decision, and to_see the ones with neither; a comment the person keeps without sending it (held) counts nowhere. Any of them may have `requests`, the comments of the person that still wait, each {id, text cut to 120 characters}, and `changed` when it changed after the approval. `choose` lists
/// each group of versions of one screen with two or more approved and none chosen, by label: a choice left to make; it is left out when there is none.
pub fn review(canvas: &Value) -> Value {
    let mut out = json!({"approved": [], "rejected": [], "commented": [], "to_see": []});
    let mut kin: Vec<(Value, Vec<Value>, bool)> = Vec::new();
    for a in canvas["artboards"].as_array().into_iter().flatten().filter(|a| a["state"] != "archived") {
        let said: Vec<&Value> = canvas["comments"].as_array().into_iter().flatten()
            .filter(|c| c["artboard_id"] == a["id"] && c["author"] != "agent" && c["state"] != "held" && c["anchor"]["kind"] != "verdict" && c["anchor"]["kind"] != "release").collect();
        let mut one = json!({"id": a["id"], "label": a["label"]});
        if a["approval"]["changed"] == true { one["changed"] = json!(true); }
        let at = match a["state"].as_str().unwrap_or("") {
            "chosen" if a["approval"]["changed"] == false => "approved",
            "developing" if a["approval"]["changed"] != true => "approved",
            "approved" | "delivered" => "approved",
            "rejected" => "rejected",
            _ if said.is_empty() => "to_see",
            _ => "commented",
        };
        let wait: Vec<Value> = said.iter().filter(|c| !["resolved", "answered", "delivered"].contains(&c["state"].as_str().unwrap_or("")))
            .map(|c| json!({"id": c["id"], "text": crate::node::cut(c["text"].as_str().unwrap_or(""), 120)})).collect();
        if !wait.is_empty() { one["requests"] = json!(wait); }
        let of = if a["group"].is_null() { a["id"].clone() } else { a["group"].clone() };
        let i = kin.iter().position(|k| k.0 == of).unwrap_or_else(|| { kin.push((of, Vec::new(), false)); kin.len() - 1 });
        if at == "approved" { kin[i].1.push(a["label"].clone()); }
        kin[i].2 |= ["chosen", "developing", "delivered"].contains(&a["state"].as_str().unwrap_or(""));
        if let Some(l) = out[at].as_array_mut() { l.push(one); }
    }
    let choose: Vec<Value> = kin.into_iter().filter(|k| k.1.len() > 1 && !k.2).map(|k| json!(k.1)).collect();
    if !choose.is_empty() { out["choose"] = json!(choose); }
    out
}

/// Turn the comments `rows` of an .anyc file into history: a top-level one that waited for an agent (open, claimed, being worked on or
/// held) comes back answered, or resolved when it is a decision or a release, and loses the marks that would send it later (`stopped`
/// and `rejected` in its meta); a question still waits for the person, and a closed one stays as it was. An empty anchor, meta or
/// files becomes an empty object or list; fail with `Bad`, naming the comment, when one is not the JSON it must be.
fn history(rows: &mut Rows) -> Result<()> {
    for c in rows.iter_mut() {
        let read = |k: &str, empty: Value| -> Result<Value> {
            let t = s(c, k);
            if t.is_empty() { return Ok(empty); }
            serde_json::from_str::<Value>(&t).ok().filter(|v| v.is_object() == empty.is_object() && v.is_array() == empty.is_array())
                .ok_or_else(|| Error::Bad(format!("comment {} of the file has an unreadable {k}: nothing was imported", c["id"])))
        };
        let (anchor, files, mut meta) = (read("anchor", json!({}))?, read("files", json!([]))?, read("meta", json!({}))?);
        if let Some(m) = meta.as_object_mut() { m.remove("stopped"); m.remove("rejected"); }
        let state = s(c, "state");
        let state = if !c["parent_id"].is_null() { "reply" }
            else if ["asking", "review", "delivered", "failed", "answered", "resolved"].contains(&state.as_str()) { state.as_str() }
            else if anchor["kind"] == "verdict" || anchor["kind"] == "release" { "resolved" } else { "answered" }.to_string();
        for (k, v) in [("anchor", anchor.to_string()), ("files", files.to_string()), ("meta", meta.to_string()), ("state", state)] { c.insert(k.into(), Value::String(v)); }
    }
    Ok(())
}

/// Tell whether `item` of the inbox is a release its agent already received and answered, with nothing new from the person since: it stays open until its agent closes it, but it is not
/// news.
pub fn answered_release(item: &Value) -> bool {
    item["anchor"]["kind"] == "release" && item["redelivered"] == true && item["thread"].as_array().and_then(|t| t.last()).is_some_and(|l| l["author"] == "agent")
}

/// Take out of the agent's queue the requests of the rejected artboard `artboard_id` of canvas `canvas_id`: each one held, sent, being
/// worked on or asked by the agent becomes "resolved" with the state it had in `meta.rejected`, and keeps its replies. The comment
/// `verdict` that rejects it stays, and so does a request that also names other artboards in `meta.targets`. An earlier verdict closes for
/// good, without that mark.
fn stop_requests(tx: &Connection, canvas_id: &str, artboard_id: &str, verdict: i64) -> Result<()> {
    tx.execute("UPDATE comments SET meta=CASE WHEN json_extract(CASE WHEN json_valid(anchor) THEN anchor ELSE '{}' END, '$.kind')='verdict' THEN meta ELSE json_set(CASE WHEN json_valid(meta) THEN meta ELSE '{}' END, '$.rejected', state) END, state='resolved' WHERE canvas_id=?1 AND artboard_id=?2 AND id<>?3 AND parent_id IS NULL \
                AND state IN ('held','open','claimed','doing','asking') \
                AND NOT EXISTS (SELECT 1 FROM json_each(CASE WHEN json_valid(comments.meta) THEN comments.meta ELSE '{}' END, '$.targets') t WHERE t.type='object' AND json_extract(t.value, '$.artboard_id') <> ?2)", params![canvas_id, artboard_id, verdict])?;
    Ok(())
}

/// Bring back the requests that `stop_requests` took out of the queue with artboard `artboard_id` of canvas `canvas_id` and that are still
/// closed: held and asked ones as they were, the others as open, sent again to the chat.
fn resume_requests(tx: &Connection, canvas_id: &str, artboard_id: &str) -> Result<()> {
    let rows: Vec<(i64, String)> = {
        let mut q = tx.prepare("SELECT id, json_extract(CASE WHEN json_valid(meta) THEN meta ELSE '{}' END, '$.rejected') FROM comments WHERE canvas_id=? AND artboard_id=? AND parent_id IS NULL AND state='resolved' \
                                AND json_extract(CASE WHEN json_valid(meta) THEN meta ELSE '{}' END, '$.rejected') IS NOT NULL ORDER BY id")?;
        let r = q.query_map(params![canvas_id, artboard_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        r
    };
    for (id, was) in rows {
        let state = if was == "held" || was == "asking" { was.as_str() } else { "open" };
        let seq = next_seq(tx)?;
        tx.execute("UPDATE comments SET state=?, meta=json_remove(meta, '$.rejected'), claimed_by=NULL, claimed_at=NULL, delivered_at=NULL, seq=? WHERE id=?", params![state, seq, id])?;
    }
    Ok(())
}

/// Advance and return the global inbox sequence inside the caller's open transaction on `db`.
fn next_seq(db: &Connection) -> Result<i64> {
    db.execute("INSERT OR IGNORE INTO meta VALUES ('seq', '0')", [])?;
    db.execute("UPDATE meta SET v = CAST(v AS INTEGER) + 1 WHERE k='seq'", [])?;
    Ok(db.query_row("SELECT CAST(v AS INTEGER) FROM meta WHERE k='seq'", [], |r| r.get(0))?)
}

/// Return whether the announced screen `x` (see `Arrivals`) still waits for its page.
fn waits(x: &Value) -> bool {
    x["error"].is_null() && x["in"] == false
}

/// Return the text at `key` of the row `m`, "" when it is missing or not text.
fn s(m: &Map<String, Value>, key: &str) -> String {
    m.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

/// Return the query that reads column `col` (brief or links) of the `kind` item (artboard, page or file) bound to `?` and of
/// each item that holds it, named artboard, page and file; fail with `Bad` for another kind.
fn chain_sql(kind: &str, col: &str) -> Result<String> {
    Ok(match kind {
        "artboard" => format!("SELECT a.{col} artboard, c.{col} page, f.{col} file FROM artboards a LEFT JOIN canvases c ON c.id=a.canvas_id \
                               LEFT JOIN files f ON f.id=c.file_id WHERE a.id=?"),
        "page" => format!("SELECT c.{col} page, f.{col} file FROM canvases c LEFT JOIN files f ON f.id=c.file_id WHERE c.id=?"),
        "file" => format!("SELECT {col} file FROM files WHERE id=?"),
        _ => return Err(Error::Bad("kind must be file, page or artboard".into())),
    })
}

/// Return the brief `b` (see `Store::brief_of`) without its `links` when every list in it is empty.
fn lean(mut b: Value) -> Value {
    let empty = b["links"].as_object().is_some_and(|m| m.values().all(|l| l.as_array().is_none_or(Vec::is_empty)));
    if empty { if let Some(o) = b.as_object_mut() { o.remove("links"); } }
    b
}

/// Return the new text of a brief asked by the request body `b`: its `brief` text, or None when `b` has no `brief` or it is
/// null (the text stays); fail with `Bad` when `brief` is neither text nor null.
fn brief_text(b: &Value) -> Result<Option<String>> {
    match b.get("brief") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(t)) => Ok(Some(t.clone())),
        Some(_) => Err(Error::Bad("brief must be text".into())),
    }
}

/// Return the link {url, label} of the address `url` (trimmed) shown as `label` (trimmed, at most 120 characters, "" for
/// none); fail with `Bad` unless `url` is an http or https address with a host, at most 2048 characters and free of spaces,
/// control characters and the characters < > " and `.
pub fn web_link(url: &str, label: &str) -> Result<Value> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    let rest = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://")).unwrap_or("");
    let clean = !url.chars().any(|c| c.is_whitespace() || c.is_control() || "<>\"`".contains(c));
    if rest.is_empty() || rest.starts_with('/') || url.len() > 2048 || !clean {
        return Err(Error::Bad(format!("a link must be an http or https address: {url}")));
    }
    Ok(json!({"url": url, "label": label.trim().chars().take(120).collect::<String>()}))
}

/// Return the link list `links` ([{url, label}]) changed as the request body `b` asks, in this order: `links`, a list of
/// {url, label?} or address texts, replaces it; `link`, one {url, label?} or address text, replaces the link with the same
/// address or is added at the end; `unlink`, an address, removes the link with that address. A body without these keys
/// leaves it as it is. Fail with `Bad` for a link refused by `web_link`, a malformed key or more than 50 links.
pub fn edit_links(links: &Value, b: &Value) -> Result<Value> {
    let one = |v: &Value| -> Result<Value> {
        match v {
            Value::String(u) => web_link(u, ""),
            Value::Object(o) => web_link(o.get("url").and_then(Value::as_str).unwrap_or(""), o.get("label").and_then(Value::as_str).unwrap_or("")),
            _ => Err(Error::Bad("a link must be {url, label} or an address".into())),
        }
    };
    let mut out: Vec<Value> = links.as_array().cloned().unwrap_or_default();
    match b.get("links") {
        None | Some(Value::Null) => {}
        Some(Value::Array(a)) => out = a.iter().map(one).collect::<Result<_>>()?,
        Some(_) => return Err(Error::Bad("links must be a list".into())),
    }
    if let Some(v) = b.get("link").filter(|v| !v.is_null()) {
        let l = one(v)?;
        match out.iter_mut().find(|x| x["url"] == l["url"]) { Some(x) => *x = l, None => out.push(l) }
    }
    if let Some(v) = b.get("unlink").filter(|v| !v.is_null()) {
        let u = v.as_str().ok_or_else(|| Error::Bad("unlink must be an address".into()))?.trim();
        out.retain(|x| x["url"].as_str() != Some(u));
    }
    if out.len() > 50 { return Err(Error::Bad("a brief holds at most 50 links".into())); }
    Ok(Value::Array(out))
}

/// Return the JSON decoded from the text at `key` of the row `m`, or `fallback` when it is missing or not valid JSON.
fn decoded(m: &Map<String, Value>, key: &str, fallback: Value) -> Value {
    m.get(key).and_then(Value::as_str).and_then(|t| serde_json::from_str(t).ok()).unwrap_or(fallback)
}

/// Return `rows` as a JSON list of objects.
fn list(rows: Rows) -> Value {
    Value::Array(rows.into_iter().map(Value::Object).collect())
}

impl Store {
    /// Open (and create if needed) the SQLite state database at `path`, shareable between processes: create the tables, add the
    /// columns of newer versions to an older database and group the canvases that have no file into one file per chat. The
    /// database is kept in WAL mode, and one in another mode is converted here; when the conversion is not possible now (another
    /// connection is using the database, or its disk has no shared memory), the database keeps its mode until a later open.
    /// A database of an earlier FORMAT is copied beside itself before anything in it changes (see `copy_before`). Fail, changing nothing, with `Copy` when that copy
    /// cannot be made and with `Bad` when the database is of a later FORMAT, which a newer version of the program wrote. The empty table `comments_canvas` has the name of an index every version from 2.6
    /// to 2.11.2 creates before anything else it changes: SQLite refuses it, so those versions, which read no FORMAT, cannot open the database.
    pub fn open(path: &Path) -> Result<Store> {
        if let Some(p) = path.parent() { std::fs::create_dir_all(p)?; }
        let mut st = Store { path: path.to_path_buf(), wal: false, flows: Mutex::new(HashMap::new()), turns: Mutex::default(), reader: Mutex::new(None), files: Mutex::new(None), heard: Mutex::new(HashMap::new()), troubles: Mutex::new(HashMap::new()), arrivals: Mutex::new(HashMap::new()) };
        let old = st.format()?;
        if old.is_some_and(|v| v < FORMAT) { st.copy_before()?; }
        st.wal = st.db()?.query_row("PRAGMA journal_mode=WAL", [], |r| r.get::<_, String>(0)).is_ok_and(|m| m == "wal");
        let db = st.db()?;
        db.execute_batch(SCHEMA)?;
        db.execute_batch(shelf::SCHEMA)?;
        let cols = |t: &str| -> Result<Vec<String>> {
            let mut q = db.prepare(&format!("PRAGMA table_info({t})"))?;
            let names = q.query_map([], |r| r.get::<_, String>(1))?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(names)
        };
        if !cols("flow_data")?.contains(&"size".into()) { db.execute("ALTER TABLE flow_data ADD COLUMN size INTEGER", [])?; }
        db.execute_batch(BASES)?;
        if !cols("canvases")?.contains(&"flow_dir".into()) { db.execute("ALTER TABLE canvases ADD COLUMN flow_dir TEXT", [])?; }
        if !cols("artboards")?.contains(&"x".into()) {
            db.execute("ALTER TABLE artboards ADD COLUMN x REAL", [])?;
            db.execute("ALTER TABLE artboards ADD COLUMN y REAL", [])?;
        }
        if !cols("canvases")?.contains(&"file_id".into()) { db.execute("ALTER TABLE canvases ADD COLUMN file_id TEXT", [])?; }
        if !cols("artboards")?.contains(&"view_h".into()) { db.execute("ALTER TABLE artboards ADD COLUMN view_h REAL", [])?; }
        if !cols("comments")?.contains(&"step".into()) {
            db.execute("ALTER TABLE comments ADD COLUMN step TEXT DEFAULT ''", [])?;
            db.execute("ALTER TABLE comments ADD COLUMN step_at REAL", [])?;
        }
        if !cols("comments")?.contains(&"rank".into()) { db.execute("ALTER TABLE comments ADD COLUMN rank REAL", [])?; }
        if !cols("comments")?.contains(&"sent".into()) { db.execute("ALTER TABLE comments ADD COLUMN sent TEXT", [])?; }
        db.execute("CREATE UNIQUE INDEX IF NOT EXISTS comments_sent ON comments(sent) WHERE sent IS NOT NULL", [])?;
        if !cols("files")?.contains(&"deleted_at".into()) { db.execute("ALTER TABLE files ADD COLUMN deleted_at REAL", [])?; }
        if !cols("files")?.contains(&"folder_id".into()) { db.execute("ALTER TABLE files ADD COLUMN folder_id TEXT", [])?; }
        if !cols("files")?.contains(&"archived_at".into()) { db.execute("ALTER TABLE files ADD COLUMN archived_at REAL", [])?; }
        if !cols("files")?.contains(&"status".into()) { db.execute("ALTER TABLE files ADD COLUMN status TEXT DEFAULT ''", [])?; }
        for t in ["files", "canvases", "artboards"] {
            if !cols(t)?.contains(&"brief".into()) { db.execute(&format!("ALTER TABLE {t} ADD COLUMN brief TEXT DEFAULT ''"), [])?; }
            if !cols(t)?.contains(&"links".into()) { db.execute(&format!("ALTER TABLE {t} ADD COLUMN links TEXT DEFAULT '[]'"), [])?; }
        }
        if !cols("canvases")?.contains(&"deleted_at".into()) {
            db.execute("ALTER TABLE canvases ADD COLUMN deleted_at REAL", [])?;
            db.execute("ALTER TABLE canvases ADD COLUMN pos REAL", [])?;
        }
        let groups: Vec<(Option<String>, Option<String>, Option<f64>)> = {
            let mut q = db.prepare("SELECT chat_id, MAX(chat_label), MIN(created_at) FROM canvases WHERE file_id IS NULL GROUP BY chat_id")?;
            let r = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            r
        };
        for (chat, label, at) in groups {
            let fid = new_id();
            let title = label.filter(|l| !l.is_empty()).or_else(|| chat.clone().filter(|c| !c.is_empty())).unwrap_or_else(|| "Untitled".into());
            db.execute("INSERT INTO files (id, title, chat_id, created_at) VALUES (?,?,?,?)", params![fid, title, chat, at.unwrap_or_else(now)])?;
            db.execute("UPDATE canvases SET file_id=? WHERE file_id IS NULL AND chat_id IS ?", params![fid, chat])?;
        }
        db.execute("CREATE INDEX IF NOT EXISTS canvases_file ON canvases(file_id)", [])?;
        db.execute("CREATE INDEX IF NOT EXISTS artboards_listed ON artboards(canvas_id, pos, state, id, width, height, rev, label, x, y, view_h, updated_at, brief, links)", [])?;
        db.execute("DROP INDEX IF EXISTS artboards_cover", [])?;
        db.execute("INSERT OR IGNORE INTO meta VALUES ('schema', '1')", [])?;
        if old != Some(FORMAT) { db.pragma_update(None, "user_version", FORMAT)?; }
        Ok(st)
    }

    /// Give the disk back the room `compact` freed, once: after it is done, when over a quarter of the database file and over
    /// `least` bytes are free and the disk has room for the two temporary copies, rewrite the file with VACUUM and empty the
    /// write-ahead log. Nothing else should be using the database, as at the start of the server, before it answers: a write
    /// made meanwhile waits for up to 10 s. The file `<database>.shrinking`, written anew at each call that runs, stands beside it while this lasts, for
    /// `crate::cli::copying`. A VACUUM that fails or is cut leaves the database as it was, to be tried at a later call. Return
    /// whether it ran.
    pub fn shrink(&self, least: u64) -> Result<bool> {
        if self.all("SELECT 1 FROM meta WHERE k='compacted'", params![])?.is_empty() || !self.all("SELECT 1 FROM meta WHERE k='shrunk'", params![])?.is_empty() { return Ok(false); }
        let db = self.db()?;
        let of = |name: &str| db.query_row(&format!("PRAGMA {name}"), [], |r| r.get::<_, i64>(0)).map(|n| n.max(0) as u64);
        let (pages, free, page) = (of("page_count")?, of("freelist_count")?, of("page_size")?);
        if free * 4 <= pages || free * page <= least { return Ok(false); }
        let need = (pages - free) * page * 2 + (64 << 20);
        if self.path.parent().and_then(room).is_some_and(|have| have < need) { return Ok(false); }
        let mut mark = self.path.clone().into_os_string();
        mark.push(".shrinking");
        std::fs::write(&mark, "vacuum")?;
        let done = db.execute_batch("VACUUM; INSERT OR REPLACE INTO meta VALUES ('shrunk', '1'); PRAGMA wal_checkpoint(TRUNCATE);");
        let _ = std::fs::remove_file(&mark);
        done?;
        Ok(true)
    }

    /// Compress what the database still holds as written by an earlier format: the `html` of artboards and versions and the files
    /// of flows (see `crate::squeeze`), a few rows to a transaction with a short pause after each, so the database stays in use
    /// meanwhile and a process that ends midway leaves every row whole, compressed or not. Each value is read back and compared
    /// by sha256 before it takes the place of the text; one that does not match stays as it was. Return how many did not match.
    /// A call after the whole has been done returns at once with 0. The database file keeps its size: the room freed inside it
    /// is used by later writes.
    pub fn compact(&self) -> Result<usize> {
        if !self.all("SELECT 1 FROM meta WHERE k='compacted'", params![])?.is_empty() { return Ok(0); }
        let mut db = self.db()?;
        let mut unread = 0;
        for (table, column, canvas, plain) in [
            ("artboards", "html", "canvas_id", "typeof(html)='text'"),
            ("versions", "html", "(SELECT canvas_id FROM artboards a WHERE a.id=versions.artboard_id)", "typeof(html)='text'"),
            ("flow_data", "data", "(SELECT canvas_id FROM flow_files f WHERE f.sha=flow_data.sha)", "size IS NULL"),
        ] {
            let mut last = 0i64;
            loop {
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let sql = format!("SELECT rowid FROM {table} WHERE rowid>? AND {plain} AND octet_length({column})>=? ORDER BY rowid LIMIT 8");
                let ids = tx.prepare_cached(&sql)?.query_map(params![last, squeeze::FLOOR as i64], |r| r.get::<_, i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
                let Some(&end) = ids.last() else { break };
                for id in ids {
                    let (data, canvas): (Vec<u8>, Option<String>) = tx.query_row(&format!("SELECT CAST({column} AS BLOB), {canvas} FROM {table} WHERE rowid=?"), params![id],
                                                                                 |r| Ok((r.get(0)?, r.get(1)?)))?;
                    if table != "flow_data" && std::str::from_utf8(&data).is_err() { continue; }
                    let Some(kept) = squeeze::pack(&tx, &canvas.unwrap_or_default(), &data)? else { continue };
                    if squeeze::unpack(&tx, &kept).is_ok_and(|back| shelf::sha(&back) == shelf::sha(&data)) {
                        let size = if table == "flow_data" { ", size=?3" } else { "" };
                        let sql = format!("UPDATE {table} SET {column}=?1{size} WHERE rowid=?2");
                        if table == "flow_data" { tx.execute(&sql, params![kept, id, data.len() as i64])?; } else { tx.execute(&sql, params![kept, id])?; }
                    } else {
                        unread += 1;
                    }
                }
                tx.commit()?;
                last = end;
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        self.write("INSERT OR REPLACE INTO meta VALUES ('compacted', '1')", params![])?;
        Ok(unread)
    }

    /// Open the database at `path` as `open` does when it is of this FORMAT already, and fail with `Bad`, changing nothing, when it is of another: for a caller that has no time to wait for the copy of a large one.
    pub fn open_ready(path: &Path) -> Result<Store> {
        let v: i64 = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if v != FORMAT { return Err(Error::Bad(format!("the database is of format {v}, not {FORMAT}"))); }
        Store::open(path)
    }

    /// Return the format of the database, 0 for one made before formats were numbered and None for a new one, with nothing in it; fail with `Bad` when it is later than FORMAT.
    fn format(&self) -> Result<Option<i64>> {
        let db = self.db()?;
        let v: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if v > FORMAT {
            return Err(Error::Bad(format!("{} was written by a newer AnyFeedback (format {v}, this version reads up to {FORMAT}): update AnyFeedback to open it; nothing was changed", self.path.display())));
        }
        let made: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master)", [], |r| r.get(0))?;
        Ok(made.then_some(v))
    }

    /// Copy the database, with what its write-ahead log holds, to `<database>.bak-format-<format>` beside it, replacing an earlier copy of that name only once the new one is whole. One process copies at a
    /// time, under the lock `<database>.format.lock`, and one that waited for another copies nothing. The copy reaches the disk
    /// every `STEP` pages, so the time of `<database>.bak-format.part` tells whether it still moves (see `crate::cli::copying`). Fail with `Copy` when it cannot be made; a disk with no room for it is
    /// told before the first page where the system reserves the room of a file (Windows).
    fn copy_before(&self) -> Result<()> {
        let beside = |end: &str| { let mut p = self.path.clone().into_os_string(); p.push(end); PathBuf::from(p) };
        let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(beside(".format.lock"))?;
        lock.lock()?;
        let Some(v) = self.format()?.filter(|v| *v < FORMAT) else { return Ok(()) };
        let (part, out) = (beside(".bak-format.part"), beside(&format!(".bak-format-{v}")));
        const STEP: i32 = 16384;
        let mut db = self.db()?;
        let from = db.transaction()?;
        let size: i64 = from.query_row("SELECT page_count*page_size FROM pragma_page_count, pragma_page_size", [], |r| r.get(0))?;
        let mut full = false;
        let mut copy = || -> Result<()> {
            let _ = std::fs::remove_file(&part);
            let file = std::fs::File::create(&part)?;
            let room = file.set_len(size as u64).and_then(|()| file.set_len(0));
            full = room.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::StorageFull);
            room?;
            let mut to = Connection::open(&part)?;
            to.execute_batch("PRAGMA synchronous=OFF")?;
            {
                let pages = rusqlite::backup::Backup::new(&from, &mut to)?;
                loop {
                    let step = pages.step(STEP).inspect_err(|e| full = e.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull))?;
                    file.sync_all()?;
                    match step {
                        rusqlite::backup::StepResult::Done => break,
                        rusqlite::backup::StepResult::More => {}
                        _ => return Err(Error::Internal("the database is in use".into())),
                    }
                }
            }
            to.close().map_err(|e| e.1)?;
            file.sync_all()?;
            drop(file);
            Ok(std::fs::rename(&part, &out)?)
        };
        let done = copy();
        done.map_err(|e| {
            let _ = std::fs::remove_file(&part);
            Error::Copy { needs: full.then_some(size as u64), to: out.clone(), why: e.to_string() }
        })
    }

    /// Return a new autocommit connection to the database that waits up to 10 s for a lock. In WAL mode it does not
    /// wait for the disk at each commit (`synchronous=NORMAL`): a commit survives the end of the process, while a power cut can
    /// lose the last ones but never corrupts the database.
    fn db(&self) -> Result<Connection> {
        let db = Connection::open(&self.path)?;
        db.busy_timeout(Duration::from_secs(10))?;
        squeeze::register(&db)?;
        if self.wal { db.execute_batch("PRAGMA synchronous=NORMAL")?; }
        Ok(db)
    }

    /// Read the JSON kept in `meta` at `key` (null when there is none or it is not valid), let `change` alter it and keep the result, in one immediate
    /// transaction, so changes made at the same time all stay. Return the result; when `change` fails, return its error, writing nothing.
    fn alter(&self, key: &str, change: impl FnOnce(&mut Value) -> Result<()>) -> Result<Value> {
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let kept: Option<String> = tx.query_row("SELECT v FROM meta WHERE k=?", params![key], |r| r.get(0)).optional()?;
        let mut v = kept.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        change(&mut v)?;
        tx.execute("INSERT OR REPLACE INTO meta VALUES (?, ?)", params![key, v.to_string()])?;
        tx.commit()?;
        Ok(v)
    }

    /// Run one write statement inside an immediate transaction and return (rows changed, last inserted row id).
    fn write<P: Params>(&self, sql: &str, p: P) -> Result<(usize, i64)> {
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let n = tx.execute(sql, p)?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok((n, id))
    }

    /// Run `f` on the read connection the store keeps open for its queries, opening it on first use.
    fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let mut g = self.reader.lock().unwrap_or_else(|e| e.into_inner());
        if g.is_none() { *g = Some(self.db()?); }
        f(g.as_ref().expect("opened above"))
    }

    /// Return a number that changes whenever another connection, of this process or of another, commits a change to the database, so what was
    /// read is still current while it stays the same.
    pub fn version(&self) -> Result<i64> {
        self.read(|db| Ok(db.query_row("PRAGMA data_version", [], |r| r.get(0))?))
    }

    /// Return how many agents' questions wait for a person in the files outside the trash.
    pub fn asking(&self) -> Result<usize> {
        self.read(|db| Ok(db.query_row("SELECT COUNT(*) FROM comments c JOIN canvases v ON v.id=c.canvas_id JOIN files f ON f.id=v.file_id \
                                        WHERE f.deleted_at IS NULL AND c.parent_id IS NULL AND c.state='asking'", [], |r| r.get::<_, i64>(0))? as usize))
    }

    /// Return the single row selected by `sql` as an object; fail with `NotFound(key)` when there is none.
    fn one<P: Params>(&self, sql: &str, p: P, key: &str) -> Result<Map<String, Value>> {
        self.read(|db| db.prepare_cached(sql)?.query_row(p, row_map).optional()?.ok_or_else(|| Error::NotFound(key.to_string())))
    }

    /// Return every row selected by `sql` as objects.
    fn all<P: Params>(&self, sql: &str, p: P) -> Result<Rows> {
        self.read(|db| Ok(db.prepare_cached(sql)?.query_map(p, row_map)?.collect::<rusqlite::Result<Rows>>()?))
    }

    /// Set every top-level comment matching `where_` back to open with a fresh inbox sequence, so running watchers see it again,
    /// and return the ids of the affected canvases in first-seen order.
    fn reopen(&self, where_: &str, args: Vec<Sql>) -> Result<Vec<String>> {
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let rows = reopen_rows(&tx, where_, args)?;
        tx.commit()?;
        let mut out: Vec<String> = Vec::new();
        for (_, c) in rows { if !out.contains(&c) { out.push(c); } }
        Ok(out)
    }

    /// Record that the chat `chat` is waiting for comments now (a long-poll of the inbox with a wait). Only a known chat is
    /// recorded, one that owns a canvas or claimed a comment: an empty or unknown chat, or one the database cannot be read for, is
    /// ignored. Chats heard longer ago than LISTEN_TTL or `claim_ttl()`, whichever is longer, are forgotten; while HEARD_MAX
    /// chats are still remembered a new one is not recorded, and no remembered chat is ever pushed out.
    pub fn hear(&self, chat: &str) {
        if chat.is_empty() { return; }
        let known = self.all("SELECT 1 FROM canvases WHERE chat_id=?1 UNION ALL SELECT 1 FROM comments WHERE claimed_by=?1 LIMIT 1", params![chat]);
        if !known.is_ok_and(|r| !r.is_empty()) { return; }
        let t = now();
        let keep = LISTEN_TTL.max(claim_ttl());
        let mut h = self.heard.lock().unwrap_or_else(|e| e.into_inner());
        h.retain(|_, at| t - *at <= keep);
        if h.len() < HEARD_MAX || h.contains_key(chat) { h.insert(chat.to_string(), t); }
    }

    /// Return true when the chat `chat` long-polled the inbox in the last LISTEN_TTL (40) seconds, that is, an agent of that chat
    /// runs `watch` (or `wait`) now; false for a chat never heard or heard longer ago.
    pub fn listening(&self, chat: &str) -> bool {
        self.heard.lock().unwrap_or_else(|e| e.into_inner()).get(chat).is_some_and(|t| now() - t <= LISTEN_TTL)
    }

    /// Record what the import running on canvas `canvas_id` says in `b` and return {id, waiting, stopped}, the number of screens still
    /// waiting and whether a person stopped the import, which then ends itself: `screens` [{id, label, width, height, x, y, recipe}] announces the screens to come, `recipe` being how to
    /// capture each again (see `retry`), replacing the ones announced before, or, when the import is a retry of one of them, only the same ones (at
    /// most MAX_ARRIVALS; one with an invalid id is left out); `failed` [{id, error}] marks screens that will not come; `error` marks every screen still
    /// waiting; `stop` true is the person stopping the import, which takes the screens still waiting off the canvas; `done` true ends the import, forgetting the ones without an error. Each call keeps the import alive ARRIVAL_TTL
    /// seconds more. The canvas shows the announced screens (see `with_arrivals`) until they arrive; they are kept in memory
    /// only, in order, each {id, label, width, height, x, y, error, in}: `error` is null while the screen waits, the reason once it
    /// failed and "" when the import went silent, and `in` is true once the screen was on the canvas or a person removed it, so
    /// it never waits again and only keeps the place of the others. Fail with `NotFound` for an unknown canvas.
    pub fn announce(&self, canvas_id: &str, b: &Value) -> Result<Value> {
        self.one("SELECT id FROM canvases WHERE id=?", params![canvas_id], canvas_id)?;
        let mut all = self.arrivals.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(l) = b["screens"].as_array() {
            let size = |v: &Value, or: i64| v.as_i64().filter(|n| *n > 0).unwrap_or(or).min(20_000);
            let list = l.iter().filter(|x| x["id"].as_str().is_some_and(flow::is_id)).take(MAX_ARRIVALS).map(|x| json!({
                "id": x["id"], "label": x["label"].as_str().unwrap_or("").chars().take(120).collect::<String>(),
                "width": size(&x["width"], 1440), "height": size(&x["height"], 900), "x": x["x"].as_f64(), "y": x["y"].as_f64(), "recipe": x["recipe"], "error": null, "in": false})).collect::<Vec<Value>>();
            let list = match all.remove(canvas_id).filter(|a| a.again) {
                Some(a) => a.list.into_iter().map(|x| list.iter().find(|y| y["id"] == x["id"]).cloned().unwrap_or(x)).collect(),
                None => list,
            };
            all.insert(canvas_id.into(), Arrivals { list, until: 0.0, stopped: false, again: false });
        }
        let Some(a) = all.get_mut(canvas_id) else { return Ok(json!({"id": canvas_id, "waiting": 0, "stopped": false})) };
        if b["stop"] == true { a.stopped = true; } else { a.until = now() + ARRIVAL_TTL; }
        for f in b["failed"].as_array().into_iter().flatten() {
            if let Some(x) = a.list.iter_mut().find(|x| x["id"] == f["id"]) { x["error"] = json!(f["error"].as_str().unwrap_or("")); }
        }
        if let Some(e) = b["error"].as_str() { for x in a.list.iter_mut().filter(|x| waits(x)) { x["error"] = json!(e); } }
        if b["done"] == true || a.stopped { for x in a.list.iter_mut().filter(|x| waits(x)) { x["in"] = json!(true); } }
        let waiting = a.list.iter().filter(|x| waits(x)).count();
        let stopped = a.stopped;
        if a.list.iter().all(|x| x["in"] == true) && (!stopped || b["done"] == true) { all.remove(canvas_id); }
        Ok(json!({"id": canvas_id, "waiting": waiting, "stopped": stopped}))
    }

    /// Start capturing the announced screen `id` of canvas `canvas_id` again (see `announce`): it waits once more, for ARRIVAL_TTL
    /// seconds until its import speaks, and the next screens announced keep the others. Return its recipe {page, before, state}, or None when no
    /// announced screen failed under that id with a recipe.
    pub fn retry(&self, canvas_id: &str, id: &str) -> Option<Value> {
        let mut all = self.arrivals.lock().unwrap_or_else(|e| e.into_inner());
        let a = all.get_mut(canvas_id)?;
        let x = a.list.iter_mut().find(|x| x["id"] == id && x["in"] == false && !x["error"].is_null() && x["recipe"].is_object())?;
        x["error"] = Value::Null;
        (a.until, a.again, a.stopped) = (now() + ARRIVAL_TTL, true, false);
        Some(x["recipe"].clone())
    }

    /// Record what a new capture of screens already on canvas `canvas_id` says in `b`: `unfrozen` [{id, error}] are the ones that failed and still
    /// show the version they had, and `settled` [id] the ones whose failure no longer matters. A failure is kept in memory and shows as the
    /// `trouble` of its artboard while the artboard stays at the same revision.
    pub fn recaptured(&self, canvas_id: &str, b: &Value) -> Result<()> {
        let (bad, fine) = (b["unfrozen"].as_array().cloned().unwrap_or_default(), b["settled"].as_array().cloned().unwrap_or_default());
        if bad.is_empty() && fine.is_empty() { return Ok(()); }
        let arts = self.get_canvas(canvas_id)?["artboards"].clone();
        let mut all = self.troubles.lock().unwrap_or_else(|e| e.into_inner());
        for id in fine.iter().filter_map(Value::as_str) { all.remove(&(canvas_id.to_string(), id.to_string())); }
        for f in &bad {
            let Some(a) = arts.as_array().and_then(|l| l.iter().find(|a| a["id"] == f["id"])) else { continue };
            all.insert((canvas_id.into(), f["id"].as_str().unwrap_or("").into()), (a["rev"].clone(), f["error"].as_str().unwrap_or("").chars().take(400).collect()));
        }
        Ok(())
    }

    /// Mark the waiting screens of every import that went silent (see `announce`) as failed with an empty error and return the
    /// ids of the canvases that changed.
    pub fn expire_arrivals(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (c, a) in self.arrivals.lock().unwrap_or_else(|e| e.into_inner()).iter_mut().filter(|(_, a)| a.until < now()) {
            let late: Vec<&mut Value> = a.list.iter_mut().filter(|x| waits(x)).collect();
            if !late.is_empty() { out.push(c.clone()); }
            for x in late { x["error"] = json!(""); }
        }
        out
    }

    /// Remove the announced screen `id` of canvas `canvas_id` (see `announce`), waiting or failed, and return whether there was one.
    pub fn forget_arrival(&self, canvas_id: &str, id: &str) -> bool {
        let mut all = self.arrivals.lock().unwrap_or_else(|e| e.into_inner());
        let Some(x) = all.get_mut(canvas_id).and_then(|a| a.list.iter_mut().find(|x| x["id"] == id && x["in"] == false)) else { return false };
        x["in"] = json!(true);
        true
    }

    /// Add to `arts`, the artboards of canvas `canvas_id`, the announced screens that are not there yet (see `announce`), each
    /// right after the one announced before it, so none moves when the others arrive: as `generating` artboards with an empty
    /// `src`, `rev` 0 and `error`, null while the screen waits. An announced screen that is there arrived.
    fn with_arrivals(&self, canvas_id: &str, arts: &mut Vec<Value>) {
        let mut all = self.arrivals.lock().unwrap_or_else(|e| e.into_inner());
        let Some(a) = all.get_mut(canvas_id) else { return };
        let mut at = arts.iter().position(|x| a.list.iter().any(|y| y["id"] == x["id"])).unwrap_or(arts.len());
        for x in a.list.iter_mut() {
            if let Some(i) = arts.iter().position(|y| y["id"] == x["id"]) { x["in"] = json!(true); at = i + 1; continue; }
            if x["in"] == true { continue; }
            arts.insert(at, json!({"id": x["id"], "canvas_id": canvas_id, "label": x["label"], "note": "", "width": x["width"], "height": x["height"], "view_h": null,
                                   "x": x["x"], "y": x["y"], "group": null, "state": "generating", "rev": 0, "src": "", "noted": false, "error": x["error"]}));
            at += 1;
        }
    }

    /// Turn claimed comments back into open ones once their agent gave no sign of life for `claim_ttl()` seconds and return the
    /// ids of the canvases that changed. A sign of life is the claim, the latest `set_step` on the comment, or a long-poll of the
    /// inbox by the claiming chat: a chat still listening (see `listening`) keeps its claims, and once it stops they last
    /// `claim_ttl()` seconds more counted from its last long-poll.
    pub fn expire_claims(&self) -> Result<Vec<String>> {
        let (t, ttl) = (now(), claim_ttl());
        const STALE: &str = "state='claimed' AND MAX(claimed_at, COALESCE(step_at, 0)) < ?";
        let rows = self.all(&format!("SELECT id, claimed_by FROM comments WHERE parent_id IS NULL AND {STALE}"), params![t - ttl])?;
        if rows.is_empty() { return Ok(Vec::new()); }
        let ids: Vec<i64> = {
            let heard = self.heard.lock().unwrap_or_else(|e| e.into_inner());
            rows.iter().filter(|r| !heard.get(r["claimed_by"].as_str().unwrap_or("")).is_some_and(|h| t - h <= LISTEN_TTL.max(ttl)))
                .filter_map(|r| r["id"].as_i64()).collect()
        };
        let mut out: Vec<String> = Vec::new();
        for id in ids {
            for c in self.reopen(&format!("id=? AND {STALE}"), vec![Sql::Integer(id), Sql::Real(t - ttl)])? { if !out.contains(&c) { out.push(c); } }
        }
        Ok(out)
    }

    /// Return the id of the file a new canvas of `chat_id` goes into, never one in the trash: with `name`, the file whose id is
    /// `name` or whose title is `name` (case ignored), created with that title when there is none; without it, a new file titled
    /// `title` when `new_file` is set, otherwise the oldest file of the chat, created with `title` (or "Untitled") when the chat
    /// has none.
    pub fn file_for(&self, chat_id: &str, name: &str, title: &str, new_file: bool) -> Result<String> {
        let (rows, title) = if !name.is_empty() {
            (self.all("SELECT id FROM files WHERE (id=?1 OR lower(title)=lower(?1)) AND deleted_at IS NULL ORDER BY created_at LIMIT 1", params![name])?, name)
        } else if new_file {
            (Vec::new(), title)
        } else {
            (self.all("SELECT id FROM files WHERE chat_id=? AND deleted_at IS NULL ORDER BY created_at LIMIT 1", params![chat_id])?, title)
        };
        if let Some(r) = rows.first() { return Ok(s(r, "id")); }
        let fid = new_id();
        self.write("INSERT INTO files (id, title, chat_id, created_at) VALUES (?,?,?,?)", params![fid, if title.is_empty() { "Untitled" } else { title }, chat_id, now()])?;
        Ok(fid)
    }

    /// Return the interface language chosen in the settings, or None when none was chosen.
    pub fn lang(&self) -> Option<String> {
        self.all("SELECT v FROM meta WHERE k='lang'", []).ok()?.first().map(|r| s(r, "v"))
    }

    /// Keep `lang` as the interface language chosen in the settings.
    pub fn set_lang(&self, lang: &str) -> Result<()> {
        self.write("INSERT OR REPLACE INTO meta VALUES ('lang', ?)", params![lang])?;
        Ok(())
    }

    /// Return the canvas chat `chat_id` made with this `title` in the last 10 minutes and left empty (no artboard, no comment), as
    /// `create_canvas` returns it with `existing` true, so a request sent again after its answer was lost makes no second one: of the same kind, a flow canvas when `flow`, and in
    /// `file` (id or title) when given. None when there is none.
    pub fn twin(&self, title: &str, chat_id: &str, file: &str, flow: bool) -> Result<Option<Value>> {
        let rows = self.all("SELECT v.id, v.title, v.chat_id, v.chat_label, v.file_id FROM canvases v JOIN files f ON f.id=v.file_id WHERE v.title=?1 AND v.chat_id=?2 AND v.deleted_at IS NULL AND f.deleted_at IS NULL \
                             AND v.created_at>?3 AND (?4='' OR f.id=?4 OR f.title=?4) AND NOT EXISTS (SELECT 1 FROM artboards a WHERE a.canvas_id=v.id) \
                             AND NOT EXISTS (SELECT 1 FROM comments c WHERE c.canvas_id=v.id) ORDER BY v.created_at DESC", params![title, chat_id, now() - 600.0, file])?;
        for mut r in rows {
            let data = self.flow_data(&s(&r, "id"))?;
            if data.is_some() != flow || data.is_some_and(|(_, d)| d["screens"].as_array().is_some_and(|l| !l.is_empty())) { continue; }
            r.insert("existing".into(), json!(true));
            return Ok(Some(Value::Object(r)));
        }
        Ok(None)
    }

    /// Create a canvas of loose artboards, as the server did before every new canvas held a flow (see `open_app`), bound to the chat `chat_id` in the file chosen by `file_for(chat_id, file, name, new_file)` and return
    /// {id, title, chat_id, chat_label, file_id}; `name` is `title` for a new file and the chat label (or `title`) otherwise.
    pub fn create_canvas(&self, title: &str, chat_id: &str, chat_label: &str, file: &str, new_file: bool) -> Result<Value> {
        let cid = new_id();
        let fid = self.file_for(chat_id, file, if chat_label.is_empty() || new_file { title } else { chat_label }, new_file)?;
        self.write("INSERT INTO canvases (id, title, chat_id, chat_label, created_at, file_id) VALUES (?,?,?,?,?,?)",
                   params![cid, title, chat_id, chat_label, now(), fid])?;
        Ok(json!({"id": cid, "title": title, "chat_id": chat_id, "chat_label": chat_label, "file_id": fid}))
    }

    /// Return the root of the flow of canvas `canvas_id`, whose `flow_dir` is `dir`: the folder on disk, or its place in this
    /// database (see `shelf::root`) for a flow kept in the app.
    fn at(&self, canvas_id: &str, dir: &str) -> String {
        if dir == shelf::APP { shelf::root(&self.path, canvas_id).to_string_lossy().into_owned() } else { dir.to_string() }
    }

    /// Create a canvas whose flow lives in the app, holding the files `files` ((path inside the flow, bytes)) or, when there are
    /// none, a flow titled `title` with no screens, in the file chosen by `file_for(chat_id, file, name, new_file)` (`name` as in
    /// `create_canvas`), and return {id, title, chat_id, chat_label, file_id, imported: true}. `from`, when not empty, names the
    /// folder the files were read from: the canvas already made from it (or bound to it) is returned instead, unchanged and with
    /// `imported` false, moved to `chat_id` when it belongs to another chat. Fail with `Bad` when a path is refused (see
    /// `flow::check_new`) or the files are not a valid flow (see `flow::load`), creating nothing.
    #[allow(clippy::too_many_arguments)]
    pub fn open_app(&self, title: &str, from: &str, files: Vec<shelf::Change>, chat_id: &str, chat_label: &str, file: &str, new_file: bool) -> Result<Value> {
        if !from.is_empty() {
            if !self.all("SELECT id FROM canvases WHERE flow_dir=?", params![from])?.is_empty() {
                let mut c = self.open_flow(from, chat_id, chat_label, file, new_file)?;
                c["imported"] = json!(false);
                return Ok(c);
            }
            let known = self.all("SELECT c.id, c.chat_id FROM canvases c JOIN meta m ON m.k='flow-from:'||c.id WHERE m.v=? AND c.deleted_at IS NULL ORDER BY c.created_at", params![from])?;
            if let Some(r) = known.first() {
                let cid = s(r, "id");
                if s(r, "chat_id") != chat_id { self.adopt(&cid, chat_id, chat_label)?; }
                let mut c = Value::Object(self.one("SELECT id, title, chat_id, chat_label, file_id FROM canvases WHERE id=?", params![cid], &cid)?);
                c["imported"] = json!(false);
                return Ok(c);
            }
        }
        let cid = new_id();
        self.write("INSERT INTO canvases (id, title, chat_id, chat_label, created_at, deleted_at) VALUES (?,?,?,?,?,?)", params![cid, title, chat_id, chat_label, now(), now()])?;
        let files = if files.is_empty() { vec![("flow.json".to_string(), Some(flow::blank(title).into_bytes()))] } else { files };
        if let Err(e) = self.into_app(&cid, files) {
            self.write("DELETE FROM canvases WHERE id=?", params![cid])?;
            return Err(e);
        }
        let ftitle = s(&self.one("SELECT title FROM canvases WHERE id=?", params![cid], &cid)?, "title");
        let fid = self.file_for(chat_id, file, if chat_label.is_empty() || new_file { &ftitle } else { chat_label }, new_file)?;
        self.write("UPDATE canvases SET file_id=?, deleted_at=NULL WHERE id=?", params![fid, cid])?;
        if !from.is_empty() { self.write("INSERT OR REPLACE INTO meta VALUES (?,?)", params![format!("flow-from:{cid}"), from])?; }
        Ok(json!({"id": cid, "title": ftitle, "chat_id": chat_id, "chat_label": chat_label, "file_id": fid, "imported": true}))
    }

    /// Keep the flow made of `files` ((path inside the flow, bytes)) in the app as the flow of canvas `canvas_id`, in place of its
    /// flow folder or of its published artboards, without the text typed by their fill steps (see `flow::clean`) nor a decision the canvas does not have (see `flow::undecided`), and return {id, title, artboards: how many versions the flow holds, replaced: how
    /// many published artboards it took the place of}. Comments stay on the artboards with the same ids. Fail with `NotFound`
    /// for an unknown canvas and with `Bad`, changing nothing, when a path is refused (see `flow::check_new`), the files are not
    /// a valid flow (see `flow::load`), its flow already lives in the app, or a published artboard has no version with its id.
    pub fn into_app(&self, canvas_id: &str, files: Vec<shelf::Change>) -> Result<Value> {
        let c = self.one("SELECT flow_dir FROM canvases WHERE id=?", params![canvas_id], canvas_id)?;
        if c["flow_dir"] == shelf::APP { return Err(Error::Bad(format!("the flow of canvas {canvas_id} already lives in the app"))); }
        let files = files.into_iter().map(|(rel, b)| { flow::check_new(&rel)?; let b = b.map(|b| flow::clean(&rel, b)).transpose()?; Ok((rel, b)) }).collect::<Result<Vec<_>>>()?;
        let had: HashMap<String, String> = self.get_canvas(canvas_id)?["artboards"].as_array().into_iter().flatten().map(|a| (a["id"].as_str().unwrap_or_default().to_string(), a["state"].as_str().unwrap_or_default().to_string())).collect();
        let files: Vec<shelf::Change> = files.into_iter().map(|(rel, b)| { let b = if rel == "flow.json" { b.map(|b| flow::undecided(b, |id| had.get(id).cloned())) } else { b }; (rel, b) }).collect();
        let standing = self.standing(canvas_id)?;
        let root = shelf::root(&self.path, canvas_id);
        let made = (|| -> Result<(String, usize, usize)> {
            shelf::write_all(&root, &files)?;
            let fl = flow::load(&root).map_err(|e| Error::Bad(format!("not a valid flow: {e}")))?;
            let old: Vec<String> = self.all("SELECT id FROM artboards WHERE canvas_id=?", params![canvas_id])?.iter().map(|r| s(r, "id")).collect();
            if let Some(a) = old.iter().find(|a| !fl.files.contains_key(*a)) { return Err(Error::Bad(format!("the flow has no version '{a}', an artboard of the canvas"))); }
            let title = fl.data["title"].as_str().unwrap_or("").to_string();
            let mut db = self.db()?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute("UPDATE canvases SET flow_dir=?, title=? WHERE id=?", params![shelf::APP, title, canvas_id])?;
            tx.execute("DELETE FROM refs WHERE artboard_id IN (SELECT id FROM artboards WHERE canvas_id=?)", params![canvas_id])?;
            for (a, kind) in old.iter().flat_map(|a| [(a, "approved"), (a, "verify"), (a, "check"), (a, "built")]) {
                tx.execute("UPDATE meta SET k=? WHERE k=?", params![format!("{kind}:{canvas_id}/{a}"), format!("{kind}:{a}")])?;
            }
            tx.execute("DELETE FROM artboards WHERE canvas_id=?", params![canvas_id])?;
            tx.execute("DELETE FROM blobs WHERE sha NOT IN (SELECT sha FROM refs)", [])?;
            tx.commit()?;
            Ok((title, fl.files.len(), old.len()))
        })();
        match made {
            Ok((title, n, old)) => {
                self.restamp(canvas_id, &standing)?;
                Ok(json!({"id": canvas_id, "title": title, "artboards": n, "replaced": old}))
            }
            Err(e) => {
                let gone: Vec<shelf::Change> = files.into_iter().map(|(rel, _)| (rel, None)).collect();
                shelf::write_all(&root, &gone)?;
                Err(e)
            }
        }
    }

    /// Return the files of the flow of canvas `canvas_id` as (their (path, bytes), whether the canvas has no flow yet): every file
    /// `flow::files` lists, or, for a canvas with neither a flow nor published artboards, the flow.json of a flow with no screens
    /// titled like it. Fail with `NotFound` for an unknown canvas and `Bad` when it holds published artboards.
    pub fn flow_files(&self, canvas_id: &str) -> Result<(Vec<(String, Vec<u8>)>, bool)> {
        let c = self.one("SELECT title, flow_dir FROM canvases WHERE id=?", params![canvas_id], canvas_id)?;
        let Some(dir) = c.get("flow_dir").and_then(Value::as_str) else {
            if !self.all("SELECT id FROM artboards WHERE canvas_id=? LIMIT 1", params![canvas_id])?.is_empty() {
                return Err(Error::Bad(format!("canvas {canvas_id} holds loose artboards, not a flow; open a new canvas for the flow (open --title)")));
            }
            return Ok((vec![("flow.json".into(), flow::blank(&s(&c, "title")).into_bytes())], true));
        };
        let list = flow::files(Path::new(&self.at(canvas_id, dir)))?;
        Ok((list.into_iter().map(|(rel, p)| Ok((rel, shelf::read(&p)?))).collect::<Result<_>>()?, false))
    }

    /// Write the files `changes` made on a copy of the flow of canvas `canvas_id` (see `flow::apply` for `base` and `flow`), or
    /// make them its flow (see `into_app`) when it has none, and return {id}.
    pub fn apply_files(&self, canvas_id: &str, base: &Value, flow: &Value, changes: Vec<shelf::Change>) -> Result<Value> {
        match self.flow_dir(canvas_id)? {
            Some(d) => flow::apply(Path::new(&d), base, flow, changes)?,
            None => { self.into_app(canvas_id, changes)?; }
        }
        Ok(json!({"id": canvas_id}))
    }

    /// Return the canvas bound to the flow folder `folder` (by its resolved path, the oldest when several are), with its title
    /// set to the flow's title, creating it with that title in the file chosen by `file_for(chat_id, file, name, new_file)` (`name`
    /// as in `create_canvas`) when none exists and binding it to
    /// `chat_id` when it belongs to another chat; return {id, title, chat_id, chat_label, flow_dir, file_id}; fail with `Bad` when
    /// the folder holds no valid flow.json.
    pub fn open_flow(&self, folder: &str, chat_id: &str, chat_label: &str, file: &str, new_file: bool) -> Result<Value> {
        let root = flow::canon(Path::new(folder)).to_string_lossy().into_owned();
        let fl = flow::load(Path::new(&root))?;
        let ftitle = fl.data["title"].as_str().unwrap_or("").to_string();
        let rows = self.all("SELECT id, chat_id FROM canvases WHERE flow_dir=? ORDER BY created_at", params![root])?;
        let cid = if let Some(r) = rows.first() {
            let cid = s(r, "id");
            if r.get("chat_id").and_then(Value::as_str) != Some(chat_id) { self.adopt(&cid, chat_id, chat_label)?; }
            self.write("UPDATE canvases SET title=? WHERE id=?", params![ftitle, cid])?;
            cid
        } else {
            let cid = new_id();
            let fid = self.file_for(chat_id, file, if chat_label.is_empty() || new_file { &ftitle } else { chat_label }, new_file)?;
            self.write("INSERT INTO canvases (id, title, chat_id, chat_label, created_at, flow_dir, file_id) VALUES (?,?,?,?,?,?,?)",
                       params![cid, ftitle, chat_id, chat_label, now(), root, fid])?;
            cid
        };
        self.flows.lock().unwrap_or_else(|e| e.into_inner()).insert(cid.clone(), (None, fl));
        let c = self.one("SELECT id, title, chat_id, chat_label, flow_dir, file_id FROM canvases WHERE id=?", params![cid], &cid)?;
        Ok(Value::Object(c))
    }

    /// Bind the canvas `canvas_id` to the flow folder `folder` (by its resolved path) and return {id, flow_dir}, so a canvas whose
    /// folder is not on this machine (moved, deleted, or saved on another machine) shows the flow of `folder` again, its comments
    /// pinned to the screens with the same ids. Fail with `NotFound` for an unknown canvas and with `Bad` when `folder` holds no
    /// valid flow.json, the flow of the canvas lives in the app or the canvas holds published artboards (it is not a flow canvas).
    pub fn relink_flow(&self, canvas_id: &str, folder: &str) -> Result<Value> {
        if self.one("SELECT flow_dir FROM canvases WHERE id=?", params![canvas_id], canvas_id)?["flow_dir"] == shelf::APP {
            return Err(Error::Bad(format!("the flow of canvas {canvas_id} lives in the app, not in a folder")));
        }
        let root = flow::canon(Path::new(folder)).to_string_lossy().into_owned();
        let fl = flow::load(Path::new(&root)).map_err(|e| Error::Bad(format!("{root} is not a flow folder: {e}")))?;
        if !self.all("SELECT id FROM artboards WHERE canvas_id=? LIMIT 1", params![canvas_id])?.is_empty() {
            return Err(Error::Bad(format!("canvas {canvas_id} holds published artboards; only a flow canvas takes a flow folder")));
        }
        self.write("UPDATE canvases SET flow_dir=? WHERE id=?", params![root, canvas_id])?;
        self.flows.lock().unwrap_or_else(|e| e.into_inner()).insert(canvas_id.into(), (None, fl));
        Ok(json!({"id": canvas_id, "flow_dir": root}))
    }

    /// Return the message the canvas `canvas_id` shows when its flow folder `folder` is not on this machine: the folder and
    /// the command that binds the canvas to a copy of it (see `relink_flow`).
    pub fn missing_flow(canvas_id: &str, folder: &str) -> String {
        format!("the flow folder of this canvas is not on this machine ({folder}); copy that folder here and run: anyfeedback relink-flow --canvas {canvas_id} --flow <folder>")
    }

    /// Return (flow, error) for the flow canvas `canvas_id`: the flow read now from `folder` and None, or, when it is invalid, the
    /// last valid flow read by this store (None when there is none) and the error. A valid flow also sets the canvas
    /// title to the flow's title. The flow is read again only when a file of it came, went or has another size or modification time.
    /// Flows of different canvases are read at the same time, and the calls for one canvas take turns, so one reading serves them all.
    fn flow_of(&self, canvas_id: &str, folder: &str) -> (Option<Flow>, Option<Error>) {
        let turn = self.turns.lock().unwrap_or_else(|e| e.into_inner()).entry(canvas_id.into()).or_default().clone();
        let _turn = turn.lock().unwrap_or_else(|e| e.into_inner());
        let cache = || self.flows.lock().unwrap_or_else(|e| e.into_inner());
        let files = shelf::list(Path::new(folder)).ok();
        if let Some((kept, f)) = cache().get(canvas_id) {
            if files.is_some() && *kept == files { return (Some(f.clone()), None); }
        }
        match flow::load(Path::new(folder)) {
            Ok(f) => {
                let title = f.data["title"].as_str().unwrap_or("").to_string();
                let _ = self.write("UPDATE canvases SET title=? WHERE id=? AND title IS NOT ?", params![title, canvas_id, title]);
                cache().insert(canvas_id.into(), (files, f.clone()));
                (Some(f), None)
            }
            Err(e) => (cache().get(canvas_id).map(|(_, f)| f.clone()), Some(e)),
        }
    }

    /// Return (canvas id, folder) for every canvas bound to a flow folder.
    pub fn flow_canvases(&self) -> Result<Vec<(String, String)>> {
        Ok(self.all("SELECT id, flow_dir FROM canvases WHERE flow_dir IS NOT NULL", [])?.iter().map(|r| (s(r, "id"), self.at(&s(r, "id"), &s(r, "flow_dir")))).collect())
    }

    /// Return (path, (screen id, viewport height), folder) for the file `rel` inside the folder of the flow canvas `canvas_id`: the
    /// screen or variant id and the height its `vh` lengths are shown with (see `flow::window_height`) when the file is one of its screens in the last valid flow, None for any other file (a shared stylesheet, an
    /// image), and the flow folder itself. The flow is read only for a file that can be a screen (see `flow::may_show`). Fail with `NotFound` when the canvas has no folder, `rel` is not a file inside it or it is a saved session (see `flow::private`).
    pub fn flow_file(&self, canvas_id: &str, rel: &str) -> Result<(PathBuf, Option<(String, f64)>, PathBuf)> {
        let c = self.one("SELECT flow_dir FROM canvases WHERE id=?", params![canvas_id], canvas_id)?;
        let dir = self.at(canvas_id, c.get("flow_dir").and_then(Value::as_str).ok_or_else(|| Error::NotFound(canvas_id.into()))?);
        let path = flow::resolve(Path::new(&dir), rel)?;
        let own = path.strip_prefix(flow::canon(Path::new(&dir))).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        if !flow::is_asset(&own) && flow::private(&flow::states(Path::new(&dir)), &own, || shelf::read(&path).ok()) { return Err(Error::NotFound(rel.into())); }
        let fl = if flow::may_show(Path::new(&dir), rel) { self.flow_of(canvas_id, &dir).0 } else { None };
        let screen = fl.and_then(|f| {
            let id = f.files.iter().find(|(_, p)| **p == path)?.0.clone();
            let v = f.data["screens"].as_array()?.iter().find(|v| v["id"] == id.as_str())?;
            Some((id, flow::window_height(v["view_h"].as_f64(), v["width"].as_i64().unwrap_or(1440))))
        });
        Ok((path, screen, PathBuf::from(dir)))
    }

    /// Return the HTML source of artboard `aid` of canvas `canvas_id`, its label and, for a flow canvas, the paths of its
    /// screen or variant file and of the flow folder: the file as it is on disk (its parts not placed) for a flow canvas, the
    /// published HTML for any other. Fail with `NotFound` when the canvas has no such artboard.
    pub fn artboard_source(&self, canvas_id: &str, aid: &str) -> Result<(String, String, Option<(PathBuf, PathBuf)>)> {
        let c = self.one("SELECT flow_dir FROM canvases WHERE id=?", params![canvas_id], canvas_id)?;
        if let Some(dir) = c.get("flow_dir").and_then(Value::as_str).map(|d| self.at(canvas_id, d)) {
            let (fl, _) = self.flow_of(canvas_id, &dir);
            let fl = fl.ok_or_else(|| Error::NotFound(format!("{aid}: the flow of canvas {canvas_id} cannot be read")))?;
            let path = fl.files.get(aid).cloned().ok_or_else(|| Error::NotFound(format!("artboard {aid} on canvas {canvas_id}")))?;
            let label = fl.data["screens"].as_array().into_iter().flatten()
                .flat_map(|s| std::iter::once(s).chain(s["variants"].as_array().into_iter().flatten()))
                .find(|s| s["id"] == aid).and_then(|s| s["label"].as_str()).unwrap_or(aid).to_string();
            return Ok((shelf::text(&path)?, label, Some((path, PathBuf::from(dir)))));
        }
        let a = self.artboard(aid)?;
        if a["canvas_id"] != canvas_id { return Err(Error::NotFound(format!("artboard {aid} on canvas {canvas_id}"))); }
        Ok((self.artboard_html(aid)?.0, a["label"].as_str().unwrap_or("").to_string(), None))
    }

    /// Return the artboard `aid` without its HTML; fail with `NotFound` when missing.
    fn artboard(&self, aid: &str) -> Result<Value> {
        Ok(Value::Object(self.one("SELECT id, canvas_id, label, state, rev, width, height, pos, x, y, view_h FROM artboards WHERE id=?", params![aid], aid)?))
    }

    /// Return the published HTML of artboard `aid` (empty while generating) and the viewport height its `vh` lengths are shown
    /// with (see `flow::window_height`); fail with `NotFound` when missing.
    pub fn artboard_html(&self, aid: &str) -> Result<(String, f64)> {
        let r = self.one("SELECT unz(html) AS html, width, view_h FROM artboards WHERE id=?", params![aid], aid)?;
        Ok((s(&r, "html"), flow::window_height(r["view_h"].as_f64(), r["width"].as_i64().unwrap_or(1100))))
    }

    /// Return the HTML that artboard `aid` had at revision `rev`, kept since a later one replaced it (see `publish`), and its
    /// viewport height as `artboard_html` does; fail with `NotFound` when that version is not kept.
    pub fn version_html(&self, aid: &str, rev: i64) -> Result<(String, f64)> {
        let r = self.one("SELECT unz(v.html) AS html, a.width, a.view_h FROM versions v JOIN artboards a ON a.id=v.artboard_id WHERE v.artboard_id=? AND v.rev=?", params![aid, rev], aid)?;
        Ok((s(&r, "html"), flow::window_height(r["view_h"].as_f64(), r["width"].as_i64().unwrap_or(1100))))
    }

    /// Convert a comments row into its JSON form, with `anchor`, `files` and `meta` decoded from their JSON text and its
    /// `images` (see `images_of`).
    fn comment_of(&self, m: Map<String, Value>) -> Value {
        let images = m.get("id").and_then(Value::as_i64).and_then(|id| self.images_of(id).ok()).unwrap_or_else(|| json!([]));
        Store::comment_with(m, images)
    }

    /// Return the comment row `m` with its JSON columns read and `images` as its images.
    fn comment_with(mut m: Map<String, Value>, images: Value) -> Value {
        m.insert("images".into(), images);
        let anchor = decoded(&m, "anchor", json!({}));
        let files = decoded(&m, "files", json!([]));
        let meta = decoded(&m, "meta", json!({}));
        m.insert("anchor".into(), anchor);
        m.insert("files".into(), files);
        m.insert("meta".into(), meta);
        Value::Object(m)
    }

    /// Return the canvas with its artboards (each with the `src` its page loads from), edges, back-end view, links
    /// {key: [{artboard, selector}]}, comments (each with replies and its `queue` place, see `queue_of`, null when it is not
    /// waiting for the agent; a claimed or doing one also has `sign_at`, the last time its agent claimed it, set a step, marked it
    /// doing or replied on it, 0 when never, and `live_until`, `claim_ttl()` seconds later, until when it counts as being worked on), live status, flow error, `chat_host` (the app session id
    /// recorded for its chat by [`Store::set_host`], empty when none), `agent` (the name recorded by [`Store::set_agent`], empty when none) and `file_held`, the number of held
    /// comments in every canvas of its file. A canvas bound to a flow folder
    /// takes its artboards (with `group`), edges, `paths` and `backend` from flow.json, or from its last valid flow.json while the file is
    /// invalid, and `flow_error` names the problem (when the folder is not on this machine, the folder and how to relink it, see
    /// `missing_flow`), with `flow_limit` {kind, max, value} when the problem is a page limit (see
    /// [`crate::check_page`]) and null otherwise; other canvases have their published artboards, no edges, a null `backend`,
    /// an empty `flow_error` and a null `flow_limit`. `decisions` lists the decision points of the flow (see `flow::load`), empty for other canvases.
    /// An artboard a person approved has `approval`, and one that changed after it is active again (see `with_approvals`).
    /// Each published artboard has `updated_at`, when its revision was published, and `versions`, the earlier ones still kept as
    /// {rev, at}, oldest first (see `version_html`).
    /// The screens an import announced and did not bring yet are among the artboards (see `with_arrivals`).
    /// An artboard of a flow has `captured`, whether it was taken from a running page, and `history`, the edited pages kept from before each new capture (see `flow::history`);
    /// one whose last new capture failed has `trouble`, why (see `recaptured`).
    /// `releases` lists the releases for development of its file (see `releases`).
    /// `flow` tells whether the canvas shows a flow. `shapes` lists what is written on the canvas (see `shapes`).
    /// Fail with `NotFound` for an unknown canvas.
    pub fn get_canvas(&self, canvas_id: &str) -> Result<Value> {
        self.expire_claims()?;
        let mut c = self.one("SELECT * FROM canvases WHERE id=?", params![canvas_id], canvas_id)?;
        let (mut edges, mut decisions, mut flow_error, mut flow_limit, mut backend, mut paths) = (json!([]), json!([]), String::new(), Value::Null, Value::Null, json!([]));
        let flow_at = c.get("flow_dir").and_then(Value::as_str).map(|d| self.at(canvas_id, d));
        let mut arts: Vec<Value> = if let Some(dir) = flow_at.as_deref() {
            let (fl, err) = self.flow_of(canvas_id, dir);
            if let Some(e) = err {
                flow_limit = e.limit();
                flow_error = if shelf::place(Path::new(dir)).is_some() || Path::new(dir).exists() { e.to_string() } else { Store::missing_flow(canvas_id, dir) };
            }
            match fl {
                Some(f) => {
                    edges = f.data["edges"].clone();
                    decisions = f.data["decisions"].clone();
                    c.insert("title".into(), f.data["title"].clone());
                    backend = f.data["backend"].clone();
                    paths = f.data["paths"].clone();
                    f.data["screens"].as_array().cloned().unwrap_or_default().into_iter().enumerate().map(|(i, mut sc)| {
                        let src = format!("/f/{canvas_id}/{}", sc["path"].as_str().unwrap_or(""));
                        sc["canvas_id"] = json!(canvas_id);
                        sc["pos"] = json!(i);
                        sc["src"] = json!(src);
                        sc
                    }).collect()
                }
                None => Vec::new(),
            }
        } else {
            let mut kept: HashMap<String, Vec<Value>> = HashMap::new();
            for v in self.all("SELECT v.artboard_id, v.rev, v.at FROM artboards a JOIN versions v ON v.artboard_id=a.id WHERE a.canvas_id=? ORDER BY v.artboard_id, v.rev", params![canvas_id])? {
                kept.entry(s(&v, "artboard_id")).or_default().push(json!({"rev": v["rev"], "at": v["at"]}));
            }
            self.all("SELECT id, canvas_id, label, state, rev, width, height, pos, x, y, view_h, updated_at, (COALESCE(brief, '')<>'' OR COALESCE(links, '[]') NOT IN ('', '[]')) noted \
                      FROM artboards WHERE canvas_id=? ORDER BY pos", params![canvas_id])?
                .into_iter().map(|mut r| {
                    let src = format!("/a/{}", s(&r, "id"));
                    r.insert("src".into(), json!(src));
                    let noted = r.get("noted").and_then(Value::as_i64) == Some(1);
                    r.insert("noted".into(), json!(noted));
                    r.insert("versions".into(), json!(kept.remove(&s(&r, "id")).unwrap_or_default()));
                    Value::Object(r)
                }).collect()
        };
        for ((_, id), (rev, why)) in self.troubles.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|((c, _), _)| c == canvas_id) {
            if let Some(a) = arts.iter_mut().find(|a| a["id"] == id.as_str() && a["rev"] == *rev) { a["trouble"] = json!(why); }
        }
        self.with_arrivals(canvas_id, &mut arts);
        if edges != json!([]) { self.with_ports(canvas_id, &arts, &mut edges)?; }
        let mut links = Map::new();
        for r in self.all("SELECT key, artboard_id, selector FROM links WHERE canvas_id=? ORDER BY rowid", params![canvas_id])? {
            let e = links.entry(s(&r, "key")).or_insert_with(|| json!([]));
            e.as_array_mut().unwrap().push(json!({"artboard": r["artboard_id"], "selector": r["selector"]}));
        }
        let mut images: HashMap<String, Vec<Value>> = HashMap::new();
        for r in self.all("SELECT r.artboard_id, r.sha, b.mime FROM refs r JOIN blobs b ON b.sha=r.sha WHERE r.artboard_id IN (SELECT 'c:'||id FROM comments WHERE canvas_id=?) ORDER BY r.rowid", params![canvas_id])? {
            images.entry(s(&r, "artboard_id")).or_default().push(self.image_of(&r));
        }
        let (mut top, mut replies): (Vec<Value>, HashMap<i64, Vec<Value>>) = (Vec::new(), HashMap::new());
        for r in self.all("SELECT * FROM comments WHERE canvas_id=? ORDER BY id", params![canvas_id])? {
            let own = images.remove(&format!("c:{}", r["id"])).unwrap_or_default();
            let c = Store::comment_with(r, Value::Array(own));
            match c["parent_id"].as_i64() { Some(p) => replies.entry(p).or_default().push(c), None => top.push(c) }
        }
        let queue = self.queue_of(&s(&c, "chat_id"))?;
        for t in top.iter_mut() {
            if t["state"] == "claimed" || t["state"] == "doing" {
                let own = replies.get(&t["id"].as_i64().unwrap_or(0)).into_iter().flatten().filter(|r| r["author"] == "agent").filter_map(|r| r["created_at"].as_f64());
                let sign = own.chain(["claimed_at", "step_at"].iter().filter_map(|k| t[*k].as_f64())).fold(0.0, f64::max);
                t["sign_at"] = json!(sign);
                t["live_until"] = json!(sign + claim_ttl());
            }
            t["queue"] = t["id"].as_i64().and_then(|id| queue.get(&id)).cloned().unwrap_or(Value::Null);
            t["replies"] = Value::Array(t["id"].as_i64().and_then(|id| replies.remove(&id)).unwrap_or_default());
        }
        self.with_approvals(canvas_id, &mut arts, &top)?;
        let until = c.get("status_until").and_then(Value::as_f64).unwrap_or(0.0);
        let active = !s(&c, "status_text").is_empty() && until > now();
        let file_held = self.all("SELECT COUNT(*) n FROM comments WHERE parent_id IS NULL AND state='held' AND canvas_id IN (SELECT id FROM canvases WHERE file_id=(SELECT file_id FROM canvases WHERE id=?))", params![canvas_id])?[0]["n"].clone();
        let ftitle = self.all("SELECT title FROM files WHERE id=?", params![c.get("file_id").and_then(Value::as_str)])?
            .first().map(|r| s(r, "title")).unwrap_or_default();
        let host = self.all("SELECT v FROM meta WHERE k=?", params![format!("host:{}", s(&c, "chat_id"))])?.first().map(|r| s(r, "v")).unwrap_or_default();
        let agent = self.all("SELECT v FROM meta WHERE k=?", params![format!("agent:{canvas_id}")])?.first().map(|r| s(r, "v")).unwrap_or_default();
        Ok(json!({
            "id": c["id"], "title": c["title"], "chat_id": c["chat_id"], "chat_label": c["chat_label"], "chat_host": host, "agent": agent,
            "file_id": c["file_id"], "file_title": ftitle, "file_held": file_held, "releases": self.releases(canvas_id)?, "checks": self.checks(canvas_id, &arts, flow_at.is_some())?, "shapes": self.shapes(canvas_id)?,
            "flow": flow_at.is_some(), "artboards": arts, "decisions": decisions, "edges": edges, "paths": paths, "backend": backend, "flow_error": flow_error, "flow_limit": flow_limit, "links": links, "comments": top,
            "status": {"text": if active { c["status_text"].clone() } else { json!("") },
                       "artboards": if active { decoded(&c, "status_artboards", json!([])) } else { json!([]) }},
        }))
    }

    /// Create or republish an artboard of `canvas_id` and return it without its HTML: `html` None marks it generating; HTML takes a
    /// generating artboard to active and keeps any other state of a republished one (approved, chosen, rejected, developing, delivered
    /// or archived), so a republish with HTML never drops a decision, though an approval, and a verify made against it, stay on the version they were given to unless the HTML is the same (see `with_approvals`); its rev grows by 1; `x` and `y` place it in the world, and when they are None a new artboard
    /// is laid out by the canvas and a republished one keeps its place. `width`, `height` and `view_h` (the viewport height its
    /// `vh` lengths are shown with, 0 to keep them as they are) default to 1100, 700 and none for a new artboard, and a
    /// republished one keeps the values that are None, and its label when `label` is empty. Fail with `NotFound` for an unknown canvas or an artboard of another canvas,
    /// and with `Bad` when the canvas or its file would pass a limit (see `check_publish`). Each base64 data: URI of at least
    /// [`blob::MIN_BLOB`] characters in `html` is stored once in `blobs` and replaced by its `/b/<sha>` address (see
    /// [`blob::extract`]); the artboard's `refs` become the stored blobs its HTML names, and blobs no artboard names are deleted.
    /// The version it replaces is kept with its blobs, the last 20 of each artboard, out of the limits of the canvas and its file.
    /// Given HTML, any saved freeze-source (see `set_source`) is cleared, since the page the artboard now shows did not come from it.
    /// On a flow canvas the HTML becomes that version of the flow, or a new screen (see `flow::publish`); fail with `Bad` without HTML.
    #[allow(clippy::too_many_arguments)]
    pub fn publish(&self, canvas_id: &str, label: &str, html: Option<&str>, artboard_id: Option<&str>, width: Option<i64>, height: Option<i64>,
                   x: Option<f64>, y: Option<f64>, view_h: Option<f64>) -> Result<Value> {
        if let Some(d) = self.flow_dir(canvas_id)? {
            let h = html.ok_or_else(|| Error::Bad("an artboard of a flow is published with its HTML".into()))?;
            let id = flow::publish(Path::new(&d), artboard_id, label, (width, height), view_h, h)?;
            if let (Some(x), Some(y)) = (x, y) { flow::place(Path::new(&d), &id, &json!(x), &json!(y))?; }
            let c = self.get_canvas(canvas_id)?;
            return c["artboards"].as_array().and_then(|l| l.iter().find(|a| a["id"] == id.as_str())).cloned()
                .ok_or_else(|| Error::Bad(format!("invalid flow: {}", c["flow_error"].as_str().unwrap_or(""))));
        }
        let state = if html.is_none() { "generating" } else { "active" };
        if let Some(aid) = artboard_id {
            self.one("SELECT id FROM artboards WHERE id=? AND canvas_id=?", params![aid, canvas_id], aid)?;
        }
        let (html, found) = match html { Some(h) => { let (h, b) = blob::extract(h); (Some(h), b) } None => (None, Vec::new()) };
        let html = html.as_deref();
        let refs = self.check_publish(canvas_id, artboard_id, html, &found, width, height)?;
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for b in &found {
            tx.execute("INSERT OR IGNORE INTO blobs VALUES (?,?,?)", params![b.sha, b.mime, b.data])?;
        }
        let aid = if let Some(aid) = artboard_id {
            let kept = tx.execute("INSERT OR IGNORE INTO versions SELECT id, rev, updated_at, html FROM artboards WHERE id=?1 AND html<>'' AND unz(html) IS NOT ?2 \
                                   AND unz(html) IS NOT (SELECT unz(html) FROM versions WHERE artboard_id=?1 ORDER BY rev DESC LIMIT 1)", params![aid, html])?;
            if kept > 0 {
                tx.execute("INSERT OR IGNORE INTO refs SELECT 'v:'||a.id||':'||a.rev, r.sha FROM artboards a JOIN refs r ON r.artboard_id=a.id WHERE a.id=?", params![aid])?;
                tx.execute("DELETE FROM versions WHERE artboard_id=?1 AND rev NOT IN (SELECT rev FROM versions WHERE artboard_id=?1 ORDER BY rev DESC LIMIT ?2)", params![aid, MAX_VERSIONS])?;
            }
            tx.execute("UPDATE approvals SET rev=rev+1 WHERE canvas_id=?1 AND artboard_id=?2 AND EXISTS (SELECT 1 FROM artboards a WHERE a.id=?2 AND a.rev=approvals.rev AND unz(a.html)=?3)", params![canvas_id, aid, html])?;
            tx.execute("UPDATE meta SET v=json_set(v, '$.approved_version', json_extract(v, '$.approved_version')+1) WHERE k='verify:'||?1 AND json_valid(v) \
                        AND json_extract(v, '$.approved_version')=(SELECT rev FROM artboards WHERE id=?1 AND unz(html)=?2)", params![aid, html])?;
            let stored = html.map(|h| squeeze::page(&tx, canvas_id, h)).transpose()?;
            tx.execute("UPDATE artboards SET label=COALESCE(NULLIF(?, ''), label), html=COALESCE(?, html), state=CASE WHEN ? THEN 'generating' WHEN state='generating' THEN 'active' ELSE state END, rev=rev+1, width=COALESCE(?, width), height=COALESCE(?, height), \
                        updated_at=?, x=COALESCE(?, x), y=COALESCE(?, y), view_h=COALESCE(?, view_h) WHERE id=?",
                       params![label, stored, html.is_none(), width, height, now(), x, y, view_h, aid])?;
            aid.to_string()
        } else {
            let aid = new_id();
            let pos: i64 = tx.query_row("SELECT COUNT(*) FROM artboards WHERE canvas_id=?", params![canvas_id], |r| r.get(0))?;
            let stored = squeeze::page(&tx, canvas_id, html.unwrap_or(""))?;
            tx.execute("INSERT INTO artboards (id, canvas_id, label, html, state, rev, width, height, pos, updated_at, x, y, view_h) VALUES (?,?,?,?,?,1,?,?,?,?,?,?,?)",
                       params![aid, canvas_id, label, stored, state, width.unwrap_or(1100), height.unwrap_or(700), pos, now(), x, y, view_h])?;
            aid
        };
        if html.is_some() {
            tx.execute("DELETE FROM refs WHERE artboard_id=?", params![aid])?;
            for (sha, _) in &refs {
                tx.execute("INSERT OR IGNORE INTO refs VALUES (?,?)", params![aid, sha])?;
            }
            tx.execute("DELETE FROM blobs WHERE sha NOT IN (SELECT sha FROM refs)", [])?;
            tx.execute("DELETE FROM meta WHERE k=?", params![format!("source:{aid}")])?;
        }
        tx.commit()?;
        self.artboard(&aid)
    }

    /// Copy artboard `artboard_id` of canvas `canvas_id` into a new draft labelled "<label> copy" at (`x`, `y`), with its HTML,
    /// size, viewport height, brief and links, and without its comments, approval or release; return it as `publish` does.
    /// Fails with `Bad` for a flow canvas or an artboard still generating, with `NotFound` when the canvas has no such artboard,
    /// and as `publish` does when the canvas or its file has no room.
    pub fn duplicate_artboard(&self, canvas_id: &str, artboard_id: &str, x: Option<f64>, y: Option<f64>) -> Result<Value> {
        if self.flow_dir(canvas_id)?.is_some() { return Err(Error::Bad("a screen of a flow cannot be duplicated".into())); }
        let r = self.one("SELECT label, unz(html) AS html, state, width, height, view_h FROM artboards WHERE id=? AND canvas_id=?", params![artboard_id, canvas_id], artboard_id)?;
        if s(&r, "state") == "generating" { return Err(Error::Bad("a generating artboard cannot be duplicated".into())); }
        let new = self.publish(canvas_id, &format!("{} copy", s(&r, "label")), Some(&s(&r, "html")), None, r["width"].as_i64(), r["height"].as_i64(), x, y, r["view_h"].as_f64())?;
        self.write("UPDATE artboards SET (brief, links) = (SELECT brief, links FROM artboards WHERE id=?1) WHERE id=?2",
                   params![artboard_id, new["id"].as_str().unwrap_or("")])?;
        Ok(new)
    }

    /// Decode `list`, the images attached to one message as `data:<type>;base64,<bytes>` URLs, into blobs in the same order: at
    /// most 5, each a PNG, JPEG, WebP or GIF of at most 5 MiB once decoded; fail with `Bad` for anything else.
    pub fn images(list: &[Value]) -> Result<Vec<blob::Blob>> {
        use base64::Engine;
        use sha2::{Digest, Sha256};
        if list.len() > 5 { return Err(Error::Bad("a message holds at most 5 images".into())); }
        list.iter().map(|v| {
            let (head, b64) = v.as_str().and_then(|s| s.strip_prefix("data:")).and_then(|r| r.split_once(";base64,"))
                .ok_or_else(|| Error::Bad("an image must be a base64 data: URL".into()))?;
            let mime = head.to_ascii_lowercase();
            if !["image/png", "image/jpeg", "image/webp", "image/gif"].contains(&mime.as_str()) {
                return Err(Error::Bad(format!("images must be PNG, JPEG, WebP or GIF, not {mime}")));
            }
            let data = base64::engine::general_purpose::STANDARD.decode(b64).map_err(|e| Error::Bad(format!("image is not base64: {e}")))?;
            if data.len() > 5 << 20 { return Err(Error::Bad("an image holds at most 5 MiB".into())); }
            Ok(blob::Blob { sha: format!("{:x}", Sha256::digest(&data)), mime, data })
        }).collect()
    }

    /// Store `imgs` (see `images`) as the images of comment or reply `comment_id`, after those it has, each blob once, and write
    /// each to `attachments/<sha>.<ext>` beside the database, where the agent opens it.
    pub fn attach(&self, comment_id: i64, imgs: &[blob::Blob]) -> Result<()> {
        if imgs.is_empty() { return Ok(()); }
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.attach_rows(&tx, comment_id, imgs)?;
        tx.commit()?;
        Ok(())
    }

    /// Store `imgs` (see `images`) as the images of comment or reply `comment_id` through `conn`, each blob once, and write each to
    /// `attachments/<sha>.<ext>` beside the database, where the agent opens it; run inside a caller's transaction so a comment and
    /// its images become visible together.
    fn attach_rows(&self, conn: &rusqlite::Connection, comment_id: i64, imgs: &[blob::Blob]) -> Result<()> {
        if imgs.is_empty() { return Ok(()); }
        let dir = self.path.parent().map(|p| p.join("attachments")).unwrap_or_else(|| PathBuf::from("attachments"));
        std::fs::create_dir_all(&dir)?;
        for b in imgs {
            conn.execute("INSERT OR IGNORE INTO blobs VALUES (?,?,?)", params![b.sha, b.mime, b.data])?;
            conn.execute("INSERT OR IGNORE INTO refs VALUES (?,?)", params![format!("c:{comment_id}"), b.sha])?;
            let f = dir.join(format!("{}.{}", b.sha, ext_of(&b.mime)));
            if !f.exists() { std::fs::write(&f, &b.data)?; }
        }
        Ok(())
    }

    /// Return the images of comment or reply `comment_id` in the order they were attached, as [{sha, mime, url, path}]: `url`
    /// serves it from this server and `path` is its file in `attachments/` beside the database.
    fn images_of(&self, comment_id: i64) -> Result<Value> {
        Ok(Value::Array(self.all("SELECT r.sha, b.mime FROM refs r JOIN blobs b ON b.sha=r.sha WHERE r.artboard_id=? ORDER BY r.rowid", params![format!("c:{comment_id}")])?
            .iter().map(|r| self.image_of(r)).collect()))
    }

    /// Return the image of row `r` {sha, mime} as `images_of` lists it.
    fn image_of(&self, r: &Map<String, Value>) -> Value {
        let (sha, mime) = (s(r, "sha"), s(r, "mime"));
        let dir = self.path.parent().map(|p| p.join("attachments")).unwrap_or_default();
        json!({"sha": sha, "mime": mime, "url": format!("/b/{sha}"), "path": dir.join(format!("{sha}.{}", ext_of(&mime))).to_string_lossy()})
    }

    /// Return (media type, bytes) of the stored blob `sha`; fail with `NotFound` when there is none.
    pub fn blob(&self, sha: &str) -> Result<(String, Vec<u8>)> {
        Ok(self.db()?.query_row("SELECT mime, data FROM blobs WHERE sha=?", params![sha], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?.ok_or_else(|| Error::NotFound(sha.into()))?)
    }

    /// Return the total size of `html` bytes of HTML plus each distinct blob of `refs` (sha, size) counted once.
    fn weight(html: u64, refs: impl IntoIterator<Item = (String, u64)>) -> u64 {
        html + refs.into_iter().collect::<HashMap<_, _>>().values().sum::<u64>()
    }

    /// Accept publishing artboard `artboard_id` (None for a new one) of canvas `canvas_id` with `html` and size `width` x
    /// `height`, each None keeping the artboard's current value (1100 x 700 and no HTML for a new one), when afterwards the
    /// canvas passes [`crate::check_page`] and the published bytes of every canvas of its file stay within
    /// [`crate::MAX_FILE_BYTES`], the bytes being the HTML plus each distinct blob it names counted once; fail with the `Limit` of
    /// `check_page` or a `Limit` of kind "file_bytes" otherwise. Return (sha, size) of the blobs `html` names that are in `found` or stored (those of the artboard
    /// now when `html` is None).
    fn check_publish(&self, canvas_id: &str, artboard_id: Option<&str>, html: Option<&str>, found: &[Blob], width: Option<i64>, height: Option<i64>)
                     -> Result<Vec<(String, u64)>> {
        let db = self.db()?;
        let aid = artboard_id.unwrap_or("");
        let (ow, oh, on): (i64, i64, i64) = db
            .query_row("SELECT width, height, zlen(html) FROM artboards WHERE id=?", params![aid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap_or((1100, 700, 0));
        let pos = |n: i64| n.max(0) as u64;
        let area = pos(width.unwrap_or(ow)).saturating_mul(pos(height.unwrap_or(oh)));
        let bytes = html.map_or(pos(on), |h| h.len() as u64);
        let sizes = |sql: &str, p: &[&str]| -> Result<Vec<(String, u64)>> {
            let mut q = db.prepare(sql)?;
            let rows = q.query_map(params_from_iter(p), |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?.max(0) as u64)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        };
        let own: Vec<(String, u64)> = match html {
            Some(h) => blob::refs(h).into_iter().filter_map(|sha| {
                let n = found.iter().find(|b| b.sha == sha).map(|b| b.data.len() as u64)
                    .or_else(|| db.query_row("SELECT length(data) FROM blobs WHERE sha=?", params![sha], |r| r.get::<_, i64>(0)).ok().map(|n| n.max(0) as u64));
                n.map(|n| (sha, n))
            }).collect(),
            None => sizes("SELECT r.sha, length(b.data) FROM refs r JOIN blobs b ON b.sha=r.sha WHERE r.artboard_id=?", &[aid])?,
        };
        let others = "SELECT r.sha, length(b.data) FROM refs r JOIN blobs b ON b.sha=r.sha WHERE r.artboard_id!=?1 AND r.artboard_id IN (SELECT id FROM artboards WHERE ";
        let (n, a): (i64, i64) = db.query_row("SELECT COUNT(*), COALESCE(SUM(width*height),0) FROM artboards INDEXED BY artboards_listed WHERE canvas_id=? AND id!=?",
                                              params![canvas_id, aid], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let b: i64 = db.query_row("SELECT COALESCE(SUM(zlen(html)),0) FROM artboards WHERE canvas_id=? AND id!=?", params![canvas_id, aid], |r| r.get(0))?;
        let page = sizes(&format!("{others}canvas_id=?2)"), &[aid, canvas_id])?;
        crate::check_page(pos(n) + 1, pos(a).saturating_add(area), Self::weight(pos(b) + bytes, page.into_iter().chain(own.iter().cloned())))?;
        let in_file = "canvas_id IN (SELECT id FROM canvases WHERE file_id=(SELECT file_id FROM canvases WHERE id=?2))";
        let file: i64 = db.query_row(&format!("SELECT COALESCE(SUM(zlen(html)),0) FROM artboards WHERE id!=?1 AND {in_file}"),
                                     params![aid, canvas_id], |r| r.get(0))?;
        let total = Self::weight(pos(file) + bytes, sizes(&format!("{others}{in_file})"), &[aid, canvas_id])?.into_iter().chain(own.iter().cloned()));
        if total > crate::MAX_FILE_BYTES {
            return Err(Error::Limit { kind: "file_bytes", max: crate::MAX_FILE_BYTES, value: total });
        }
        Ok(own)
    }

    /// Return the flow folder of canvas `canvas_id`, None for a canvas without one; fail with `NotFound` for an unknown canvas.
    pub fn flow_dir(&self, canvas_id: &str) -> Result<Option<String>> {
        Ok(self.one("SELECT flow_dir FROM canvases WHERE id=?", params![canvas_id], canvas_id)?.get("flow_dir").and_then(Value::as_str).map(|d| self.at(canvas_id, d)))
    }

    /// Place artboard `artboard_id` of canvas `canvas_id` at world position (`x`, `y`) and return {id, x, y}: written into
    /// flow.json for a flow canvas, kept in the database otherwise; an id of the form "b:<node>" places that back-end node of the
    /// flow instead. Fail with `NotFound` when the canvas has no such artboard or node.
    pub fn move_to(&self, canvas_id: &str, artboard_id: &str, x: &Value, y: &Value) -> Result<Value> {
        let dir = self.flow_dir(canvas_id)?;
        if let Some(node) = artboard_id.strip_prefix("b:") {
            let d = dir.ok_or_else(|| Error::NotFound(artboard_id.into()))?;
            flow::place_node(Path::new(&d), node, x, y)?;
        } else if let Some(d) = dir {
            flow::place(Path::new(&d), artboard_id, x, y)?;
        } else if self.write("UPDATE artboards SET x=?, y=? WHERE id=? AND canvas_id=?", params![x.as_f64(), y.as_f64(), artboard_id, canvas_id])?.0 != 1 {
            return Err(Error::NotFound(artboard_id.into()));
        }
        Ok(json!({"id": artboard_id, "x": x, "y": y}))
    }

    /// Forget every position set on canvas `canvas_id` (removed from flow.json for a flow canvas, cleared in the database
    /// otherwise), so the canvas lays all its artboards out again, and return {id}. With `places`, a list of {id, x, y} as `move_to` takes
    /// them, set those positions instead, with the boxes {id, x, y, w, h} of the sections and texts in `shapes`, and leave every other
    /// position as it is. Fail with `NotFound` for an unknown canvas or place and `Bad` for a place without numbers.
    pub fn arrange(&self, canvas_id: &str, places: &[Value], shapes: &[Value]) -> Result<Value> {
        if !places.is_empty() {
            if places.iter().any(|p| !p["x"].is_number() || !p["y"].is_number()) { return Err(Error::Bad("each place needs id, x and y".into())); }
            for p in places { self.move_to(canvas_id, p["id"].as_str().unwrap_or(""), &p["x"], &p["y"])?; }
            if !shapes.is_empty() { self.draw(canvas_id, shapes, &[], "person", "")?; }
            return Ok(json!({"id": canvas_id}));
        }
        match self.flow_dir(canvas_id)? {
            Some(d) => flow::unplace(Path::new(&d))?,
            None => { self.write("UPDATE artboards SET x=NULL, y=NULL WHERE canvas_id=?", params![canvas_id])?; }
        }
        Ok(json!({"id": canvas_id}))
    }

    /// Set the width in px (320 to 1920) of artboard `artboard_id` of canvas `canvas_id` and return {id, width}: written into
    /// flow.json for a flow canvas, kept in the database otherwise; fail with `Bad` for a width that is not an integer in that
    /// range and `NotFound` when the canvas has no such artboard.
    pub fn resize(&self, canvas_id: &str, artboard_id: &str, width: &Value) -> Result<Value> {
        let w = width.as_i64().filter(|w| !width.is_f64() && (320..=1920).contains(w))
            .ok_or_else(|| Error::Bad(format!("width must be an integer from 320 to 1920: {width}")))?;
        match self.flow_dir(canvas_id)? {
            Some(d) => flow::resize(Path::new(&d), artboard_id, w)?,
            None => {
                if self.write("UPDATE artboards SET width=? WHERE id=? AND canvas_id=?", params![w, artboard_id, canvas_id])?.0 != 1 {
                    return Err(Error::NotFound(artboard_id.into()));
                }
            }
        }
        Ok(json!({"id": artboard_id, "width": w}))
    }

    /// Set the label of artboard `artboard_id` of canvas `canvas_id` to `label` (trimmed, at most 120 characters) and return {id,
    /// label}: written into flow.json for a flow canvas, kept in the database otherwise; fail with `Bad` for an empty label and
    /// `NotFound` when the canvas has no such artboard.
    pub fn relabel(&self, canvas_id: &str, artboard_id: &str, label: &str) -> Result<Value> {
        let label: String = label.trim().chars().take(120).collect();
        if label.is_empty() { return Err(Error::Bad("label is empty".into())); }
        match self.flow_dir(canvas_id)? {
            Some(d) => flow::relabel(Path::new(&d), artboard_id, &label)?,
            None => {
                if self.write("UPDATE artboards SET label=? WHERE id=? AND canvas_id=?", params![label, artboard_id, canvas_id])?.0 != 1 {
                    return Err(Error::NotFound(artboard_id.into()));
                }
            }
        }
        Ok(json!({"id": artboard_id, "label": label}))
    }

    /// Make version `artboard_id` the chosen one of its screen in the flow canvas `canvas_id`, written into flow.json, and return
    /// {id}; the choice is also the approval by `author` of its version `rev`, or of the one of now when None. Fail with `NotFound`
    /// when the canvas has no folder or the flow has no such version in a screen with variants.
    pub fn choose(&self, canvas_id: &str, artboard_id: &str, author: &str, rev: Option<i64>) -> Result<Value> {
        let d = self.flow_dir(canvas_id)?.ok_or_else(|| Error::NotFound(canvas_id.into()))?;
        flow::choose(Path::new(&d), artboard_id)?;
        let rev = match rev { Some(r) => r, None => self.rev_now(canvas_id, artboard_id)? };
        stamp(&self.db()?, canvas_id, artboard_id, rev, &Said { at: Some(now()), by: author, words: "", comment: None })?;
        Ok(json!({"id": artboard_id}))
    }

    /// Stack ("stack") or lay side by side ("side") the versions of the screen holding `artboard_id` in the flow canvas
    /// `canvas_id`, written into flow.json, and return {id, layout}; fail with `NotFound` when the canvas has no folder or the flow
    /// has no such version in a screen with variants, and with `Bad` for another layout.
    pub fn layout(&self, canvas_id: &str, artboard_id: &str, layout: &str) -> Result<Value> {
        let d = self.flow_dir(canvas_id)?.ok_or_else(|| Error::NotFound(canvas_id.into()))?;
        flow::set_layout(Path::new(&d), artboard_id, layout)?;
        Ok(json!({"id": artboard_id, "layout": layout}))
    }

    /// Return the name the states, verdicts and verifies of artboard `artboard_id` of canvas `canvas_id` go by: its id or, for a
    /// version of a flow, whose ids are unique only inside it, "<canvas>/<id>". Fail with `NotFound` for an unknown canvas or
    /// when the canvas has no such artboard.
    pub fn ref_of(&self, canvas_id: &str, artboard_id: &str) -> Result<String> {
        Ok(match self.flow_dir(canvas_id)? {
            Some(d) => { flow::annotation(Path::new(&d), artboard_id)?; format!("{canvas_id}/{artboard_id}") }
            None => { self.one("SELECT id FROM artboards WHERE id=? AND canvas_id=?", params![artboard_id, canvas_id], artboard_id)?; artboard_id.into() }
        })
    }

    /// Return (the root of its flow, its id) when `art` (see `ref_of`) names a version of a flow, and None for a loose artboard.
    fn in_flow<'a>(&self, art: &'a str) -> Result<Option<(PathBuf, &'a str)>> {
        let Some((cid, id)) = art.split_once('/') else { return Ok(None) };
        Ok(Some((self.flow_dir(cid)?.ok_or_else(|| Error::NotFound(cid.into()))?.into(), id)))
    }

    /// Return (canvas id, artboard id) for artboard `art` (see `ref_of`); fail with `NotFound` for an unknown one.
    fn place_of(&self, art: &str) -> Result<(String, String)> {
        if let Some((cid, id)) = art.split_once('/') { return Ok((cid.into(), id.into())); }
        Ok((s(&self.one("SELECT canvas_id FROM artboards WHERE id=?", params![art], art)?, "canvas_id"), art.into()))
    }

    /// Return whether a person approved or chose the version artboard `art` (see `ref_of`) shows now, by the state it is in; false
    /// once it changed after that (see `with_approvals`).
    fn decided(&self, art: &str) -> Result<bool> {
        let (cid, id) = self.place_of(art)?;
        let c = self.get_canvas(&cid)?;
        let a = c["artboards"].as_array().and_then(|l| l.iter().find(|a| a["id"] == id.as_str())).ok_or_else(|| Error::NotFound(id.clone()))?;
        Ok((a["state"] == "approved" || a["state"] == "chosen") && a["approval"]["changed"] == false)
    }

    /// Set the display state of artboard `artboard_id` (see `ref_of`) and return it with `approved` (see `approved`); developing and delivered
    /// keep its HTML on show and keep an approval that stands (approved or chosen) while the agent builds it, any other state drops
    /// that kept approval. Chosen is no approval: one the artboard already has stays, and without one it has none. Delivered needs a delivery proof and an answer to every difference (see `require_delivery`). Fail with `Bad` for a state other than
    /// active, chosen, archived, generating, approved, rejected, developing or delivered or a delivery without them, and
    /// `NotFound` for an unknown artboard.
    pub fn set_artboard_state(&self, artboard_id: &str, state: &str) -> Result<Value> {
        if !["active", "chosen", "archived", "generating", "approved", "rejected", "developing", "delivered"].contains(&state) {
            return Err(Error::Bad(state.into()));
        }
        let was = self.decided(artboard_id)?;
        let had = state == "chosen" && self.approved(artboard_id)?;
        if state == "delivered" { self.require_delivery(Some(artboard_id), &format!("artboard {artboard_id}"))?; }
        let key = format!("approved:{artboard_id}");
        if !["developing", "delivered"].contains(&state) {
            self.write("DELETE FROM meta WHERE k=?", params![key])?;
        } else if was {
            self.write("INSERT OR REPLACE INTO meta VALUES (?, 'approved')", params![key])?;
        }
        let (cid, id) = self.place_of(artboard_id)?;
        match state {
            "chosen" => {
                let rev = if had { self.rev_now(&cid, &id)? } else { -1 };
                self.write("INSERT OR IGNORE INTO approvals VALUES (?,?,?,NULL,'','',NULL)", params![cid, id, rev])?;
            }
            "approved" => stamp(&self.db()?, &cid, &id, self.rev_now(&cid, &id)?, &Said { at: Some(now()), by: "", words: "", comment: None })?,
            "developing" | "delivered" => {}
            _ => unstamp(&self.db()?, &cid, &id)?,
        }
        let mut a = match self.in_flow(artboard_id)? {
            Some((d, id)) => {
                flow::set_state(&d, id, state)?;
                let c = self.get_canvas(artboard_id.split('/').next().unwrap_or(""))?;
                c["artboards"].as_array().and_then(|l| l.iter().find(|a| a["id"] == id)).cloned().ok_or_else(|| Error::NotFound(id.into()))?
            }
            None => {
                self.write("UPDATE artboards SET state=? WHERE id=?", params![state, artboard_id])?;
                self.artboard(artboard_id)?
            }
        };
        a["approved"] = json!(self.approved(artboard_id)?);
        Ok(a)
    }

    /// Return whether artboard `artboard_id` is approved: its state is approved or chosen, or it was when it went into
    /// development (developing or delivered); fail with `NotFound` for an unknown artboard.
    pub fn approved(&self, artboard_id: &str) -> Result<bool> {
        Ok(self.decided(artboard_id)? || !self.all("SELECT 1 FROM meta WHERE k=?", params![format!("approved:{artboard_id}")])?.is_empty())
    }

    /// Keep `chat_id` as the chat that builds artboard `art` (see `ref_of`), the one whose own verify does not prove it.
    pub fn set_builder(&self, art: &str, chat_id: &str) -> Result<()> {
        self.write("INSERT OR REPLACE INTO meta VALUES (?, ?)", params![format!("built:{art}"), chat_id])?;
        Ok(())
    }

    /// Return the chat that builds artboard `art` (see `ref_of`): the one kept by `set_builder`, else the chat of its canvas; fail
    /// with `NotFound` for an unknown artboard.
    pub fn builder(&self, art: &str) -> Result<String> {
        if let Some(r) = self.all("SELECT v FROM meta WHERE k=?", params![format!("built:{art}")])?.first() { return Ok(s(r, "v")); }
        let r = match art.split_once('/') {
            Some((cid, _)) => self.one("SELECT chat_id FROM canvases WHERE id=?", params![cid], cid)?,
            None => self.one("SELECT v.chat_id FROM artboards a JOIN canvases v ON v.id=a.canvas_id WHERE a.id=?", params![art], art)?,
        };
        Ok(s(&r, "chat_id"))
    }

    /// Return the versions of artboard `art` (see `ref_of`) a verify may have compared with to prove a delivery: the one the person approved and, once it is
    /// delivered, the one it shows; none when its approval was undone, came in an .anyc file or it never had one. None when it was approved before approvals kept a version (see `approved`), so any will do.
    pub fn due(&self, art: &str) -> Result<Option<Vec<i64>>> {
        let (cid, id) = self.place_of(art)?;
        let c = self.get_canvas(&cid)?;
        let Some(rev) = self.all("SELECT CASE WHEN (canvas_id, artboard_id) IN (SELECT canvas_id, artboard_id FROM imported) THEN -1 ELSE rev END rev FROM approvals WHERE canvas_id=? AND artboard_id=?", params![cid, id])?.first().and_then(|r| r["rev"].as_i64()) else {
            return Ok(if self.approved(art)? { None } else { Some(Vec::new()) });
        };
        if rev < 0 { return Ok(Some(Vec::new())); }
        let shown = c["artboards"].as_array().into_iter().flatten().find(|a| a["id"] == id.as_str() && a["state"] == "delivered").and_then(|a| a["rev"].as_i64());
        Ok(Some([Some(rev), shown].into_iter().flatten().filter(|r| *r > 0).collect()))
    }

    /// Return what lets artboard `artboard_id` count as delivered, or null: a passing verify kept for it, either as the approved
    /// reference or as the artboard that verify republished, made against the approved version (see `due`), unless it says it was run by the chat that builds it (see `builder`), else {"divergence": id} for a divergence on it, on its reference or
    /// on its republished copy that the person accepted (see `decision`, on their latest reply) for a version that is still the one to prove (see `diverge` and `due`).
    pub fn delivery_proof(&self, artboard_id: &str) -> Result<Value> {
        let runs: Vec<(String, Value)> = self.all("SELECT k, v FROM meta WHERE k LIKE 'verify:%'", params![])?.into_iter()
            .map(|r| (s(&r, "k")["verify:".len()..].to_string(), serde_json::from_str(&s(&r, "v")).unwrap_or(Value::Null))).collect();
        for (r, v) in runs.iter().filter(|(r, v)| v["ok"] == true && (r == artboard_id || v["delivered_artboard"] == artboard_id)) {
            let current = match self.due(r) {
                Ok(l) => l.is_none_or(|l| v["approved_version"].as_i64().is_some_and(|n| l.contains(&n))),
                Err(Error::NotFound(_)) => true,
                Err(e) => return Err(e),
            };
            if current && v["chat"].as_str().is_none_or(|c| self.builder(r).map_or(true, |b| b != c)) { return Ok(v.clone()); }
        }
        let mut linked = vec![artboard_id.to_string()];
        for (r, v) in &runs {
            if v["delivered_artboard"] == artboard_id { linked.push(r.clone()); }
            if r == artboard_id { if let Some(d) = v["delivered_artboard"].as_str() { linked.push(d.to_string()); } }
        }
        let marks = vec!["?"; linked.len()].join(",");
        let args: Vec<Sql> = linked.into_iter().map(Sql::Text).collect();
        let name = if artboard_id.contains('/') { "canvas_id||'/'||artboard_id" } else { "artboard_id" };
        for q in self.all(&format!("SELECT id, meta FROM comments WHERE parent_id IS NULL AND {name} IN ({marks}) AND meta LIKE '%\"divergence\"%'"), params_from_iter(args))? {
            let id = q["id"].as_i64().unwrap_or(0);
            let said: Vec<String> = self.thread(id)?.as_array().cloned().unwrap_or_default().into_iter()
                .filter(|t| t["author"] != "agent").filter_map(|t| t["text"].as_str().map(str::to_string)).collect();
            if said.last().and_then(|t| decision(t)) != Some(true) { continue; }
            let meta = decoded(&q, "meta", json!({}));
            let stands = match self.due(meta["of"].as_str().unwrap_or(artboard_id)) {
                Ok(l) => l.is_none_or(|l| meta["version"].as_i64().is_some_and(|v| l.contains(&v))),
                Err(Error::NotFound(_)) => false,
                Err(e) => return Err(e),
            };
            if stands { return Ok(json!({"divergence": id})); }
        }
        Ok(Value::Null)
    }

    /// Return the check `record_check` keeps for artboard `key`, or null when there is none or a later verify, whose time is `at`,
    /// came without one.
    fn fresh_check(&self, key: &str, at: Option<&str>) -> Result<Value> {
        let r = self.all("SELECT v FROM meta WHERE k=?", params![format!("check:{key}")])?;
        let c: Value = r.first().and_then(|r| serde_json::from_str(&s(r, "v")).ok()).unwrap_or(Value::Null);
        Ok(if c["at"].as_str().zip(at).is_some_and(|(c, v)| c < v) { Value::Null } else { c })
    }

    /// Return why the latest check of artboard `artboard_id`, or of the approved one it is the republished copy of, holds its delivery, or nothing:
    /// its page did not open, the comparison the person sees could not be made (`unseen`, in the check or in the verify), or differences wait for the person's answer or for the fix they asked for.
    /// A verify with no check at all holds nothing.
    pub fn held_delivery(&self, artboard_id: &str) -> Result<Option<String>> {
        let mut refs = vec![(artboard_id.to_string(), self.last_verify(artboard_id)?)];
        for r in self.all("SELECT k, v FROM meta WHERE k LIKE 'verify:%'", params![])? {
            let (k, v) = (s(&r, "k")["verify:".len()..].to_string(), serde_json::from_str::<Value>(&s(&r, "v")).unwrap_or(Value::Null));
            if k != artboard_id && v["delivered_artboard"] == artboard_id { refs.push((k, v)); }
        }
        for (key, run) in refs {
            let c = self.fresh_check(&key, run["at"].as_str())?;
            if !c["error"].is_null() { return Ok(Some("the page did not open in the last check: run verify again".into())); }
            if let Some(e) = [&c, &run].iter().find_map(|v| v["unseen"].as_str()) { return Ok(Some(format!("the comparison the person sees could not be made in the last check ({e}), so nobody knows what differs: run verify again"))); }
            let list = c["found"]["list"].as_array().cloned().unwrap_or_default();
            let (open, fix) = (list.iter().filter(|d| d["answer"].is_null()).count(), list.iter().filter(|d| d["answer"] == "fix").count());
            let n = |n: usize| format!("{n} difference{}", if n == 1 { "" } else { "s" });
            if open > 0 { return Ok(Some(format!("{} of {} still without the person's answer: they answer each one in Compare, on the canvas", open, n(list.len())))); }
            if fix > 0 { return Ok(Some(format!("the person asked to fix {}: fix the page and run verify again", n(fix)))); }
        }
        Ok(None)
    }

    /// Fail with `Bad` naming `what` unless artboard `artboard_id` (none for a comment off any artboard) has a delivery proof (see
    /// `delivery_proof`), with the verify command line to run and, when the passing verify it has is of another version, which one is still to be checked, and nothing holds its delivery (see `held_delivery`), with what does.
    fn require_delivery(&self, artboard_id: Option<&str>, what: &str) -> Result<()> {
        if let Some(a) = artboard_id {
            if !self.delivery_proof(a)?.is_null() {
                return match self.held_delivery(a)? { Some(why) => Err(Error::Bad(format!("{what} cannot be delivered yet: {why}"))), None => Ok(()) };
            }
        }
        let cmd = match artboard_id {
            Some(a) => {
                let (cid, id) = match a.split_once('/') {
                    Some((c, i)) => (c.to_string(), i),
                    None => (s(&self.one("SELECT canvas_id FROM artboards WHERE id=?", params![a], a)?, "canvas_id"), a),
                };
                let reference = if self.approved(a)? { id.to_string() } else { "<approved artboard>".into() };
                format!("`anyfeedback verify --canvas {cid} --artboard {reference} --url <page of the running app>`")
            }
            None => "`anyfeedback verify`".into(),
        };
        if let Some(a) = artboard_id {
            let run = self.last_verify(a)?;
            if let (true, Some(due)) = (run["ok"] == true, self.due(a)?) {
                if !run["approved_version"].as_i64().is_some_and(|n| due.contains(&n)) {
                    return Err(Error::Bad(match due.first() {
                        Some(v) => format!("{what} cannot be delivered yet: its passing verify is of version {}; version {v}, the one the person approved, is still to be checked: run {cmd}", run["approved_version"]),
                        None => format!("{what} cannot be delivered yet: it has a passing verify but no approval of the person: they approve it on the canvas first, and then run {cmd}"),
                    }));
                }
            }
        }
        Err(Error::Bad(format!("{what} cannot be delivered without a passing verify against the approved artboard: run {cmd}, or have \
                                the person accept a divergence (`anyfeedback diverge`); otherwise mark it review")))
    }

    /// Keep `result`, the outcome of a verify against the approved artboard `artboard_id` (delivered_artboard, diff, ok, at and
    /// the rest), as its latest one, and return it.
    pub fn record_verify(&self, artboard_id: &str, result: &Value) -> Result<Value> {
        self.write("INSERT OR REPLACE INTO meta VALUES (?, ?)", params![format!("verify:{artboard_id}"), result.to_string()])?;
        Ok(result.clone())
    }

    /// Change what the person sees of the latest check of artboard `artboard_id` against its page, apart from the outcome that
    /// `record_verify` keeps, and return it. `change` with `running` (a time) only marks that a check started; with `answer` ("fix",
    /// "keep" or null) it sets what the person said of difference number `index` of `found.list`; anything else replaces it: {at,
    /// url, approved_version, error, found, pictures}. Fail with `Conflict` when an answer is for another check than the one kept, whose
    /// `at` it must repeat, and with `Bad` for any other answer or for an `index` it does not have.
    pub fn record_check(&self, artboard_id: &str, change: &Value) -> Result<Value> {
        self.alter(&format!("check:{artboard_id}"), |kept| {
            if !change["running"].is_null() {
                kept["running"] = change["running"].clone();
            } else if let Some(answer) = change.get("answer") {
                if kept["at"].is_null() || kept["at"] != change["at"] { return Err(Error::Conflict("the page was checked again since".into())); }
                if !answer.is_null() && answer != "fix" && answer != "keep" { return Err(Error::Bad("answer must be fix, keep or null".into())); }
                let at = change["index"].as_u64().unwrap_or(u64::MAX) as usize;
                let one = kept["found"]["list"].as_array_mut().and_then(|l| l.get_mut(at)).ok_or_else(|| Error::Bad("no such difference".into()))?;
                one["answer"] = answer.clone();
            } else {
                *kept = change.clone();
            }
            Ok(())
        })
    }

    /// Return the latest check of each artboard of `arts`, those of canvas `canvas_id`, that has one, by artboard id: the outcome kept
    /// by `record_verify` with what `record_check` keeps over it. `flow` says whether they are screens of a flow.
    fn checks(&self, canvas_id: &str, arts: &[Value], flow: bool) -> Result<Value> {
        let mut out = Map::new();
        for a in arts {
            let id = a["id"].as_str().unwrap_or("");
            let key = if flow { format!("{canvas_id}/{id}") } else { id.to_string() };
            let run = self.last_verify(&key)?;
            let seen = self.fresh_check(&key, run["at"].as_str())?;
            let mut one = Map::new();
            for v in [run, seen] { if let Value::Object(m) = v { one.extend(m); } }
            if !one.is_empty() { out.insert(id.into(), Value::Object(one)); }
        }
        Ok(Value::Object(out))
    }

    /// Keep `source`, how artboard `artboard_id` was frozen from a running page ({label, url, width, height, viewport_height,
    /// wait, click, before, state, clip, clip_seconds}), so it can be frozen again by its id alone, without the text of its fill steps (see `flow::untyped`), and return what is kept; fail with
    /// `NotFound` for an unknown artboard.
    pub fn set_source(&self, artboard_id: &str, source: &Value) -> Result<Value> {
        self.one("SELECT id FROM artboards WHERE id=?", params![artboard_id], artboard_id)?;
        self.write("INSERT OR REPLACE INTO meta VALUES (?, ?)", params![format!("source:{artboard_id}"), flow::untyped(source).to_string()])?;
        Ok(flow::untyped(source))
    }

    /// Return how artboard `artboard_id` was last frozen from a running page (see `set_source`), without the text of its fill steps even when an older version
    /// kept it, or null when it never was.
    pub fn source(&self, artboard_id: &str) -> Result<Value> {
        let r = self.all("SELECT v FROM meta WHERE k=?", params![format!("source:{artboard_id}")])?;
        Ok(r.first().and_then(|r| serde_json::from_str(&s(r, "v")).ok()).map_or(Value::Null, |v| flow::untyped(&v)))
    }

    /// Return the folder and the flow.json of the flow canvas `canvas_id` shows, for `page`; None when it shows none.
    pub(crate) fn flow_data(&self, canvas_id: &str) -> Result<Option<(PathBuf, Value)>> {
        let Some(dir) = self.flow_dir(canvas_id)?.map(PathBuf::from) else { return Ok(None) };
        let data = flow::read(&dir)?;
        Ok(Some((dir, data)))
    }

    /// Return the HTML and the label of artboard `aid` of canvas `canvas_id`, whose `flow_data` is `flow`, reading only its file, so many can
    /// be read in a row; fail with `NotFound` when it is not there.
    pub(crate) fn page(&self, canvas_id: &str, flow: &Option<(PathBuf, Value)>, aid: &str) -> Result<(String, String)> {
        if let Some((dir, data)) = flow { return flow::page(dir, data, aid); }
        let a = self.artboard_source(canvas_id, aid)?;
        Ok((a.0, a.1))
    }

    /// Keep `cuts`, the texts artboard `artboard_id` of canvas `canvas_id` shows cut (see `crate::cuts::measure`, null for none), and
    /// return whether the agent has yet to hear of them: once it heard, the same texts cut at the same widths are not news.
    pub fn set_cuts(&self, canvas_id: &str, artboard_id: &str, cuts: &Value) -> Result<bool> {
        let key = format!("cuts:{canvas_id}/{artboard_id}");
        if cuts["found"].as_array().is_none_or(Vec::is_empty) { self.write("DELETE FROM meta WHERE k=?", params![key])?; return Ok(false); }
        let old = self.all("SELECT v FROM meta WHERE k=?", params![key])?.first().map(|r| decoded(r, "v", json!({}))).unwrap_or(Value::Null);
        let texts = |v: &Value| v["found"].as_array().into_iter().flatten().map(|f| (f["width"].clone(), f["text"].clone())).collect::<Vec<_>>();
        let told = old["told"] == true && texts(&old) == texts(cuts) && old["more"] == cuts["more"];
        self.write("INSERT OR REPLACE INTO meta VALUES (?, ?)", params![key, json!({"found": cuts["found"], "more": cuts["more"], "told": told}).to_string()])?;
        Ok(!told)
    }

    /// Keep that artboard `artboard_id` of canvas `canvas_id` was read at its revision `rev`, with `ports`, where the arrows that leave from its elements
    /// start (see `crate::cuts::measure`), and return whether that is new.
    pub fn set_read(&self, canvas_id: &str, artboard_id: &str, rev: &Value, ports: &Value) -> Result<bool> {
        let (key, new) = (format!("read:{canvas_id}/{artboard_id}"), json!({"rev": rev, "ports": ports}).to_string());
        if self.all("SELECT v FROM meta WHERE k=?", params![key])?.first().is_some_and(|r| s(r, "v") == new) { return Ok(false); }
        self.write("INSERT OR REPLACE INTO meta VALUES (?, ?)", params![key, new])?;
        Ok(true)
    }

    /// Give each edge of `edges` its `port`, where it leaves its screen, read at the revision the version on show in `arts` has now (see `set_read`): {x, y,
    /// off, hidden}, or false when the page has no such element; an edge whose page was not read yet gets none. Return the ids of the artboards read at that revision.
    fn with_ports(&self, canvas_id: &str, arts: &[Value], edges: &mut Value) -> Result<Vec<String>> {
        let head = format!("read:{canvas_id}/");
        let read: HashMap<String, Value> = self.all("SELECT k, v FROM meta WHERE k >= ? AND k < ?", params![head, format!("read:{canvas_id}0")])?
            .iter().map(|r| (s(r, "k")[head.len()..].to_string(), decoded(r, "v", json!({})))).collect();
        let fresh = |id: &str| read.get(id).filter(|v| arts.iter().any(|a| a["id"] == id && a["rev"] == v["rev"]));
        for e in edges.as_array_mut().into_iter().flatten() {
            let (at, sel) = (lead(arts, e["from"].as_str().unwrap_or("")), e["from_selector"].as_str().unwrap_or("").to_string());
            if let Some(p) = fresh(&at).and_then(|v| v["ports"].get(&sel)) { e["port"] = if p.is_null() { json!(false) } else { p.clone() }; }
        }
        Ok(arts.iter().filter_map(|a| a["id"].as_str()).filter(|id| fresh(id).is_some()).map(str::to_string).collect())
    }

    /// Return what is to check on the page of canvas `canvas_id` without a picture, from what the server knows: `artboards`, one line each, "<id> <x>,<y>
    /// <width>x<height> <label>" ("auto" for a place the canvas picks), those archived left out; `overlap`, the pairs a person put one over the other, versions stacked on their screen aside; `cut`, the texts
    /// shown cut; `arrows`, those that leave no button a person can click on the part of the screen that shows; and `reading`, the artboards whose
    /// page the server has not read yet, about which `cut` and `arrows` say nothing. An empty list is left out.
    pub fn page_report(&self, canvas_id: &str) -> Result<Value> {
        let c = self.get_canvas(canvas_id)?;
        let arts: Vec<Value> = c["artboards"].as_array().into_iter().flatten().filter(|a| a["state"] != "archived").cloned().collect();
        let txt = |v: &Value| v.as_str().unwrap_or("").to_string();
        let name = |a: &Value| format!("{} {:?}", txt(&a["id"]), txt(&a["label"]));
        let lines: Vec<String> = arts.iter().map(|a| {
            let at = match (a["x"].as_f64(), a["y"].as_f64()) { (Some(x), Some(y)) => format!("{x:.0},{y:.0}"), _ => "auto".into() };
            format!("{} {at} {}x{} {}", txt(&a["id"]), a["width"], a["height"], txt(&a["label"]))
        }).collect();
        let boxes: Vec<(&Value, [f64; 4])> = arts.iter().filter_map(|a| {
            let (x, y) = (a["x"].as_f64()?, a["y"].as_f64()?);
            Some((a, [x, y, x + a["width"].as_f64()?, y + a["height"].as_f64()?]))
        }).collect();
        let kin = |a: &Value| if a["group"].is_null() { a["id"].clone() } else { a["group"].clone() };
        let mut overlap = Vec::new();
        for (i, (a, p)) in boxes.iter().enumerate() {
            for (b, q) in &boxes[i + 1..] {
                if kin(a) != kin(b) && p[0] < q[2] && q[0] < p[2] && p[1] < q[3] && q[1] < p[3] { overlap.push(format!("{} and {}", name(a), name(b))); }
            }
        }
        let head = format!("cuts:{canvas_id}/");
        let cut: Vec<String> = self.all("SELECT k, v FROM meta WHERE k >= ? AND k < ? ORDER BY k", params![head, format!("cuts:{canvas_id}0")])?.iter()
            .filter(|r| arts.iter().any(|a| a["id"] == s(r, "k")[head.len()..]))
            .map(|r| format!("{}: {}", &s(r, "k")[head.len()..], crate::cuts::said(&decoded(r, "v", json!({}))))).collect();
        let all = c["artboards"].as_array().cloned().unwrap_or_default();
        let arrows: Vec<String> = c["edges"].as_array().into_iter().flatten().filter_map(|e| {
            let (sel, from) = (txt(&e["from_selector"]), txt(&e["from"]));
            let a = all.iter().find(|a| a["id"] == lead(&all, &from))?;
            let (p, id) = (&e["port"], txt(&e["id"]));
            let out = |p: &Value, k: &str, side: &str| p[k].as_f64().is_some_and(|v| v < 0.0 || v > a[side].as_f64().unwrap_or(f64::MAX));
            let why = if sel.is_empty() {
                if e["back"] == true || id.starts_with("d:") { return None; }
                "has no from_selector, so it leaves the edge of the artboard".to_string()
            } else if p.is_null() { return None; }
            else if *p == json!(false) { format!("leaves {sel:?}, which the page does not have") }
            else if p["hidden"] == true { format!("leaves {sel:?}, which does not show") }
            else if p["off"] == true { format!("leaves {sel:?}, which is disabled") }
            else if out(p, "x", "width") || out(p, "y", "height") { format!("leaves {sel:?}, outside the part of the page that shows: at {},{} of {}x{}", p["x"], p["y"], a["width"], a["height"]) }
            else { return None };
            Some(format!("{id}: {why}"))
        }).collect();
        let read: Vec<String> = self.with_ports(canvas_id, &all, &mut json!([]))?;
        let reading: Vec<&str> = arts.iter().filter_map(|a| a["id"].as_str()).filter(|id| !read.iter().any(|r| r == id)).collect();
        let mut out = json!({"artboards": lines, "overlap": overlap, "cut": cut, "arrows": arrows, "reading": reading});
        if let Some(o) = out.as_object_mut() { o.retain(|k, v| k == "artboards" || *v != json!([])); }
        Ok(out)
    }

    /// Move the comments of artboard `from` of canvas `of` to artboard `to` of canvas `canvas_id`, with their replies and numbered again when the canvas is
    /// another one, archive `from`, and return {id: `to`, pins: how many moved, archived: `from`}. The person's decisions stay with the artboard they were about. Fail with `NotFound`
    /// when either artboard is not there and `Bad` when both are the same.
    pub fn take_pins(&self, canvas_id: &str, to: &str, of: &str, from: &str) -> Result<Value> {
        let (old, _) = (self.ref_of(of, from)?, self.ref_of(canvas_id, to)?);
        if of == canvas_id && from == to { return Err(Error::Bad("an artboard cannot replace itself".into())); }
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ids: Vec<(i64, i64)> = {
            let mut q = tx.prepare("SELECT id, number FROM comments WHERE canvas_id=? AND artboard_id=? AND parent_id IS NULL AND COALESCE(json_extract(CASE WHEN json_valid(anchor) THEN anchor ELSE '{}' END, '$.kind'), '')<>'verdict' ORDER BY id")?;
            let r = q.query_map(params![of, from], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            r
        };
        for (id, was) in &ids {
            let mut n = *was;
            if of != canvas_id {
                n = tx.query_row("SELECT next_number FROM canvases WHERE id=?", params![canvas_id], |r| r.get(0))?;
                tx.execute("UPDATE canvases SET next_number=? WHERE id=?", params![n + 1, canvas_id])?;
            }
            tx.execute("UPDATE comments SET canvas_id=?1, artboard_id=?2, number=?3 WHERE id=?4 OR parent_id=?4", params![canvas_id, to, n, id])?;
            tx.execute("UPDATE comments SET meta=json_set(meta, '$.targets', (SELECT json_group_array(CASE WHEN json_extract(t.value, '$.artboard_id')=?2 THEN json_set(t.value, '$.artboard_id', ?1) ELSE json(t.value) END) \
                        FROM json_each(comments.meta, '$.targets') t)) WHERE id=?3 AND json_type(meta, '$.targets')='array'", params![to, from, id])?;
        }
        tx.commit()?;
        drop(db);
        self.set_artboard_state(&old, "archived")?;
        Ok(json!({"id": to, "pins": ids.len(), "archived": from}))
    }

    /// Forget the cut texts of artboard `artboard_id` of canvas `canvas_id` the agent has not heard of, as when a new page takes its place.
    pub fn drop_cuts(&self, canvas_id: &str, artboard_id: &str) -> Result<()> {
        let key = format!("cuts:{canvas_id}/{artboard_id}");
        if !self.all("SELECT 1 FROM meta WHERE k=? AND json_extract(v, '$.told')=0", params![key])?.is_empty() { self.write("DELETE FROM meta WHERE k=?", params![key])?; }
        Ok(())
    }

    /// Return the cut texts (see `set_cuts`) the agent has not heard of on canvas `canvas_id`, or on every canvas of the chat `chat`,
    /// as {canvas_id, artboard_id, label, found, more}, which count as heard from now on. Those of an
    /// artboard that is gone are forgotten.
    pub fn take_cuts(&self, canvas_id: &str, chat: &str) -> Result<Vec<Value>> {
        let rows = self.all("SELECT m.k, m.v, v.id FROM meta m JOIN canvases v ON v.id=substr(m.k, 6, instr(m.k, '/') - 6) \
                             WHERE m.k >= 'cuts:' AND m.k < 'cuts;' AND json_extract(m.v, '$.told')=0 AND (v.id=?1 OR (?2<>'' AND v.chat_id=?2)) ORDER BY m.k", params![canvas_id, chat])?;
        let mut out = Vec::new();
        for r in rows {
            let (key, cid, mut v) = (s(&r, "k"), s(&r, "id"), decoded(&r, "v", json!({})));
            let aid = key.split_once('/').map_or("", |k| k.1);
            let Ok((_, label)) = self.flow_data(&cid).and_then(|f| self.page(&cid, &f, aid)) else { self.write("DELETE FROM meta WHERE k=?", params![key])?; continue };
            v["told"] = json!(true);
            self.write("UPDATE meta SET v=? WHERE k=?", params![v.to_string(), key])?;
            out.push(json!({"canvas_id": cid, "artboard_id": aid, "label": label, "found": v["found"], "more": v["more"]}));
        }
        Ok(out)
    }

    /// Keep that artboard `artboard_id` of canvas `canvas_id` shows the file `file` (its folder and name, as `screens/a.html`), whose
    /// self-contained HTML is `html`, with the HTML the artboard has now, so `sent` tells a later change made on the canvas.
    pub fn set_sent(&self, canvas_id: &str, file: &str, artboard_id: &str, html: &str) -> Result<()> {
        let kept = shelf::sha(self.page(canvas_id, &self.flow_data(canvas_id)?, artboard_id)?.0.as_bytes());
        self.write("INSERT OR REPLACE INTO meta VALUES (?, ?)", params![format!("sent:{canvas_id}/{file}"),
            json!({"artboard": artboard_id, "sha": shelf::sha(html.as_bytes()), "kept": kept}).to_string()])?;
        Ok(())
    }

    /// Return the files published on canvas `canvas_id` (see `set_sent`) by their folder and name, each {artboard, sha: the SHA-256 of
    /// its self-contained HTML, label: that of the artboard, null when the canvas no longer has it, edited: whether the HTML of
    /// the artboard changed since}.
    pub fn sent(&self, canvas_id: &str) -> Result<Value> {
        let head = format!("sent:{canvas_id}/");
        let flow = self.flow_data(canvas_id)?;
        let rows = self.all("SELECT k, v FROM meta WHERE k >= ? AND k < ?", params![head, format!("sent:{canvas_id}0")])?;
        Ok(Value::Object(rows.iter().map(|r| {
            let v = decoded(r, "v", json!({}));
            let now = self.page(canvas_id, &flow, v["artboard"].as_str().unwrap_or("")).ok();
            let edited = now.as_ref().is_some_and(|n| v["kept"] != shelf::sha(n.0.as_bytes()));
            (s(r, "k")[head.len()..].to_string(), json!({"artboard": v["artboard"], "sha": v["sha"], "label": now.map(|n| n.1), "edited": edited}))
        }).collect()))
    }

    /// Return the latest verify kept for artboard `artboard_id` by `record_verify`, or null when there is none.
    pub fn last_verify(&self, artboard_id: &str) -> Result<Value> {
        let r = self.all("SELECT v FROM meta WHERE k=?", params![format!("verify:{artboard_id}")])?;
        Ok(r.first().and_then(|r| serde_json::from_str(&s(r, "v")).ok()).unwrap_or(Value::Null))
    }

    /// Take artboard `artboard_id` out of canvas `canvas_id` for good, with its comments: a loose one as `delete_artboard` does, a
    /// version of a flow with what `flow::remove` takes along. Return {id, canvas_id}; fail with `NotFound` for an unknown canvas or
    /// when the canvas has no such artboard.
    pub fn drop_artboard(&self, canvas_id: &str, artboard_id: &str) -> Result<Value> {
        let art = self.ref_of(canvas_id, artboard_id)?;
        let Some((d, id)) = self.in_flow(&art)? else { return self.delete_artboard(artboard_id) };
        let gone = flow::remove(&d, id)?;
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for g in &gone {
            let mine = "SELECT id FROM comments WHERE canvas_id=?1 AND artboard_id=?2";
            tx.execute(&format!("DELETE FROM refs WHERE artboard_id IN (SELECT 'c:'||id FROM comments WHERE id IN ({mine}) OR parent_id IN ({mine}))"), params![canvas_id, g])?;
            tx.execute(&format!("DELETE FROM comments WHERE parent_id IN ({mine})"), params![canvas_id, g])?;
            tx.execute("DELETE FROM comments WHERE canvas_id=?1 AND artboard_id=?2", params![canvas_id, g])?;
            tx.execute("DELETE FROM links WHERE canvas_id=?1 AND artboard_id=?2", params![canvas_id, g])?;
            for kind in ["approved", "verify", "check", "built"] { tx.execute("DELETE FROM meta WHERE k=?", params![format!("{kind}:{canvas_id}/{g}")])?; }
            tx.execute("DELETE FROM approvals WHERE canvas_id=? AND artboard_id=?", params![canvas_id, g])?;
        }
        tx.execute("DELETE FROM blobs WHERE sha NOT IN (SELECT sha FROM refs)", [])?;
        tx.commit()?;
        Ok(json!({"id": artboard_id, "canvas_id": canvas_id}))
    }

    /// Delete artboard `artboard_id` for good with its comments and their replies, its shared-component links and the blobs
    /// nothing else uses, and return {id, canvas_id}; fail with `NotFound` for an unknown artboard.
    pub fn delete_artboard(&self, artboard_id: &str) -> Result<Value> {
        let a = self.one("SELECT id, canvas_id FROM artboards WHERE id=?", params![artboard_id], artboard_id)?;
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mine = "SELECT id FROM comments WHERE artboard_id=?1 UNION SELECT id FROM comments WHERE parent_id IN (SELECT id FROM comments WHERE artboard_id=?1)";
        tx.execute(&format!("DELETE FROM refs WHERE artboard_id=?1 OR artboard_id IN (SELECT 'c:'||id FROM ({mine}))"), params![artboard_id])?;
        tx.execute(&format!("DELETE FROM comments WHERE id IN ({mine})"), params![artboard_id])?;
        for t in ["links", "approvals"] { tx.execute(&format!("DELETE FROM {t} WHERE artboard_id=?1"), params![artboard_id])?; }
        tx.execute("DELETE FROM meta WHERE substr(k, instr(k, ':')+1)=?1", params![artboard_id])?;
        tx.execute("DELETE FROM artboards WHERE id=?1", params![artboard_id])?;
        tx.execute("DELETE FROM blobs WHERE sha NOT IN (SELECT sha FROM refs)", [])?;
        tx.commit()?;
        self.tidy(&[artboard_id.to_string()])?;
        Ok(json!({"id": artboard_id, "canvas_id": a["canvas_id"]}))
    }

    /// Replace the shared-component link `key` (one uppercase letter) of canvas `canvas_id` with the (artboard_id, selector)
    /// `pairs` and return {key, pairs}; fail with `Bad` for any other key.
    pub fn link(&self, canvas_id: &str, key: &str, pairs: &[(String, String)]) -> Result<Value> {
        let mut ch = key.chars();
        if !(ch.next().is_some_and(|c| c.is_uppercase()) && ch.next().is_none()) {
            return Err(Error::Bad(key.into()));
        }
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM links WHERE canvas_id=? AND key=?", params![canvas_id, key])?;
        for (a, sel) in pairs {
            tx.execute("INSERT INTO links VALUES (?,?,?,?)", params![canvas_id, key, a, sel])?;
        }
        tx.commit()?;
        Ok(json!({"key": key, "pairs": pairs.iter().map(|(a, s)| json!({"artboard": a, "selector": s})).collect::<Vec<_>>()}))
    }

    /// Add a top-level comment and return it: open (delivered to the chat inbox) or held (kept until release); `meta` records how
    /// it was made (for example via=context-menu for an explicit layer choice); `number` counts from 1 within the canvas. A comment
    /// whose anchor has kind "verdict" is a person's decision on artboard `artboard_id`: it also sets that artboard's state to the
    /// anchor's `verdict`, "approved", "rejected" or "active" (decision undone), and drops any approval kept from a development
    /// round, so a "rejected" or "active" verdict no longer counts as approved. An "approved" one approves the version `rev` of the anchor, the
    /// one the person had on show, or the one of now without it. A "rejected" one also takes the requests of that
    /// artboard out of the agent's queue (see `stop_requests`), and another verdict brings them back (see `resume_requests`). Fail with `NotFound` for an unknown canvas and
    /// `Bad` for a verdict without an artboard or with another value. `imgs` (see `images`) are attached in the same transaction,
    /// so the comment never reaches the chat inbox without them. `key` names this sending: the same one again changes nothing and
    /// returns the comment it made the first time.
    #[allow(clippy::too_many_arguments)]
    pub fn add_comment_with(&self, canvas_id: &str, artboard_id: Option<&str>, anchor: &Value, text: &str, author: &str, held: bool,
                       meta: &Value, imgs: &[blob::Blob], key: Option<&str>) -> Result<Value> {
        if let Some(id) = sent_as(&self.db()?, key)? { return self.comment(id); }
        let verdict = if anchor["kind"] == "verdict" {
            let v = anchor["verdict"].as_str().filter(|v| ["approved", "rejected", "active"].contains(v))
                .ok_or_else(|| Error::Bad(format!("verdict must be approved, rejected or active: {}", anchor["verdict"])))?;
            Some((artboard_id.ok_or_else(|| Error::Bad("a verdict needs an artboard".into()))?, v))
        } else { None };
        let root = if verdict.is_some() { self.flow_dir(canvas_id)? } else { None };
        let seen = match verdict {
            Some((aid, "approved")) => match anchor["rev"].as_i64() { Some(r) => r, None => self.rev_now(canvas_id, aid).unwrap_or(0) },
            _ => -1,
        };
        if let (Some((aid, v)), Some(d)) = (verdict, &root) { flow::set_state(Path::new(d), aid, v)?; }
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(id) = sent_as(&tx, key)? { return self.comment(id); }
        let cid = insert_comment(&tx, canvas_id, artboard_id, anchor, text, author, held, meta, key)?;
        if let Some((aid, v)) = verdict {
            tx.execute("UPDATE artboards SET state=? WHERE id=? AND canvas_id=?", params![v, aid, canvas_id])?;
            let art = if root.is_some() { format!("{canvas_id}/{aid}") } else { aid.to_string() };
            tx.execute("DELETE FROM meta WHERE k=?", params![format!("approved:{art}")])?;
            if v == "approved" { stamp(&tx, canvas_id, aid, seen, &Said { at: Some(now()), by: author, words: "", comment: Some(cid) })?; } else { unstamp(&tx, canvas_id, aid)?; }
            if v == "rejected" { stop_requests(&tx, canvas_id, aid, cid)?; } else { resume_requests(&tx, canvas_id, aid)?; }
        }
        self.attach_rows(&tx, cid, imgs)?;
        tx.commit()?;
        self.comment(cid)
    }

    /// Add a top-level comment with no images; see `add_comment_with`.
    #[allow(clippy::too_many_arguments)]
    pub fn add_comment(&self, canvas_id: &str, artboard_id: Option<&str>, anchor: &Value, text: &str, author: &str, held: bool,
                       meta: &Value) -> Result<Value> {
        self.add_comment_with(canvas_id, artboard_id, anchor, text, author, held, meta, &[], None)
    }

    /// Add to canvas `canvas_id`, all or none, one comment for each of `pins` (artboard or None for the canvas, anchor, text): what the
    /// person said in the chat `chat_id`, with no author name and `meta.via` "chat". Each is born "doing" and received by that chat, so it is
    /// not news to it until the person replies. Return {pins: [{id, number, artboard_id, text}]}; fail with `Bad` when `pins` is empty or
    /// the canvas belongs to another chat, which would get the replies, and `NotFound` for an unknown canvas.
    pub fn pin_said(&self, canvas_id: &str, chat_id: &str, pins: &[(Option<String>, Value, String)]) -> Result<Value> {
        if pins.is_empty() { return Err(Error::Bad("no pins".into())); }
        let of = self.one("SELECT chat_id FROM canvases WHERE id=?", params![canvas_id], canvas_id)?;
        if s(&of, "chat_id") != chat_id { return Err(Error::Bad(format!("canvas {canvas_id} belongs to another chat, which would get the replies: adopt it first"))); }
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut out = Vec::new();
        for (art, anchor, text) in pins {
            let id = insert_comment(&tx, canvas_id, art.as_deref(), anchor, text, "", false, &json!({"via": "chat"}), None)?;
            tx.execute("UPDATE comments SET state='doing', claimed_by=?1, claimed_at=?2, delivered_at=?2 WHERE id=?3", params![chat_id, now(), id])?;
            let number: i64 = tx.query_row("SELECT number FROM comments WHERE id=?", params![id], |r| r.get(0))?;
            out.push(json!({"id": id, "number": number, "artboard_id": art, "text": text}));
        }
        tx.commit()?;
        Ok(json!({"pins": out}))
    }

    /// Post a question from the agent and return it: a top-level comment by "agent" in state "asking", kept out of the chat inbox
    /// until a person answers it, which sends it to the chat with that answer. It is pinned on the element `selector` of artboard
    /// `artboard_id`, at `t` (0 to 1) along the arrow `edge` of a flow canvas, on the back-end node `node`, at `t` along the
    /// back-end wire `wire`, or, with none of these, on the canvas as a whole (anchor kind "question"). `options` (up to 6, each up
    /// to 200 characters, blank ones dropped) are answers the person picks with one click and `suggest` the 1-based number of the
    /// option the agent recommends; both go into `meta`. Fail with `Bad` for a selector without an artboard or the reverse, or a
    /// `suggest` outside the options, and `NotFound` for an unknown canvas, artboard, edge, node or wire.
    #[allow(clippy::too_many_arguments)]
    pub fn ask(&self, canvas_id: &str, text: &str, artboard_id: Option<&str>, selector: Option<&str>, edge: Option<&str>, t: f64,
               node: Option<&str>, wire: Option<&str>, options: &[String], suggest: Option<i64>) -> Result<Value> {
        let c = self.get_canvas(canvas_id)?;
        let opts: Vec<String> = options.iter().map(|o| o.trim()).filter(|o| !o.is_empty()).map(|o| o.chars().take(200).collect()).take(6).collect();
        if let Some(n) = suggest {
            if n < 1 || n as usize > opts.len() {
                return Err(Error::Bad(format!("suggest must name one of the {} options", opts.len())));
            }
        }
        let t = t.clamp(0.0, 1.0);
        let find = |list: &Value, id: &str| list.as_array().and_then(|l| l.iter().find(|x| x["id"] == id).cloned());
        let (art, anchor) = if let Some(n) = node.filter(|n| !n.is_empty()) {
            find(&c["backend"]["nodes"], n).ok_or_else(|| Error::NotFound(n.into()))?;
            (None, json!({"kind": "node", "node": n}))
        } else if let Some(w) = wire.filter(|w| !w.is_empty()) {
            let x = find(&c["backend"]["wires"], w).ok_or_else(|| Error::NotFound(w.into()))?;
            (None, json!({"kind": "wire", "wire": w, "t": t, "from": x["from"], "to": x["to"]}))
        } else if edge.is_none_or(str::is_empty) && artboard_id.is_none_or(str::is_empty) && selector.is_none_or(str::is_empty) {
            (None, json!({"kind": "question"}))
        } else if let Some(e) = edge.filter(|e| !e.is_empty()) {
            let x = find(&c["edges"], e).ok_or_else(|| Error::NotFound(e.into()))?;
            (None, json!({"kind": "edge", "edge": e, "t": t, "from": x["from"], "to": x["to"]}))
        } else if let (Some(a), Some(sel)) = (artboard_id.filter(|a| !a.is_empty()), selector.filter(|s| !s.is_empty())) {
            find(&c["artboards"], a).ok_or_else(|| Error::NotFound(a.into()))?;
            (Some(a), json!({"selector": sel, "rel": {"x": 0.5, "y": 0.5}}))
        } else {
            return Err(Error::Bad("a question needs an artboard and a selector, or an edge".into()));
        };
        let mut meta = json!({"via": "agent"});
        if !opts.is_empty() {
            meta["options"] = json!(opts);
            if let Some(n) = suggest { meta["suggest"] = json!(n); }
        }
        let q = self.add_comment(canvas_id, art, &anchor, text, "agent", false, &meta)?;
        let id = q["id"].as_i64().unwrap_or(0);
        self.write("UPDATE comments SET state='asking' WHERE id=?", params![id])?;
        self.comment(id)
    }

    /// Post on artboard `artboard_id` of `canvas_id` the agent's question asking the person to accept or refuse an intended
    /// difference between the delivered page and the approved artboard, `text` being "<item>: <reason>", and return it: an `ask`
    /// on the artboard's body with the options Accept and Refuse and `meta.kind` "divergence", `meta.of` the approved artboard it is about (this one or the one it
    /// is the republished copy of, see `ref_of`) and `meta.version` the version of it that is approved now, or on show while none is: the only one the answer counts for. Fail with `Bad` when `text` has no
    /// "item: reason" form and `NotFound` for an unknown canvas or artboard.
    pub fn diverge(&self, canvas_id: &str, artboard_id: &str, text: &str) -> Result<Value> {
        if !text.split_once(':').is_some_and(|(_, r)| !r.trim().is_empty()) {
            return Err(Error::Bad("divergence text must read \"<item>: <reason>\"".into()));
        }
        let art = self.ref_of(canvas_id, artboard_id)?;
        let of = if self.approved(&art)? { art } else {
            self.all("SELECT k FROM meta WHERE k LIKE 'verify:%' AND json_valid(v) AND json_extract(v, '$.delivered_artboard')=?", params![art])?.first().map_or(art, |r| s(r, "k")["verify:".len()..].into())
        };
        let (cid, id) = self.place_of(&of)?;
        let version = match self.all("SELECT rev FROM approvals WHERE canvas_id=? AND artboard_id=? AND rev>0 AND (canvas_id, artboard_id) NOT IN (SELECT canvas_id, artboard_id FROM imported)", params![cid, id])?.first().and_then(|r| r["rev"].as_i64()) { Some(v) => v, None => self.rev_now(&cid, &id)? };
        let q = self.ask(canvas_id, text, Some(artboard_id), Some("body"), None, 0.5, None, None, &["Accept".into(), "Refuse".into()], None)?;
        let id = q["id"].as_i64().unwrap_or(0);
        let mut meta = q["meta"].clone();
        (meta["kind"], meta["of"], meta["version"]) = (json!("divergence"), json!(of), json!(version));
        self.write("UPDATE comments SET meta=? WHERE id=?", params![meta.to_string(), id])?;
        self.comment(id)
    }

    /// Return the comment `comment_id` with the chat_id of its canvas; fail with `NotFound` when missing.
    pub fn comment(&self, comment_id: i64) -> Result<Value> {
        let r = self.one("SELECT c.*, v.chat_id FROM comments c JOIN canvases v ON v.id=c.canvas_id WHERE c.id=?", params![comment_id], &comment_id.to_string())?;
        Ok(self.comment_of(r))
    }

    /// Return the open top-level comments whose inbox sequence is above `since` from every canvas bound to `chat_id`, in the order the
    /// person left them (see `order`), with the ones the person stopped (see `stop`) until the agent hears of it once, `stopped` true, each with its artboard label, its `thread`, its `briefs` (see `briefs`: of its artboard, or of its page when it is
    /// on no stored artboard) and `redelivered`, true when it already reached the agent once (`delivered_at` set) and was not
    /// reopened since.
    pub fn inbox(&self, chat_id: &str, since: i64) -> Result<Vec<Value>> {
        self.expire_claims()?;
        let rows = self.all(&format!("SELECT c.*, v.chat_id, a.label artboard_label FROM comments c JOIN canvases v ON v.id=c.canvas_id \
                             LEFT JOIN artboards a ON a.id=c.artboard_id \
                             WHERE v.chat_id=? AND {LIVE} AND c.parent_id IS NULL AND (c.state='open' OR (c.state='held' AND c.delivered_at IS NULL AND json_extract(CASE WHEN json_valid(c.meta) THEN c.meta ELSE '{{}}' END, '$.stopped')=1)) \
                             AND c.seq>? ORDER BY COALESCE(c.rank, c.created_at), c.id"), params![chat_id, since])?;
        rows.into_iter().map(|r| {
            let mut it = self.comment_of(r);
            it["redelivered"] = json!(!it["delivered_at"].is_null());
            it["stopped"] = json!(it["state"] == "held");
            it["thread"] = self.thread(it["id"].as_i64().unwrap_or(0))?;
            let (cid, aid) = (it["canvas_id"].as_str().unwrap_or("").to_string(), it["artboard_id"].as_str().unwrap_or("").to_string());
            it["briefs"] = match self.briefs("artboard", &aid) {
                Err(Error::NotFound(_)) => match self.screen_brief(&cid, &aid) {
                    Ok(mut b) => { if let Some(o) = b.as_object_mut() { o.remove("links"); } b }
                    Err(_) => self.briefs("page", &cid)?,
                },
                r => r?,
            };
            Ok(it)
        }).collect()
    }

    /// Mark the open comments `ids` as received by the agent now (first delivery only) and return the ids of the canvases that
    /// changed. An approval, or a decision undone, asks for no work: received, it is resolved, unless someone wrote on its thread.
    pub fn deliver(&self, ids: &[i64]) -> Result<Vec<String>> {
        if ids.is_empty() { return Ok(Vec::new()); }
        let q = vec!["?"; ids.len()].join(",");
        let rows = self.all(&format!("SELECT DISTINCT canvas_id FROM comments WHERE id IN ({q}) AND delivered_at IS NULL"), params_from_iter(ids.iter()))?;
        let mut args: Vec<Sql> = vec![Sql::Real(now())];
        args.extend(ids.iter().map(|i| Sql::Integer(*i)));
        self.write(&format!("UPDATE comments SET delivered_at=? WHERE id IN ({q}) AND delivered_at IS NULL"), params_from_iter(args))?;
        self.write(&format!("UPDATE comments SET state='resolved' WHERE id IN ({q}) AND state='open' AND json_extract(CASE WHEN json_valid(anchor) THEN anchor ELSE '{{}}' END, '$.kind')='verdict' AND json_extract(CASE WHEN json_valid(anchor) THEN anchor ELSE '{{}}' END, '$.verdict')<>'rejected' \
                             AND NOT EXISTS (SELECT 1 FROM comments r WHERE r.parent_id=comments.id)"), params_from_iter(ids.iter()))?;
        for id in ids { self.heard_all(*id)?; }
        Ok(rows.iter().map(|r| s(r, "canvas_id")).collect())
    }

    /// Deliver held comments to the chat inbox at once and return how many were released: those on `artboard_id` of canvas
    /// `canvas_id` when given, else those of every canvas in the file of `canvas_id`.
    pub fn release(&self, canvas_id: &str, artboard_id: Option<&str>) -> Result<usize> {
        let (where_, args) = match artboard_id {
            Some(a) => ("canvas_id=? AND artboard_id=? AND state='held'", vec![Sql::Text(canvas_id.into()), Sql::Text(a.into())]),
            None => ("canvas_id IN (SELECT id FROM canvases WHERE file_id=(SELECT file_id FROM canvases WHERE id=?)) AND state='held'", vec![Sql::Text(canvas_id.into())]),
        };
        let ids = self.all(&format!("SELECT id FROM comments WHERE parent_id IS NULL AND {where_}"), params_from_iter(args))?;
        if ids.is_empty() { return Ok(0); }
        let list: Vec<Sql> = ids.iter().map(|r| Sql::Integer(r["id"].as_i64().unwrap_or(0))).collect();
        self.reopen(&format!("id IN ({})", vec!["?"; list.len()].join(",")), list)?;
        Ok(ids.len())
    }

    /// Return the releases for development made on any canvas of the file of `canvas_id` outside the trash, oldest first, each
    /// {id, canvas_id, state, pages}: the comment that carries it, the canvas and state of that comment, and in `pages` the
    /// released artboards of each canvas as {canvas_id, artboards: [id]}. The latest one also has `total` and `done`, how many of
    /// its artboards still exist and how many of those are delivered, all of them once the agent resolved the release.
    pub fn releases(&self, canvas_id: &str) -> Result<Value> {
        let rows = self.all("SELECT c.id, c.canvas_id, c.state, c.anchor FROM comments c JOIN canvases v ON v.id=c.canvas_id WHERE c.parent_id IS NULL AND v.deleted_at IS NULL \
                             AND (v.id=?1 OR v.file_id=(SELECT file_id FROM canvases WHERE id=?1)) AND c.anchor LIKE '%\"release\"%' ORDER BY c.id", params![canvas_id])?;
        let mut out: Vec<Value> = rows.iter().filter_map(|r| {
            let anchor = decoded(r, "anchor", json!({}));
            if anchor["kind"] != "release" { return None; }
            let pages: Vec<Value> = match anchor["pages"].as_array() {
                Some(l) => l.iter().map(|p| json!({"canvas_id": p["canvas_id"], "artboards": p["artboards"]})).collect(),
                None => vec![json!({"canvas_id": r["canvas_id"], "artboards": anchor["artboards"].as_array().cloned().unwrap_or_default()})],
            };
            Some(json!({"id": r["id"], "canvas_id": r["canvas_id"], "state": r["state"], "pages": pages}))
        }).collect();
        if let Some(last) = out.last_mut() {
            let (mut total, mut done) = (0, 0);
            for p in last["pages"].as_array().into_iter().flatten() {
                let states = self.states(p["canvas_id"].as_str().unwrap_or(""))?;
                for st in p["artboards"].as_array().into_iter().flatten().filter_map(|a| states.get(a.as_str()?)) {
                    total += 1;
                    if st == "delivered" { done += 1; }
                }
            }
            if ["resolved", "delivered"].contains(&last["state"].as_str().unwrap_or("")) { done = total; }
            (last["total"], last["done"]) = (json!(total), json!(done));
        }
        Ok(Value::Array(out))
    }

    /// Return the state of each artboard of canvas `canvas_id` by its id; empty for an unknown canvas.
    fn states(&self, canvas_id: &str) -> Result<HashMap<String, String>> {
        let dir = match self.flow_dir(canvas_id) { Err(Error::NotFound(_)) => return Ok(HashMap::new()), r => r? };
        let Some(d) = dir else {
            return Ok(self.all("SELECT id, state FROM artboards WHERE canvas_id=?", params![canvas_id])?.iter().map(|r| (s(r, "id"), s(r, "state"))).collect());
        };
        Ok(self.flow_of(canvas_id, &d).0.iter().flat_map(|f| f.data["screens"].as_array().into_iter().flatten())
            .map(|a| (a["id"].as_str().unwrap_or("").to_string(), a["state"].as_str().unwrap_or("").to_string())).collect())
    }

    /// Return what a release for development of `scope` asked on canvas `canvas_id` covers: "approved", the approved artboards of
    /// the canvas; "page", every artboard of it; "file", every artboard of every canvas of its file outside the trash. The answer is
    /// {scope, total, approves, pages}, each page {canvas_id, title, artboards: [{id, label, state, rev, approves}], skipped: [{id, label,
    /// why}]}, in the order of `ordered`. `approves` is true for an artboard not approved yet, which the release approves, and at the
    /// top counts them. `why` says what keeps an artboard out: "delivered" (it is, it is the copy a verify republished, or the
    /// agent finished its latest release and no person commented on it since), "developing" (in a release the agent did not end, or marked developing with no release), "generating", "archived",
    /// "rejected", "changed" (the person approved an earlier version and not this one), "unchosen" (another version of its screen was chosen) or, only for "approved", "unapproved". Fail with `Bad`
    /// for another scope and `NotFound` for an unknown canvas.
    pub fn handover_plan(&self, canvas_id: &str, scope: &str) -> Result<Value> {
        if !["approved", "page", "file"].contains(&scope) { return Err(Error::Bad(format!("scope must be approved, page or file: {scope}"))); }
        let file = s(&self.one("SELECT file_id FROM canvases WHERE id=?", params![canvas_id], canvas_id)?, "file_id");
        let ids = if scope == "file" { self.ordered(&file)? } else { vec![canvas_id.to_string()] };
        let mut latest: HashMap<(String, String), (i64, String)> = HashMap::new();
        for r in self.releases(canvas_id)?.as_array().into_iter().flatten() {
            for art in named(&r["pages"]) { latest.insert(art, (r["id"].as_i64().unwrap_or(0), r["state"].as_str().unwrap_or("").to_string())); }
        }
        let kept: HashSet<String> = self.all("SELECT k FROM meta WHERE k LIKE 'approved:%'", params![])?.iter().map(|r| s(r, "k")["approved:".len()..].to_string()).collect();
        let (mut pages, mut total, mut approves) = (Vec::new(), 0, 0);
        for cid in ids {
            let c = self.get_canvas(&cid)?;
            let arts = c["artboards"].as_array().cloned().unwrap_or_default();
            let text = |a: &Value, k: &str| a[k].as_str().unwrap_or("").to_string();
            let screen = |a: &Value| if a["group"].is_string() { text(a, "group") } else { text(a, "id") };
            let mut decided: HashMap<String, bool> = HashMap::new();
            for a in &arts {
                let id = text(a, "id");
                let art = if c["flow"] == true { format!("{cid}/{id}") } else { id.clone() };
                let yes = match text(a, "state").as_str() { "approved" => true, "chosen" => a["approval"]["changed"] == false, "developing" => kept.contains(&art) && a["approval"]["changed"] != true, "delivered" => kept.contains(&art), _ => false };
                decided.insert(id, yes);
            }
            let settled: HashSet<String> = arts.iter().filter(|a| decided[&text(a, "id")]).map(screen).collect();
            let shown: HashSet<String> = arts.iter().filter(|a| a["state"] == "chosen").map(screen).collect();
            let (mut list, mut skipped) = (Vec::new(), Vec::new());
            for a in &arts {
                let (id, state, label) = (text(a, "id"), text(a, "state"), text(a, "label"));
                let (ok, of) = (decided[&id], screen(a));
                let release = latest.get(&(cid.clone(), id.clone()));
                let finished = release.is_some_and(|(at, st)| ended(st) && st != "failed" && !c["comments"].as_array().into_iter().flatten()
                    .any(|m| m["artboard_id"] == id.as_str() && m["id"].as_i64() > Some(*at) && m["meta"]["via"] != "agent"));
                let why = match state.as_str() {
                    "delivered" | "generating" | "archived" | "rejected" => state.as_str(),
                    _ if finished || label.ends_with(" · Delivered") => "delivered",
                    _ if release.is_some_and(|(_, st)| !ended(st)) || (state == "developing" && release.is_none()) => "developing",
                    "active" | "chosen" if a["approval"]["changed"] == true => "changed",
                    _ if !ok && (settled.contains(&of) || (shown.contains(&of) && state != "chosen")) => "unchosen",
                    _ if !ok && scope == "approved" => "unapproved",
                    _ => "",
                };
                if why.is_empty() {
                    total += 1;
                    if !ok { approves += 1; }
                    list.push(json!({"id": id, "label": label, "state": state, "rev": a["rev"], "approves": !ok}));
                } else {
                    skipped.push(json!({"id": id, "label": label, "why": why}));
                }
            }
            pages.push(json!({"canvas_id": cid, "title": c["title"], "artboards": list, "skipped": skipped}));
        }
        Ok(json!({"scope": scope, "total": total, "approves": approves, "pages": pages}))
    }

    /// Release for development what `handover_plan` gives for `scope` on canvas `canvas_id` and return the one comment that tells
    /// the agent of that canvas. Every released artboard not approved yet becomes approved together with the comment, or nothing
    /// changes at all. The comment has `text`, `author`, no artboard and the anchor {kind: "release", scope, artboards, pages}:
    /// `artboards` the released ids of `canvas_id`, `pages` each canvas with released artboards as {canvas_id, title, artboards}.
    /// `seen`, the `pages` of the plan the person saw, must name exactly the artboards of the plan now: fail with `Conflict`
    /// otherwise, with `Bad` when there is nothing to release or for another scope, and with `NotFound` for an unknown canvas.
    pub fn hand_over(&self, canvas_id: &str, scope: &str, seen: &Value, text: &str, author: &str) -> Result<Value> {
        let _one = HANDOVER.lock().unwrap_or_else(|e| e.into_inner());
        let plan = self.handover_plan(canvas_id, scope)?;
        let now_named = named(&plan["pages"]);
        if named(seen) != now_named { return Err(Error::Conflict("the artboards to release changed since the preview".into())); }
        if now_named.is_empty() { return Err(Error::Bad("there is no artboard to release".into())); }
        let of = |p: &Value, all: bool| -> Vec<(String, String)> {
            p["artboards"].as_array().into_iter().flatten().filter(|a| all || a["approves"] == true)
                .map(|a| (a["id"].as_str().unwrap_or("").to_string(), a["state"].as_str().unwrap_or("").to_string())).collect()
        };
        let ids = |l: Vec<(String, String)>| -> Vec<String> { l.into_iter().map(|(id, _)| id).collect() };
        let (mut pages, mut here, mut loose, mut arts, mut flows) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for p in plan["pages"].as_array().into_iter().flatten() {
            let (cid, all, new) = (p["canvas_id"].as_str().unwrap_or("").to_string(), ids(of(p, true)), of(p, false));
            if all.is_empty() { continue; }
            pages.push(json!({"canvas_id": cid, "title": p["title"], "artboards": all}));
            if cid == canvas_id { here = all; }
            if new.is_empty() { continue; }
            match self.flow_dir(&cid)? {
                Some(d) => {
                    arts.extend(new.iter().map(|(id, _)| format!("{cid}/{id}")));
                    flows.push((PathBuf::from(d), new));
                }
                None => {
                    arts.extend(new.iter().map(|(id, _)| id.clone()));
                    loose.extend(ids(new));
                }
            }
        }
        let anchor = json!({"kind": "release", "scope": scope, "artboards": here, "pages": pages});
        let mut written = 0;
        let save = |written: &mut usize| -> Result<i64> {
            for (dir, new) in &flows {
                flow::approve(dir, &ids(new.clone()))?;
                *written += 1;
            }
            let mut db = self.db()?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            for id in &loose { tx.execute("UPDATE artboards SET state='approved' WHERE id=?", params![id])?; }
            for art in &arts { tx.execute("DELETE FROM meta WHERE k=?", params![format!("approved:{art}")])?; }
            let id = insert_comment(&tx, canvas_id, None, &anchor, text, author, false, &json!({"via": "release"}), None)?;
            for p in plan["pages"].as_array().into_iter().flatten() {
                for a in p["artboards"].as_array().into_iter().flatten().filter(|a| a["approves"] == true) {
                    stamp(&tx, p["canvas_id"].as_str().unwrap_or(""), a["id"].as_str().unwrap_or(""), a["rev"].as_i64().unwrap_or(0), &Said { at: Some(now()), by: author, words: "", comment: Some(id) })?;
                }
            }
            tx.commit()?;
            Ok(id)
        };
        match save(&mut written) {
            Ok(id) => self.comment(id),
            Err(e) => {
                for (dir, new) in &flows[..written] {
                    for (id, was) in new { let _ = flow::set_state(dir, id, if was == "developing" { was } else { "active" }); }
                }
                Err(e)
            }
        }
    }

    /// Return the ids of the canvases in the file of canvas `canvas_id`, itself included.
    pub fn siblings(&self, canvas_id: &str) -> Result<Vec<String>> {
        Ok(self.all("SELECT id FROM canvases WHERE file_id=(SELECT file_id FROM canvases WHERE id=?1) OR id=?1", params![canvas_id])?.iter().map(|r| s(r, "id")).collect())
    }

    /// Add a reply from a person to the top-level comment `comment_id` and return it. With `held` the comment waits with the
    /// held comments until they are released (see `release`); otherwise it goes back to the chat inbox with its whole thread, the replies held on it
    /// included, unless the person stopped it (see `stop`), which only a release undoes. `imgs` (see `images`) are written in the same transaction as the reply and before the comment
    /// returns to the inbox, so its thread never reaches the inbox showing the reply without them. Fails with `Bad` when
    /// `comment_id` is itself a reply. `key` names this sending: the same one again changes nothing and returns the reply it made
    /// the first time.
    pub fn answer_with(&self, comment_id: i64, text: &str, author: &str, held: bool, imgs: &[blob::Blob], key: Option<&str>) -> Result<Value> {
        let parent = self.comment(comment_id)?;
        if !parent["parent_id"].is_null() {
            return Err(Error::Bad(format!("comment {comment_id} is a reply; answer comment {}", parent["parent_id"])));
        }
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(id) = sent_as(&tx, key)? { return self.comment(id); }
        let id = insert_reply(&tx, &parent, text, author, "[]", key)?;
        self.attach_rows(&tx, id, imgs)?;
        if held {
            tx.execute("UPDATE comments SET state='held' WHERE id=?", params![comment_id])?;
            if !parent["delivered_at"].is_null() { tx.execute("INSERT OR IGNORE INTO meta SELECT 'heard:'||?1, COALESCE(MAX(id),0) FROM comments WHERE parent_id=?1 AND id<>?2", params![comment_id, id])?; }
        }
        else if parent["state"] != "held" || parent["meta"]["stopped"] != 1 { reopen_rows(&tx, "id=?", vec![Sql::Integer(comment_id)])?; }
        tx.commit()?;
        self.comment(id)
    }

    /// Add a reply from a person with no images; see `answer_with`.
    pub fn answer(&self, comment_id: i64, text: &str, author: &str, held: bool) -> Result<Value> {
        self.answer_with(comment_id, text, author, held, &[], None)
    }

    /// Record `text`, what the agent is doing on comment `comment_id` now (planning, editing a screen), making it the comment
    /// its chat works on now (see `queue_of`), and return the comment; fail with `NotFound` when it does not exist and `Conflict` when the
    /// person stopped it (see `stop`).
    pub fn set_step(&self, comment_id: i64, text: &str) -> Result<Value> {
        Store::not_stopped(&self.comment(comment_id)?)?;
        self.write("UPDATE comments SET step=?, step_at=? WHERE id=?", params![text, now(), comment_id])?;
        self.comment(comment_id)
    }

    /// Return, by comment id, the place in the queue of chat `chat_id` of each of its top-level comments sent and not done
    /// (open or claimed): the claimed one with the latest claim or step is the one worked on now, `{now: true, step}`, and the
    /// others are numbered in the order they were made or the person put them (see `order`), `{pos, of}`, `of` counting them all.
    fn queue_of(&self, chat_id: &str) -> Result<HashMap<i64, Value>> {
        let rows = self.all("SELECT c.id, c.state, c.step, c.step_at FROM comments c JOIN canvases v ON v.id=c.canvas_id WHERE v.chat_id=?                              AND v.deleted_at IS NULL AND c.parent_id IS NULL AND c.state IN ('open','claimed') ORDER BY COALESCE(c.rank, c.created_at), c.id", params![chat_id])?;
        let at = |r: &Map<String, Value>| r.get("step_at").and_then(Value::as_f64).unwrap_or(0.0);
        let now_id = rows.iter().filter(|r| r["state"] == "claimed").max_by(|a, b| at(a).total_cmp(&at(b))).and_then(|r| r["id"].as_i64());
        let mut out = HashMap::new();
        let waiting: Vec<i64> = rows.iter().filter_map(|r| r["id"].as_i64()).filter(|id| Some(*id) != now_id).collect();
        for (i, id) in waiting.iter().enumerate() { out.insert(*id, json!({"pos": i + 1, "of": waiting.len()})); }
        if let Some(id) = now_id {
            let r = rows.iter().find(|r| r["id"].as_i64() == Some(id)).unwrap();
            out.insert(id, json!({"now": true, "step": s(r, "step")}));
        }
        Ok(out)
    }

    /// Put the top-level comment `comment_id` right before comment `other` in the queue of its chat, or right after it with `after`, and
    /// return it. The others keep their order. Fail with `Bad` when the two are not different comments waiting in the same queue, and
    /// `NotFound` when `comment_id` does not exist.
    pub fn order(&self, comment_id: i64, other: i64, after: bool) -> Result<Value> {
        let chat = self.comment(comment_id)?["chat_id"].clone();
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let queue: Vec<(i64, f64)> = {
            let mut q = tx.prepare("SELECT c.id, COALESCE(c.rank, c.created_at) k FROM comments c JOIN canvases v ON v.id=c.canvas_id WHERE v.chat_id=? AND v.deleted_at IS NULL \
                                    AND c.parent_id IS NULL AND c.state IN ('open','claimed') ORDER BY k, c.id")?;
            let r = q.query_map(params![chat.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            r
        };
        let mut ids: Vec<i64> = queue.iter().map(|(id, _)| *id).filter(|id| *id != comment_id).collect();
        let at = ids.iter().position(|id| *id == other).filter(|_| ids.len() + 1 == queue.len())
            .ok_or_else(|| Error::Bad(format!("comments {comment_id} and {other} are not waiting in the same queue")))?;
        ids.insert(if after { at + 1 } else { at }, comment_id);
        for (id, (was, k)) in ids.iter().zip(&queue) {
            if id != was { tx.execute("UPDATE comments SET rank=? WHERE id=?", params![k, id])?; }
        }
        tx.commit()?;
        self.comment(comment_id)
    }

    /// Stop the agent on the top-level comment `comment_id`, claimed or marked doing: the comment goes back to the ones the person keeps
    /// (held, see `release`), the live status of its canvas clears, the agent hears of it in its inbox and can no longer report a step on it. Return
    /// the comment; fail with `Conflict` when no agent works on it and `NotFound` when it does not exist.
    pub fn stop(&self, comment_id: i64) -> Result<Value> {
        self.comment(comment_id)?;
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let seq = next_seq(&tx)?;
        let n = tx.execute("UPDATE comments SET state='held', claimed_by=NULL, claimed_at=NULL, delivered_at=NULL, step='', seq=?, meta=json_set(CASE WHEN json_valid(meta) THEN meta ELSE '{}' END, '$.stopped', 1) \
                            WHERE id=? AND parent_id IS NULL AND state IN ('claimed','doing')", params![seq, comment_id])?;
        if n != 1 { return Err(Error::Conflict(format!("no agent works on comment {comment_id}"))); }
        tx.commit()?;
        let c = self.comment(comment_id)?;
        self.set_status(c["canvas_id"].as_str().unwrap_or(""), "", &[], 0)?;
        Ok(c)
    }

    /// Fail with `Conflict` when the person stopped the agent on comment `c` (see `stop`).
    fn not_stopped(c: &Value) -> Result<()> {
        if c["state"] != "held" || c["meta"]["stopped"] != 1 { return Ok(()); }
        Err(Error::Conflict(format!("the person stopped comment {}: leave it and go on to the next one", c["id"])))
    }

    /// Claim the open top-level comment `comment_id` for `chat_id` and return it with its `thread`; fail with `Conflict` when it is
    /// not open or its canvas belongs to another chat, and `NotFound` when it does not exist.
    pub fn claim(&self, comment_id: i64, chat_id: &str) -> Result<Value> {
        self.comment(comment_id)?;
        let n = self.write("UPDATE comments SET state='claimed', claimed_by=?1, claimed_at=?2, step='', step_at=?2 WHERE id=?3 AND parent_id IS NULL AND state IN ('open','doing') \
                            AND canvas_id IN (SELECT id FROM canvases WHERE chat_id=?1)", params![chat_id, now(), comment_id])?.0;
        if n != 1 {
            return Err(Error::Conflict(format!("comment {comment_id} is not open for chat {chat_id}")));
        }
        self.heard_all(comment_id)?;
        let mut out = self.comment(comment_id)?;
        out["thread"] = self.thread(comment_id)?;
        Ok(out)
    }

    /// Keep that the agent received every reply comment `comment_id` has now.
    fn heard_all(&self, comment_id: i64) -> Result<()> {
        self.write("INSERT OR REPLACE INTO meta SELECT 'heard:'||?1, MAX(id) FROM comments WHERE parent_id=?1 HAVING MAX(id) IS NOT NULL", params![comment_id])?;
        Ok(())
    }

    /// Return comment `comment_id` when the agent received every reply the person sent on it, in its inbox or on claiming it; otherwise fail with `Conflict`,
    /// whose message has the text and the image files of the ones it did not, which counts as receiving them. While the person still holds the comment (see `answer_with`), the message has
    /// no text of theirs and tells the agent to wait, or to leave the comment when the person stopped it (see `stop`), and the replies stay to be received. Fail with `NotFound` for an unknown comment.
    pub fn caught_up(&self, comment_id: i64) -> Result<Value> {
        let c = self.comment(comment_id)?;
        let from = self.all("SELECT CAST(v AS INTEGER) n FROM meta WHERE k='heard:'||?", params![comment_id])?.first().and_then(|r| r["n"].as_i64())
            .unwrap_or(if c["delivered_at"].is_null() { 0 } else { i64::MAX });
        let unread = self.all("SELECT id, text FROM comments WHERE parent_id=? AND id>? AND author<>'agent' ORDER BY id", params![comment_id, from])?;
        if unread.is_empty() { return Ok(c); }
        if c["state"] == "held" {
            Store::not_stopped(&c)?;
            return Err(Error::Conflict(format!("the person is still writing on comment {comment_id}, so nothing was closed. Wait: it comes back to your inbox when they send it")));
        }
        let new = unread.iter().map(|r| {
            let images: Vec<String> = self.images_of(r["id"].as_i64().unwrap_or(0))?.as_array().into_iter().flatten().filter_map(|i| i["path"].as_str().map(|p| format!("image {p}"))).collect();
            Ok(std::iter::once(s(r, "text")).chain(images).collect::<Vec<_>>().join("\n"))
        }).collect::<Result<Vec<_>>>()?;
        self.heard_all(comment_id)?;
        Err(Error::Conflict(format!("the person answered comment {comment_id} and you had not read it, so nothing was closed. They wrote: {}. Do what it asks, then run this again", json!(new.join("\n")))))
    }

    /// Return the replies under comment `comment_id`, oldest first, as {id, author, text, files, images} (see `images_of`).
    fn thread(&self, comment_id: i64) -> Result<Value> {
        self.all("SELECT id, author, text, files FROM comments WHERE parent_id=? ORDER BY id", params![comment_id])?.into_iter()
            .map(|t| Ok(json!({"id": t["id"], "author": t["author"], "text": t["text"], "files": decoded(&t, "files", json!([])),
                               "images": self.images_of(t["id"].as_i64().unwrap_or(0))?}))).collect::<Result<Vec<_>>>().map(Value::Array)
    }

    /// Add an agent reply listing the touched `files` under the top-level comment `comment_id` and return the reply; fail with
    /// `Bad` when `comment_id` is itself a reply.
    pub fn reply(&self, comment_id: i64, text: &str, files: &[Value]) -> Result<Value> {
        let parent = self.comment(comment_id)?;
        if !parent["parent_id"].is_null() {
            return Err(Error::Bad(format!("comment {comment_id} is a reply; reply to comment {}", parent["parent_id"])));
        }
        let id = insert_reply(&self.db()?, &parent, text, "agent", &Value::Array(files.to_vec()).to_string(), None)?;
        self.comment(id)
    }

    /// Put the top-level comment `comment_id` in `state` and return it, after posting `text` as an agent reply when it is not
    /// empty: "doing" while the agent works on it, "delivered" once its artboard may be delivered (see `require_delivery`),
    /// "review" when it waits for the person to check it, neither with an answer of the person the agent did not receive, and none of the three with one the person still holds (see `caught_up`). Marking it doing is a sign of life, as `set_step` is. The state stays until it changes again, the agent reopens it or the
    /// person replies. Fail with `Bad` for another state, a reply, or "delivered" without proof (a comment with no artboard never
    /// has one), `Conflict` for "doing" on a comment the person stopped (see `stop`), and `NotFound` for an unknown comment.
    pub fn set_comment_state(&self, comment_id: i64, state: &str, text: &str) -> Result<Value> {
        let c = self.comment(comment_id)?;
        if !["doing", "delivered", "review"].contains(&state) || !c["parent_id"].is_null() {
            return Err(Error::Bad(format!("comment {comment_id}: state must be doing, delivered or review")));
        }
        if state == "doing" { Store::not_stopped(&c)?; }
        if state != "doing" || c["state"] == "held" { self.caught_up(comment_id)?; }
        if state == "delivered" {
            let art = c["artboard_id"].as_str().map(|a| self.ref_of(c["canvas_id"].as_str().unwrap_or(""), a)).transpose()?;
            self.require_delivery(art.as_deref(), &format!("comment {comment_id}"))?;
        }
        if !text.is_empty() { self.reply(comment_id, text, &[])?; }
        self.write("UPDATE comments SET state=?1, step_at=CASE WHEN ?1='doing' THEN ?2 ELSE step_at END WHERE id=?3", params![state, now(), comment_id])?;
        self.comment(comment_id)
    }

    /// Send the resolved, answered, failed, delivered or review top-level comment `comment_id` back to open in its chat's inbox, after posting `text`
    /// as an agent reply when it is not empty, and return it. Fail with `Bad` for a reply or a comment that is not closed and
    /// `NotFound` for an unknown comment.
    pub fn reopen_comment(&self, comment_id: i64, text: &str) -> Result<Value> {
        let c = self.comment(comment_id)?;
        if !c["parent_id"].is_null() || !["resolved", "answered", "failed", "delivered", "review"].contains(&c["state"].as_str().unwrap_or("")) {
            return Err(Error::Bad(format!("comment {comment_id} is not a closed comment")));
        }
        if !text.is_empty() { self.reply(comment_id, text, &[])?; }
        self.reopen("id=?", vec![Sql::Integer(comment_id)])?;
        self.comment(comment_id)
    }

    /// Close comment `comment_id` and return it, in state "answered" when `answered` is true and "resolved" otherwise.
    pub fn resolve(&self, comment_id: i64, answered: bool) -> Result<Value> {
        self.write("UPDATE comments SET state=? WHERE id=?", params![if answered { "answered" } else { "resolved" }, comment_id])?;
        self.comment(comment_id)
    }

    /// Resolve the approvals still open in the inbox for each artboard that the release `release` (a comment as `comment` returns it)
    /// covers and that may be delivered (see `require_delivery`), and return the ids of the canvases that changed. An approval with a
    /// reply on it stays open, and so does the one of an artboard rejected, held or without proof. The approval itself never changes.
    pub fn close_approvals(&self, release: &Value) -> Result<Vec<String>> {
        let one = [json!({"canvas_id": release["canvas_id"], "artboards": release["anchor"]["artboards"]})];
        let mut changed = Vec::new();
        for page in release["anchor"]["pages"].as_array().map_or(&one[..], Vec::as_slice) {
            let cid = page["canvas_id"].as_str().unwrap_or("");
            let mut closed = 0;
            for id in page["artboards"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                let open = self.all("SELECT id FROM comments WHERE canvas_id=?1 AND artboard_id=?2 AND parent_id IS NULL AND state='open' AND json_valid(anchor) \
                                     AND json_extract(anchor, '$.kind')='verdict' AND json_extract(anchor, '$.verdict')='approved' \
                                     AND NOT EXISTS (SELECT 1 FROM comments r WHERE r.parent_id=comments.id)", params![cid, id])?;
                if open.is_empty() || !self.ref_of(cid, id).is_ok_and(|a| self.require_delivery(Some(&a), id).is_ok()) { continue; }
                for c in &open { closed += self.write("UPDATE comments SET state='resolved' WHERE id=? AND state='open'", params![c["id"].as_i64()])?.0; }
            }
            if closed > 0 { changed.push(cid.to_string()); }
        }
        Ok(changed)
    }

    /// Delete the top-level comment `comment_id` with all its replies and return {id, canvas_id}; fail with `NotFound` when there
    /// is no such comment and `Bad` when `comment_id` is a reply.
    pub fn delete(&self, comment_id: i64) -> Result<Value> {
        let c = self.comment(comment_id)?;
        if !c["parent_id"].is_null() {
            return Err(Error::Bad(format!("comment {comment_id} is a reply; delete comment {}", c["parent_id"])));
        }
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM refs WHERE artboard_id IN (SELECT 'c:'||id FROM comments WHERE id=?1 OR parent_id=?1)", params![comment_id])?;
        tx.execute("DELETE FROM comments WHERE id=?1 OR parent_id=?1", params![comment_id])?;
        tx.execute("DELETE FROM blobs WHERE sha NOT IN (SELECT sha FROM refs)", [])?;
        tx.commit()?;
        Ok(json!({"id": comment_id, "canvas_id": c["canvas_id"]}))
    }

    /// Mark comment `comment_id` as failed with `reason` and return it; fail, changing nothing, when the person sent or still holds an answer the agent did not receive (see `caught_up`).
    pub fn fail(&self, comment_id: i64, reason: &str) -> Result<Value> {
        self.caught_up(comment_id)?;
        self.write("UPDATE comments SET state='failed', reason=? WHERE id=?", params![reason, comment_id])?;
        self.comment(comment_id)
    }

    /// Show `text` as the agent's live status on canvas `canvas_id` for `ttl` seconds, highlighting `artboards`, and return
    /// {text, artboards}; an empty text clears it.
    pub fn set_status(&self, canvas_id: &str, text: &str, artboards: &[Value], ttl: i64) -> Result<Value> {
        let until = if text.is_empty() { 0.0 } else { now() + ttl as f64 };
        self.write("UPDATE canvases SET status_text=?, status_artboards=?, status_until=? WHERE id=?",
                   params![text, Value::Array(artboards.to_vec()).to_string(), until, canvas_id])?;
        Ok(json!({"text": text, "artboards": if text.is_empty() { vec![] } else { artboards.to_vec() }}))
    }

    /// Record `agent`, the name an agent gave with its cursor on canvas `canvas_id`, replacing the one recorded before.
    pub fn set_agent(&self, canvas_id: &str, agent: &str) -> Result<()> {
        self.write("INSERT OR REPLACE INTO meta VALUES (?, ?)", params![format!("agent:{canvas_id}"), agent])?;
        Ok(())
    }

    /// Record `host`, the id under which the app running chat `chat_id` shows it (a `local_…` session of the Claude desktop
    /// app, or a `session_…` / `cse_…` session of claude.ai/code), replacing the one recorded before; an empty `host` changes
    /// nothing.
    pub fn set_host(&self, chat_id: &str, host: &str) -> Result<()> {
        if chat_id.is_empty() || host.is_empty() { return Ok(()); }
        self.write("INSERT OR REPLACE INTO meta VALUES (?, ?)", params![format!("host:{chat_id}"), host])?;
        Ok(())
    }

    /// Set the picture of agent `chat_id` on the canvas and return {chat_id, avatar}: a text of 1 to 16 characters without `<` or
    /// `>` that does not start with `data:` (a letter or an emoji), a base64 `data:image/` URI of an SVG, PNG, JPEG, WebP or GIF
    /// of at most 128 KB, or "" to go back to the initials of its label. Fail with `Bad` for anything else.
    pub fn set_avatar(&self, chat_id: &str, avatar: &str) -> Result<Value> {
        let a = avatar.trim();
        let img = ["svg+xml", "png", "jpeg", "webp", "gif"].iter().any(|t| {
            a.strip_prefix("data:image/").and_then(|r| r.strip_prefix(t)).and_then(|r| r.strip_prefix(";base64,"))
                .is_some_and(|d| !d.is_empty() && d.bytes().all(|c| c.is_ascii_alphanumeric() || b"+/=".contains(&c)))
        });
        let ok = if img { a.len() <= 131072 } else { a.chars().count() <= 16 && !a.starts_with("data:") && !a.contains(['<', '>']) };
        if !a.is_empty() && !ok {
            return Err(Error::Bad("avatar must be a letter or emoji (up to 16 characters) or a base64 data:image URI of an svg, png, jpeg, webp or gif up to 128 KB".into()));
        }
        let key = format!("avatar:{chat_id}");
        if a.is_empty() { self.write("DELETE FROM meta WHERE k=?", params![key])?; }
        else { self.write("INSERT OR REPLACE INTO meta VALUES (?, ?)", params![key, a])?; }
        Ok(json!({"chat_id": chat_id, "avatar": a}))
    }

    /// Return the notes the agent left on canvas `canvas_id`, oldest first, as [{id, artboard_id, text, at}]; fail with
    /// `NotFound` for an unknown canvas.
    pub fn notes(&self, canvas_id: &str) -> Result<Value> {
        self.one("SELECT id FROM canvases WHERE id=?", params![canvas_id], canvas_id)?;
        let v = self.all("SELECT v FROM meta WHERE k=?", params![format!("notes:{canvas_id}")])?.first().map(|r| s(r, "v"));
        Ok(v.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_else(|| json!([])))
    }

    /// Leave the agent a note on canvas `canvas_id` (about artboard `artboard_id` when not empty), or remove note `drop` when
    /// given, and return the notes as `notes` does. A note holds 1 to 2000 characters and never reaches the person's inbox or
    /// the page. Fail with `NotFound` for an unknown canvas and `Bad` for an empty or longer text.
    pub fn note(&self, canvas_id: &str, text: &str, artboard_id: &str, drop: Option<i64>) -> Result<Value> {
        self.one("SELECT id FROM canvases WHERE id=?", params![canvas_id], canvas_id)?;
        self.alter(&format!("notes:{canvas_id}"), |kept| {
            let mut out: Vec<Value> = kept.as_array().cloned().unwrap_or_default();
            let id = |n: &Value| n["id"].as_i64().unwrap_or(0);
            match drop {
                Some(d) => out.retain(|n| id(n) != d),
                None => {
                    let t = text.trim();
                    if t.is_empty() || t.chars().count() > 2000 { return Err(Error::Bad("a note holds 1 to 2000 characters".into())); }
                    let next = out.iter().map(id).max().unwrap_or(0) + 1;
                    out.push(json!({"id": next, "artboard_id": artboard_id, "text": t, "at": now()}));
                }
            }
            *kept = Value::Array(out);
            Ok(())
        })
    }

    /// Return the shapes drawn on canvas `canvas_id`, in drawing order: the sections, texts, lists, checks, questions, notes and arrows
    /// written on the page, each as `shapes::shape_of` describes it; fail with `NotFound` for an unknown canvas.
    pub fn shapes(&self, canvas_id: &str) -> Result<Value> {
        self.one("SELECT id FROM canvases WHERE id=?", params![canvas_id], canvas_id)?;
        let v = self.all("SELECT v FROM meta WHERE k=?", params![format!("shapes:{canvas_id}")])?.first().map(|r| s(r, "v"));
        Ok(v.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_else(|| json!([])))
    }

    /// Write the shapes `put` on canvas `canvas_id` and remove the ones whose id is in `drop`, all or nothing, and return the shapes as
    /// `shapes` does. A shape whose id is there changes only in the fields sent (see `shapes::merged`); any other is added at the end, with
    /// the id sent or a new one, as written by `by` ("agent" or "person"). A canvas holds at most 500 shapes.
    ///
    /// A new question posts its text as a comment of the agent in state "asking", with its `options` and `suggest` (see
    /// `shapes::options`), so the person can answer it from the page or from the panel; while it waits, a new text or new options change that
    /// comment, and removing the question resolves it. When a person (`author`) ticks a check, its state (see `shapes::ticks`) goes to the
    /// agent's inbox as a comment on the shape; until the agent receives it, the next ticks change that same comment. Removing a shape
    /// removes the arrows that end on it. What a person moved, edited or ticked stays when the agent writes the same shape again as it was
    /// before (see `shapes::respecting`); the agent changes it by sending another value. A shape of the agent that a person removed stays
    /// out when the agent writes it again, with the arrows sent to end on it, until the agent names it in `drop` or a person puts it back.
    ///
    /// Fail with `NotFound` for an unknown canvas, or an arrow that ends on a shape or artboard that does not exist, and `Bad` for a
    /// shape outside the bounds of `shapes::shape_of`.
    pub fn draw(&self, canvas_id: &str, put: &[Value], drop: &[String], by: &str, author: &str) -> Result<Value> {
        self.one("SELECT id FROM canvases WHERE id=?", params![canvas_id], canvas_id)?;
        let arts = if put.iter().any(|v| !v["from"]["artboard"].is_null() || !v["to"]["artboard"].is_null()) { self.get_canvas(canvas_id)?["artboards"].take() } else { Value::Null };
        let key = format!("shapes:{canvas_id}");
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let was: Option<String> = tx.query_row("SELECT v FROM meta WHERE k=?", params![key], |r| r.get(0)).optional()?;
        let mut out: Vec<Value> = was.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
        let cut = format!("shapes-cut:{canvas_id}");
        let was: Option<String> = tx.query_row("SELECT v FROM meta WHERE k=?", params![cut], |r| r.get(0)).optional()?;
        let before: Vec<String> = was.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
        let mut gone = before.clone();
        if by == "agent" { gone.retain(|g| !drop.contains(g)); }
        else {
            gone.retain(|g| !put.iter().any(|v| v["id"] == g.as_str()));
            gone.extend(out.iter().filter(|x| x["by"] == "agent").filter_map(|x| x["id"].as_str()).filter(|i| drop.iter().any(|d| d == i)).map(String::from));
        }
        let lost = |v: &Value| by == "agent" && [&v["id"], &v["from"]["shape"], &v["to"]["shape"]].iter().any(|i| gone.iter().any(|g| **i == g.as_str()));
        for x in out.iter().filter(|x| drop.iter().any(|d| x["id"] == d.as_str())) {
            tx.execute("UPDATE comments SET state='resolved' WHERE id=? AND canvas_id=? AND state='asking'", params![x["ask"].as_i64(), canvas_id])?;
        }
        out.retain(|x| !drop.iter().any(|d| x["id"] == d.as_str()));
        let mut arrows = Vec::new();
        for v in put.iter().filter(|v| !lost(v)) {
            let at = v["id"].as_str().and_then(|i| out.iter().position(|x| x["id"] == i));
            let mut item = match at {
                Some(p) => {
                    let (put, was) = if by == "agent" { shapes::respecting(&out[p], v) } else { (v.clone(), Value::Null) };
                    let mut x = shapes::merged(&out[p], &put)?;
                    let was = if by == "agent" { was } else { shapes::remember(&out[p], &x) };
                    if was.as_object().is_some_and(|w| !w.is_empty()) { x["was"] = was; }
                    x
                }
                None if out.len() >= MAX_SHAPES => return Err(Error::Bad(format!("a canvas holds at most {MAX_SHAPES} shapes"))),
                None => {
                    let mut x = shapes::shape_of(v, shapes::id_of(v, new_id)?)?;
                    x["by"] = json!(by);
                    if by == "agent" && x["kind"] == "section" && x["color"].is_null() { x["color"] = json!("blue"); }
                    if let Some(o) = x.as_object_mut() { o.remove("ask"); }
                    x
                }
            };
            let anchor = json!({"kind": "shape", "shape": item["id"]});
            if item["kind"] == "arrow" { arrows.push(item.clone()); }
            if item["kind"] == "question" {
                let text = item["text"].as_str().filter(|t| !t.is_empty()).ok_or_else(|| Error::Bad("a question needs a text".into()))?;
                match item["ask"].as_i64() {
                    Some(q) => {
                        tx.execute("UPDATE comments SET text=? WHERE id=? AND canvas_id=? AND state='asking'", params![text, q, canvas_id])?;
                        if !v["options"].is_null() {
                            tx.execute("UPDATE comments SET meta=json_patch(COALESCE(meta, '{}'), ?) WHERE id=? AND canvas_id=? AND state='asking'", params![Value::Object(shapes::options(v)?).to_string(), q, canvas_id])?;
                        }
                    }
                    None => {
                        let mut meta = shapes::options(v)?;
                        meta.retain(|_, x| !x.is_null());
                        meta.insert("via".into(), json!("agent"));
                        let q = insert_comment(&tx, canvas_id, None, &anchor, text, "agent", false, &Value::Object(meta), None)?;
                        tx.execute("UPDATE comments SET state='asking' WHERE id=?", params![q])?;
                        item["ask"] = json!(q);
                    }
                }
            }
            if let (Some(p), "person", "check") = (at, by, item["kind"].as_str().unwrap_or("")) {
                let done = |x: &Value| x["items"].as_array().into_iter().flatten().map(|i| i["done"].clone()).collect::<Vec<_>>();
                if done(&out[p]) != done(&item) {
                    let text = shapes::ticks(&item);
                    let n = tx.execute("UPDATE comments SET text=? WHERE canvas_id=? AND state='open' AND delivered_at IS NULL AND json_extract(CASE WHEN json_valid(meta) THEN meta ELSE '{}' END, '$.via')='ticks' AND json_extract(CASE WHEN json_valid(anchor) THEN anchor ELSE '{}' END, '$.shape')=?",
                                       params![text, canvas_id, item["id"].as_str()])?;
                    if n == 0 { insert_comment(&tx, canvas_id, None, &anchor, &text, author, false, &json!({"via": "ticks"}), None)?; }
                }
            }
            match at { Some(p) => out[p] = item, None => out.push(item) }
        }
        for (a, k) in arrows.iter().flat_map(|a| [(a, "from"), (a, "to")]) {
            let (list, id) = if a[k]["shape"].is_null() { (arts.as_array().cloned().unwrap_or_default(), &a[k]["artboard"]) } else { (out.iter().filter(|x| x["kind"] != "arrow").cloned().collect(), &a[k]["shape"]) };
            if !list.iter().any(|x| x["id"] == *id) { return Err(Error::NotFound(format!("{k} of arrow {}: {id}", a["id"]))); }
        }
        shapes::prune(&mut out);
        tx.execute("INSERT OR REPLACE INTO meta VALUES (?, ?)", params![key, Value::Array(out.clone()).to_string()])?;
        if gone != before { tx.execute("INSERT OR REPLACE INTO meta VALUES (?, ?)", params![cut, json!(gone).to_string()])?; }
        tx.commit()?;
        Ok(Value::Array(out))
    }

    /// Return the picture of agent `chat_id` set with `set_avatar`, or "" when it has none.
    pub fn avatar(&self, chat_id: &str) -> Result<String> {
        Ok(self.all("SELECT v FROM meta WHERE k=?", params![format!("avatar:{chat_id}")])?.first().map(|r| s(r, "v")).unwrap_or_default())
    }

    /// Bind canvas `canvas_id` to the chat `chat_id`, which then receives its pending and in-progress comments, and return
    /// {id, chat_id, chat_label}; fail with `NotFound` for an unknown canvas.
    pub fn adopt(&self, canvas_id: &str, chat_id: &str, chat_label: &str) -> Result<Value> {
        self.one("SELECT id FROM canvases WHERE id=?", params![canvas_id], canvas_id)?;
        self.write("UPDATE canvases SET chat_id=?, chat_label=? WHERE id=?", params![chat_id, chat_label, canvas_id])?;
        self.reopen("canvas_id=? AND state IN ('open', 'claimed')", vec![Sql::Text(canvas_id.into())])?;
        Ok(json!({"id": canvas_id, "chat_id": chat_id, "chat_label": chat_label}))
    }

    /// Return {src, width, height, rev} of the first artboard of canvas `canvas_id` (the first of its flow folder, or its first
    /// published artboard), or null when it has none that can be shown; `rev` changes whenever that artboard does (its revision,
    /// or the `flow::revision` of its flow file), so a picture of it can be cached under it.
    fn cover(&self, canvas_id: &str, flow_dir: Option<&str>) -> Result<Value> {
        if let Some(d) = flow_dir.map(|d| self.at(canvas_id, d)) {
            let data: Value = shelf::text(&Path::new(&d).join("flow.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
            return Ok(data["screens"].get(0).and_then(|s| s["file"].as_str().map(|f| (s, f.replace('\\', "/"))))
                .map(|(s, f)| {
                    let f = f.trim_start_matches("./").to_string();
                    let view_h = flow::window_height(s["viewport_height"].as_f64(), s["width"].as_i64().unwrap_or(1440));
                    let rev = shelf::stat(&Path::new(&d).join(&f)).map(|m| flow::revision(m.ns, view_h).to_string()).unwrap_or_default();
                    json!({"src": format!("/f/{canvas_id}/{f}"), "width": s.get("width").cloned().unwrap_or(json!(1440)),
                           "height": s.get("height").cloned().unwrap_or(json!(900)), "rev": rev})
                })
                .unwrap_or(Value::Null));
        }
        let rows = self.all("SELECT id, width, height, rev FROM artboards WHERE canvas_id=? AND state!='generating' ORDER BY pos LIMIT 1", params![canvas_id])?;
        Ok(rows.first().map(|r| json!({"src": format!("/a/{}", s(r, "id")), "width": r["width"], "height": r["height"], "rev": r["rev"].to_string()})).unwrap_or(Value::Null))
    }

    /// Return the files, most recently changed first, as {id, title, chat_id, folder_id, archived_at, status, chat_label, canvases,
    /// first_canvas, open, asking, updated_at, cover}: `folder_id` is the folder holding the file (null for Drafts), `status` its
    /// situation (see `set_file_status`, "" when none was set),
    /// `archived_at` the time the file was archived (null when it is not), `open` counts the comments waiting for the agent and `asking` the agent's questions waiting for a
    /// person, `updated_at` is the latest change to the file, its screens or its comments, and `cover` the first screen of its
    /// first canvas, or null. With `q`, only files whose title, a canvas title, a screen label or a comment text contains `q`
    /// (case ignored) are returned. Files in the trash are left out; with `trash`, only they are returned, each with the
    /// `deleted_at` time it went there (null for the others). Files in the trash for more than 14 days are first deleted for good.
    pub fn list_files(&self, q: &str, trash: bool) -> Result<Value> {
        self.expire_claims()?;
        self.purge_expired()?;
        let version = self.version()?;
        if let Some((v, cq, ct, list)) = &*self.files.lock().unwrap_or_else(|e| e.into_inner()) {
            if *v == version && cq == q && *ct == trash { return Ok(list.clone()); }
        }
        let cond = if trash { "f.deleted_at IS NOT NULL" } else { "f.deleted_at IS NULL" };
        let (search, args) = if q.trim().is_empty() {
            (String::new(), Vec::new())
        } else {
            let like = format!("%{}%", q.trim().to_lowercase().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
            let e = "ESCAPE '\\'";
            (format!("AND (lower(f.title) LIKE ?1 {e} OR EXISTS (SELECT 1 FROM canvases v WHERE v.file_id=f.id AND (lower(v.title) LIKE ?1 {e} \
                      OR EXISTS (SELECT 1 FROM artboards a WHERE a.canvas_id=v.id AND lower(a.label) LIKE ?1 {e}) \
                      OR EXISTS (SELECT 1 FROM comments c WHERE c.canvas_id=v.id AND lower(c.text) LIKE ?1 {e}))))"), vec![Sql::Text(like)])
        };
        let where_ = format!("WHERE {cond} {search}");
        let rows = self.all(&format!(
            "SELECT f.id, f.title, f.chat_id, f.folder_id, f.deleted_at, f.archived_at, COALESCE(f.status, '') status, \
             COALESCE((SELECT chat_label FROM canvases v WHERE v.file_id=f.id ORDER BY v.created_at DESC LIMIT 1), '') chat_label, \
             (SELECT COUNT(*) FROM canvases v WHERE v.file_id=f.id AND v.deleted_at IS NULL) canvases, \
             (SELECT COUNT(*) FROM comments c JOIN canvases v ON v.id=c.canvas_id WHERE v.file_id=f.id AND c.parent_id IS NULL AND c.state='open') open, \
             (SELECT COUNT(*) FROM comments c JOIN canvases v ON v.id=c.canvas_id WHERE v.file_id=f.id AND c.parent_id IS NULL AND c.state='asking') asking, \
             MAX(f.created_at, COALESCE((SELECT MAX(v.created_at) FROM canvases v WHERE v.file_id=f.id), 0), \
             COALESCE((SELECT MAX(a.updated_at) FROM artboards a JOIN canvases v ON v.id=a.canvas_id WHERE v.file_id=f.id), 0), \
             COALESCE((SELECT MAX(c.created_at) FROM comments c JOIN canvases v ON v.id=c.canvas_id WHERE v.file_id=f.id), 0)) updated_at \
             FROM files f {where_} ORDER BY updated_at DESC"), params_from_iter(args))?;
        let mut out = Vec::new();
        for mut r in rows {
            let order = self.ordered(&s(&r, "id"))?;
            let first = match order.first() { Some(id) => self.all("SELECT id, flow_dir FROM canvases WHERE id=?", params![id])?, None => Vec::new() };
            let (fc, cover) = match first.first() {
                Some(f) => (f["id"].clone(), self.cover(&s(f, "id"), f.get("flow_dir").and_then(Value::as_str))?),
                None => (Value::Null, Value::Null),
            };
            r.insert("first_canvas".into(), fc);
            r.insert("cover".into(), cover);
            out.push(Value::Object(r));
        }
        let out = Value::Array(out);
        *self.files.lock().unwrap_or_else(|e| e.into_inner()) = Some((version, q.to_string(), trash, out.clone()));
        Ok(out)
    }

    /// Return the (id, label) of each artboard of canvas `canvas_id`, whose `flow_data` is `flow`, without reading their pages.
    fn boards(&self, canvas_id: &str, flow: &Option<(PathBuf, Value)>) -> Result<Vec<(String, String)>> {
        Ok(match flow {
            Some((_, data)) => data["screens"].as_array().into_iter().flatten().flat_map(|x| std::iter::once(x).chain(x["variants"].as_array().into_iter().flatten()))
                .map(|x| (x["id"].as_str().unwrap_or("").to_string(), x["label"].as_str().unwrap_or("").to_string())).collect(),
            None => self.all("SELECT id, label FROM artboards WHERE canvas_id=? ORDER BY pos", params![canvas_id])?.iter().map(|a| (s(a, "id"), s(a, "label"))).collect(),
        })
    }

    /// Return where the files outside the trash say `q`, whatever its case, in the name or the text an artboard shows and in the comments and their
    /// replies, as {places, more}: each place is {file, title, canvas, page, artboard, label, text} with the words around it (see
    /// `around`) and, in a comment, its number `comment` (of the comment, for a reply); `more` is true when there are over 100, the most it returns.
    pub fn places(&self, q: &str) -> Result<Value> {
        let what = q.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        if what.is_empty() { return Err(Error::Bad("give the text to look for".into())); }
        let mut out = Vec::new();
        for c in self.all("SELECT v.id, v.title page, f.id file, f.title FROM canvases v JOIN files f ON f.id=v.file_id WHERE v.deleted_at IS NULL AND f.deleted_at IS NULL ORDER BY v.created_at DESC", params![])? {
            let id = s(&c, "id");
            let flow = self.flow_data(&id).unwrap_or(None);
            let boards = self.boards(&id, &flow)?;
            let mut put = |artboard: &Value, comment: Option<&Value>, text: &str| {
                let Some(found) = around(text, &what) else { return };
                let label = boards.iter().find(|b| *artboard == json!(b.0)).map(|b| b.1.clone());
                let mut p = json!({"file": c["file"], "title": c["title"], "canvas": id, "page": c["page"], "artboard": artboard, "label": label, "text": found});
                if let Some(n) = comment { p["comment"] = n.clone(); }
                out.push(p);
            };
            for (aid, label) in &boards {
                let html = self.page(&id, &flow, aid).map(|(h, _)| match &flow { Some((dir, _)) => flow::assemble(dir, &h).0, None => h }).unwrap_or_default();
                put(&json!(aid), None, &format!("{label} · {}", crate::node::text_of(&html)));
            }
            for r in self.all("SELECT COALESCE(parent_id, id) at, artboard_id, text FROM comments WHERE canvas_id=? ORDER BY id", params![id])? {
                put(&r["artboard_id"], Some(&r["at"]), &s(&r, "text"));
            }
            if out.len() > 100 { break; }
        }
        let more = out.len() > 100;
        out.truncate(100);
        Ok(json!({"places": out, "more": more}))
    }

    /// Return the agents, one per chat that owns a file, as {chat_id, label, active, status, files, questions, host, pending, updated_at}:
    /// `label` is the newest non-empty chat label of its canvases, else the title of its newest file; `active` is true while one
    /// of its canvases shows a live status, one of its comments is claimed, or one of its files changed in the last 120 seconds;
    /// `status` is the newest live status text, or ""; `files` holds its 8 most recently changed files as {id, title,
    /// first_canvas}; `questions` its questions waiting for a person, oldest first, as {id, text, canvas_id, artboard_id}; `host` the
    /// Claude app session id recorded for the chat, or ""; `pending`
    /// its first 20 comments still waiting for it (open or claimed), oldest first, as {id, text, canvas_id, artboard_id, state}.
    /// Agents with questions come first, then those with pending comments, then active ones, then the most recently changed; at most 30 are returned.
    pub fn agents(&self) -> Result<Value> {
        let t = now();
        let mut out: Vec<Map<String, Value>> = Vec::new();
        for f in self.list_files("", false)?.as_array().cloned().unwrap_or_default() {
            let chat = f["chat_id"].as_str().unwrap_or("").to_string();
            if chat.is_empty() { continue; }
            let i = match out.iter().position(|a| a["chat_id"] == chat.as_str()) {
                Some(i) => i,
                None => {
                    let live = self.all("SELECT v.status_text FROM canvases v JOIN files f ON f.id=v.file_id WHERE f.chat_id=? AND v.status_until > ? \
                                         ORDER BY v.status_until DESC LIMIT 1", params![chat, t])?;
                    let claimed = self.all("SELECT COUNT(*) n FROM comments c JOIN canvases v ON v.id=c.canvas_id JOIN files f ON f.id=v.file_id                                          WHERE f.chat_id=? AND c.state='claimed'", params![chat])?[0]["n"].as_i64().unwrap_or(0);
                    let questions: Vec<Value> = self.all("SELECT c.id, c.text, c.canvas_id, c.artboard_id FROM comments c JOIN canvases v ON v.id=c.canvas_id \
                                         JOIN files f ON f.id=v.file_id WHERE f.chat_id=? AND f.deleted_at IS NULL AND v.deleted_at IS NULL AND c.parent_id IS NULL AND c.state='asking' ORDER BY c.created_at", params![chat])?
                        .into_iter().map(Value::Object).collect();
                    let pending: Vec<Value> = self.all("SELECT c.id, c.text, c.canvas_id, c.artboard_id, c.state FROM comments c JOIN canvases v ON v.id=c.canvas_id                                          JOIN files f ON f.id=v.file_id WHERE f.chat_id=? AND f.deleted_at IS NULL AND v.deleted_at IS NULL AND c.parent_id IS NULL AND c.state IN ('open','claimed') ORDER BY c.created_at LIMIT 20", params![chat])?
                        .into_iter().map(Value::Object).collect();
                    let updated = f["updated_at"].as_f64().unwrap_or(0.0);
                    let status = live.first().map(|r| s(r, "status_text")).unwrap_or_default();
                    let mut a = Map::new();
                    a.insert("chat_id".into(), json!(chat));
                    a.insert("label".into(), json!(""));
                    a.insert("active".into(), json!(!live.is_empty() || claimed > 0 || t - updated < 120.0));
                    a.insert("status".into(), json!(status));
                    a.insert("files".into(), json!([]));
                    a.insert("questions".into(), Value::Array(questions));
                    a.insert("pending".into(), Value::Array(pending));
                    a.insert("updated_at".into(), json!(updated));
                    let host = self.all("SELECT v FROM meta WHERE k=?", params![format!("host:{chat}")])?.first().map(|r| s(r, "v")).unwrap_or_default();
                    a.insert("host".into(), json!(host));
                    out.push(a);
                    out.len() - 1
                }
            };
            let a = &mut out[i];
            let label = f["chat_label"].as_str().unwrap_or("").trim().to_string();
            if a["label"] == "" && !label.is_empty() { a.insert("label".into(), json!(label)); }
            if let Some(list) = a.get_mut("files").and_then(Value::as_array_mut) {
                if list.len() < 8 { list.push(json!({"id": f["id"], "title": f["title"], "first_canvas": f["first_canvas"]})); }
            }
        }
        for a in &mut out {
            if a["label"] == "" { let title = a["files"][0]["title"].clone(); a.insert("label".into(), title); }
        }
        let key = |a: &Map<String, Value>| (a["questions"].as_array().map_or(0, |q| q.len()) == 0, a["pending"].as_array().map_or(0, |q| q.len()) == 0, !a["active"].as_bool().unwrap_or(false));
        out.sort_by(|a, b| key(a).cmp(&key(b)).then(b["updated_at"].as_f64().unwrap_or(0.0).partial_cmp(&a["updated_at"].as_f64().unwrap_or(0.0)).unwrap_or(std::cmp::Ordering::Equal)));
        out.truncate(30);
        Ok(Value::Array(out.into_iter().map(Value::Object).collect()))
    }

    /// Return the file `file_id` as {id, title, chat_id, canvases}, each canvas outside the trash as {id, title, chat_label, flow,
    /// open, working, live, review, asking, answered} in the order of `ordered`: `open` counts the comments waiting for the agent, `working`
    /// those the agent holds now or marked doing, `live` those among them with a sign of the agent in the last `claim_ttl()` seconds (see `sign_at` in `get_canvas`), `review` those ready for the person to review, `asking` the agent's
    /// questions waiting for the person and `answered` the comments closed as answered the person has not reopened; fail with
    /// `NotFound` for an unknown file.
    pub fn get_file(&self, file_id: &str) -> Result<Value> {
        self.expire_claims()?;
        let mut f = self.one("SELECT id, title, chat_id FROM files WHERE id=?", params![file_id], file_id)?;
        let mut rows = self.all(&format!("SELECT v.id, v.title, v.chat_label, v.flow_dir IS NOT NULL flow, \
                             (SELECT COUNT(*) FROM comments c WHERE c.canvas_id=v.id AND c.parent_id IS NULL AND c.state='open') open, \
                             (SELECT COUNT(*) FROM comments c WHERE c.canvas_id=v.id AND c.parent_id IS NULL AND c.state IN ('claimed','doing')) working, \
                             (SELECT COUNT(*) FROM comments c WHERE {HELD}) live, \
                             (SELECT COUNT(*) FROM comments c WHERE c.canvas_id=v.id AND c.parent_id IS NULL AND c.state='review') review, \
                             (SELECT COUNT(*) FROM comments c WHERE c.canvas_id=v.id AND c.parent_id IS NULL AND c.state='asking') asking, \
                             (SELECT COUNT(*) FROM comments c WHERE c.canvas_id=v.id AND c.parent_id IS NULL AND c.state='answered') answered \
                             FROM canvases v WHERE v.file_id=?1 AND v.deleted_at IS NULL"), params![file_id, now() - claim_ttl()])?;
        let order = self.ordered(file_id)?;
        rows.sort_by_key(|r| order.iter().position(|id| *id == s(r, "id")).unwrap_or(usize::MAX));
        let canvases: Vec<Value> = rows.into_iter().map(|mut r| { let b = r["flow"].as_i64() == Some(1); r.insert("flow".into(), json!(b)); Value::Object(r) }).collect();
        f.insert("canvases".into(), Value::Array(canvases));
        Ok(Value::Object(f))
    }

    /// Return the canvases outside the trash, those of a file in it left out, oldest first, as {id, file_id, title, chat_label, status: {text}, live, comments, artboards,
    /// checks}: `live` is whether the agent works on one of its comments (as in `get_file`), `comments` the ones that ask the person or
    /// wait for their review, each {id, artboard_id, number, state, text, created_at, replies: [{id, author, text, created_at}]},
    /// `checks` the ones that failed (see `checks`) and `artboards` the {id, label} of a canvas with such comments, with the `state` and
    /// `rev` of `get_canvas` too when a check failed. Only a canvas with a failed check is read whole; no page of the others is.
    /// The title of a flow comes from its flow.json when that is read here, which is for a canvas with such comments or a failed check, and else
    /// is the one last stored. A canvas deleted meanwhile is left out.
    pub fn waiting(&self) -> Result<Value> {
        self.expire_claims()?;
        let rows = self.all(&format!("WITH bad AS (SELECT substr(k, instr(k, ':')+1) art FROM meta WHERE (k>='verify:' AND k<'verify;' OR k>='check:' AND k<'check;') \
                             AND CASE WHEN json_valid(v) THEN json_extract(v, '$.ok')=0 END) \
                             SELECT v.id, v.file_id, v.title, v.chat_label, CASE WHEN v.status_until>?1 THEN v.status_text ELSE '' END status, \
                             EXISTS (SELECT 1 FROM comments c WHERE {HELD}) live, \
                             EXISTS (SELECT 1 FROM comments c WHERE c.canvas_id=v.id AND c.parent_id IS NULL AND c.state IN ('asking','review')) asks, \
                             v.id IN (SELECT CASE WHEN instr(art, '/') THEN substr(art, 1, instr(art, '/')-1) ELSE (SELECT canvas_id FROM artboards WHERE id=art) END FROM bad) failed \
                             FROM canvases v JOIN files f ON f.id=v.file_id WHERE v.deleted_at IS NULL AND f.deleted_at IS NULL ORDER BY v.created_at"), params![now(), now() - claim_ttl()])?;
        rows.into_iter().map(|r| {
            let id = s(&r, "id");
            let mut out = json!({"id": id, "file_id": r["file_id"], "title": r["title"], "chat_label": r["chat_label"], "status": {"text": s(&r, "status")}, "live": r["live"] == 1,
                                 "comments": [], "artboards": [], "checks": {}});
            if r["asks"] == 1 {
                let flow = self.flow_data(&id).unwrap_or(None);
                if let Some(title) = flow.as_ref().and_then(|(_, data)| data["title"].as_str()).filter(|t| !t.is_empty()) { out["title"] = json!(title); }
                out["artboards"] = self.boards(&id, &flow)?.into_iter().map(|(a, label)| json!({"id": a, "label": if flow.is_some() && label.is_empty() { &a } else { &label }})).collect();
                out["comments"] = self.all("SELECT id, artboard_id, number, state, text, created_at FROM comments WHERE canvas_id=? AND parent_id IS NULL AND state IN ('asking','review') ORDER BY id", params![id])?
                    .into_iter().map(|mut c| {
                        let replies = self.all("SELECT id, author, text, created_at FROM comments WHERE parent_id=? ORDER BY id", params![c["id"].as_i64()])?;
                        c.insert("replies".into(), list(replies));
                        Ok(Value::Object(c))
                    }).collect::<Result<Vec<_>>>()?.into();
            }
            if r["failed"] == 1 {
                let full = match self.get_canvas(&id) { Err(Error::NotFound(_)) => return Ok(None), full => full? };
                out["title"] = full["title"].clone();
                out["artboards"] = full["artboards"].as_array().into_iter().flatten().map(|a| json!({"id": a["id"], "label": a["label"], "state": a["state"], "rev": a["rev"]})).collect();
                out["checks"] = full["checks"].as_object().into_iter().flatten().filter(|(_, c)| c["ok"] == false).map(|(k, c)| (k.clone(), c.clone())).collect::<Map<_, _>>().into();
            }
            Ok(Some(out))
        }).filter_map(Result::transpose).collect::<Result<Vec<_>>>().map(Value::Array)
    }

    /// Return the ids of the canvases of file `file_id` outside the trash, in the order the file shows them: by the position set
    /// with `move_canvas` once any canvas of the file has one (canvases without one after, oldest first), else by title in natural
    /// order, case ignored, with runs of digits compared as numbers ("2 · Plans" before "10 · Billing"), then oldest first.
    pub fn ordered(&self, file_id: &str) -> Result<Vec<String>> {
        let rows = self.all("SELECT id, title, pos, created_at FROM canvases WHERE file_id=? AND deleted_at IS NULL", params![file_id])?;
        let at = |r: &Map<String, Value>| r["created_at"].as_f64().unwrap_or(0.0);
        let mut rows = rows;
        if rows.iter().any(|r| !r["pos"].is_null()) {
            rows.sort_by(|a, b| (a["pos"].is_null(), a["pos"].as_f64().unwrap_or(0.0), at(a)).partial_cmp(&(b["pos"].is_null(), b["pos"].as_f64().unwrap_or(0.0), at(b)))
                .unwrap_or(std::cmp::Ordering::Equal));
        } else {
            let key = |r: &Map<String, Value>| -> Vec<(u8, u128, String)> {
                let t = s(r, "title").to_lowercase();
                let mut out = Vec::new();
                let mut run = String::new();
                let mut digits = false;
                for ch in t.chars() {
                    if !run.is_empty() && ch.is_ascii_digit() != digits {
                        out.push(if digits { (0, run.parse().unwrap_or(u128::MAX), String::new()) } else { (1, 0, std::mem::take(&mut run)) });
                        run.clear();
                    }
                    digits = ch.is_ascii_digit();
                    run.push(ch);
                }
                if !run.is_empty() { out.push(if digits { (0, run.parse().unwrap_or(u128::MAX), String::new()) } else { (1, 0, run) }); }
                out
            };
            rows.sort_by(|a, b| key(a).cmp(&key(b)).then(at(a).partial_cmp(&at(b)).unwrap_or(std::cmp::Ordering::Equal)));
        }
        Ok(rows.iter().map(|r| s(r, "id")).collect())
    }

    /// Set the title of canvas `canvas_id` to `title` (trimmed, at most 200 characters), written as the `title` of flow.json for a
    /// flow canvas, and return {id, title}; fail with `Bad` for an empty title and `NotFound` for an unknown canvas.
    pub fn rename_canvas(&self, canvas_id: &str, title: &str) -> Result<Value> {
        let title: String = title.trim().chars().take(200).collect();
        if title.is_empty() { return Err(Error::Bad("title is empty".into())); }
        if let Some(dir) = self.flow_dir(canvas_id)? { flow::retitle(Path::new(&dir), &title)?; }
        self.write("UPDATE canvases SET title=? WHERE id=?", params![title, canvas_id])?;
        Ok(json!({"id": canvas_id, "title": title}))
    }

    /// Move canvas `canvas_id` into the file whose id is `file` (when not empty) and to place `position` (1 for the first, past the
    /// end for the last; when given) among the canvases of its file, which then keep the order of `ordered` from there on; a
    /// canvas moved to another file without a position goes last. Return {id, file_id, position}; fail with `NotFound` for an
    /// unknown canvas or file and `Bad` for a file in the trash.
    pub fn move_canvas(&self, canvas_id: &str, file: &str, position: Option<i64>) -> Result<Value> {
        let c = self.one("SELECT file_id FROM canvases WHERE id=?", params![canvas_id], canvas_id)?;
        let mut fid = s(&c, "file_id");
        let mut position = position;
        if !file.is_empty() && file != fid {
            let f = self.one("SELECT deleted_at FROM files WHERE id=?", params![file], file)?;
            if !f["deleted_at"].is_null() { return Err(Error::Bad(format!("file {file} is in the trash"))); }
            fid = file.to_string();
            self.write("UPDATE canvases SET file_id=?, pos=NULL WHERE id=?", params![fid, canvas_id])?;
            if position.is_none() { position = Some(self.ordered(&fid)?.len() as i64); }
        }
        if let Some(p) = position {
            let mut ids: Vec<String> = self.ordered(&fid)?.into_iter().filter(|i| i != canvas_id).collect();
            let at = (p - 1).clamp(0, ids.len() as i64) as usize;
            ids.insert(at, canvas_id.to_string());
            let mut db = self.db()?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            for (i, id) in ids.iter().enumerate() { tx.execute("UPDATE canvases SET pos=?1 WHERE id=?2", params![i as f64, id])?; }
            tx.commit()?;
        }
        let pos = self.ordered(&fid)?.iter().position(|i| i == canvas_id).map_or(0, |i| i + 1);
        Ok(json!({"id": canvas_id, "file_id": fid, "position": pos}))
    }

    /// Move canvas `canvas_id` to the trash: it leaves its file's list and the agent list, stays reachable by address, and is
    /// deleted for good by `purge_expired` 14 days later. Return {id, deleted_at}; fail with `NotFound` for an unknown canvas. A
    /// canvas already in the trash keeps its first `deleted_at`.
    pub fn trash_canvas(&self, canvas_id: &str) -> Result<Value> {
        self.write("UPDATE canvases SET deleted_at=COALESCE(deleted_at, ?) WHERE id=?", params![now(), canvas_id])?;
        Ok(Value::Object(self.one("SELECT id, deleted_at FROM canvases WHERE id=?", params![canvas_id], canvas_id)?))
    }

    /// Take canvas `canvas_id` out of the trash and return {id}; fail with `NotFound` for an unknown canvas.
    pub fn restore_canvas(&self, canvas_id: &str) -> Result<Value> {
        if self.write("UPDATE canvases SET deleted_at=NULL WHERE id=?", params![canvas_id])?.0 != 1 {
            return Err(Error::NotFound(canvas_id.into()));
        }
        self.resend("id", canvas_id)?;
        Ok(json!({"id": canvas_id}))
    }

    /// Delete canvas `canvas_id` for good, with its screens, links, comments, their images and its pictures that nobody else uses (see `tidy`), and return {id}; fail with `NotFound` for an
    /// unknown canvas and `Bad` for a canvas that is not in the trash.
    pub fn purge_canvas(&self, canvas_id: &str) -> Result<Value> {
        let c = self.one("SELECT id, deleted_at FROM canvases WHERE id=?", params![canvas_id], canvas_id)?;
        if c["deleted_at"].is_null() { return Err(Error::Bad(format!("canvas {canvas_id} is not in the trash"))); }
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let gone = erase(&tx, canvas_id)?;
        tx.execute("DELETE FROM blobs WHERE sha NOT IN (SELECT sha FROM refs)", [])?;
        tx.commit()?;
        self.tidy(&gone)?;
        Ok(json!({"id": canvas_id}))
    }

    /// Remove the files beside the database that nobody uses once the canvases and artboards `gone` were deleted: their pictures in `shots/` (see `crate::shot::forget`) and every
    /// image in `attachments/` that no comment or artboard has any more. No image is attached meanwhile, so one attached again is never taken away.
    fn tidy(&self, gone: &[String]) -> Result<()> {
        let Some(home) = self.path.parent() else { return Ok(()) };
        crate::shot::forget(home, gone);
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for f in std::fs::read_dir(home.join("attachments")).into_iter().flatten().flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            let sha = name.split('.').next().unwrap_or("");
            if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) { continue; }
            if tx.query_row("SELECT 1 FROM blobs WHERE sha=?", params![sha], |_| Ok(())).optional()?.is_none() { let _ = std::fs::remove_file(f.path()); }
        }
        tx.commit()?;
        Ok(())
    }

    /// Return the canvases in the trash whose file is not, most recently trashed first, as {id, title, file_id, file_title,
    /// deleted_at}.
    pub fn trashed_canvases(&self) -> Result<Value> {
        Ok(Value::Array(self.all("SELECT v.id, v.title, v.file_id, f.title file_title, v.deleted_at FROM canvases v JOIN files f ON f.id=v.file_id \
                                  WHERE v.deleted_at IS NOT NULL AND f.deleted_at IS NULL ORDER BY v.deleted_at DESC", [])?
            .into_iter().map(Value::Object).collect()))
    }

    /// Move file `file_id` to the trash: it leaves the file list, the agent list and the choice of `file_for`, keeps its canvases
    /// reachable by address, and is deleted for good by `purge_expired` 14 days later. Return {id, deleted_at}; fail with
    /// `NotFound` for an unknown file. A file already in the trash keeps its first `deleted_at`.
    pub fn trash_file(&self, file_id: &str) -> Result<Value> {
        self.write("UPDATE files SET deleted_at=COALESCE(deleted_at, ?) WHERE id=?", params![now(), file_id])?;
        Ok(Value::Object(self.one("SELECT id, deleted_at FROM files WHERE id=?", params![file_id], file_id)?))
    }

    /// Archive file `file_id` when `on` (it keeps its first `archived_at`), or take it out of the archive otherwise; an archived
    /// file keeps working for agents and people and is only listed apart. Return {id, archived_at}; fail with `NotFound` for
    /// an unknown file.
    pub fn archive_file(&self, file_id: &str, on: bool) -> Result<Value> {
        let at = if on { Sql::Real(now()) } else { Sql::Null };
        self.write("UPDATE files SET archived_at=CASE WHEN ?1 IS NULL THEN NULL ELSE COALESCE(archived_at, ?1) END WHERE id=?2", params![at, file_id])?;
        Ok(Value::Object(self.one("SELECT id, archived_at FROM files WHERE id=?", params![file_id], file_id)?))
    }

    /// Fail with `Bad`, saying how to bring it back, when canvas `canvas_id` or its file is in the trash; an unknown canvas passes.
    pub fn not_in_trash(&self, canvas_id: &str) -> Result<()> {
        let r = self.all(&format!("SELECT v.deleted_at FROM canvases v WHERE v.id=? AND NOT ({LIVE})"), params![canvas_id])?;
        match r.first() {
            None => Ok(()),
            Some(r) if r["deleted_at"].is_null() => Err(Error::Bad(format!("the file of canvas {canvas_id} is in the trash: restore it on the home page first"))),
            Some(_) => Err(Error::Bad(format!("canvas {canvas_id} is in the trash: run `anyfeedback restore-canvas --canvas {canvas_id}` or restore it on the home page first"))),
        }
    }

    /// Put the open comments that reached no agent yet, of the canvases whose `column` is `id`, last in the inbox sequence, so a chat that was already
    /// watching while they were in the trash receives them.
    fn resend(&self, column: &str, id: &str) -> Result<()> {
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ids: Vec<i64> = tx.prepare(&format!("SELECT c.id FROM comments c JOIN canvases v ON v.id=c.canvas_id WHERE v.{column}=? AND c.parent_id IS NULL AND c.state='open' AND c.delivered_at IS NULL ORDER BY c.seq"))?
            .query_map(params![id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        for c in ids { let seq = next_seq(&tx)?; tx.execute("UPDATE comments SET seq=? WHERE id=?", params![seq, c])?; }
        tx.commit()?;
        Ok(())
    }

    /// Take file `file_id` out of the trash and return {id}; fail with `NotFound` for an unknown file.
    pub fn restore_file(&self, file_id: &str) -> Result<Value> {
        if self.write("UPDATE files SET deleted_at=NULL WHERE id=?", params![file_id])?.0 != 1 {
            return Err(Error::NotFound(file_id.into()));
        }
        self.resend("file_id", file_id)?;
        Ok(json!({"id": file_id}))
    }

    /// Delete file `file_id` for good, with its canvases, screens, links and comments, and return {id}; fail with `NotFound` for
    /// an unknown file and `Bad` for a file that is not in the trash.
    pub fn purge_file(&self, file_id: &str) -> Result<Value> {
        let f = self.one("SELECT id, deleted_at FROM files WHERE id=?", params![file_id], file_id)?;
        if f["deleted_at"].is_null() { return Err(Error::Bad(format!("file {file_id} is not in the trash"))); }
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let canvases: Vec<String> = tx.prepare("SELECT id FROM canvases WHERE file_id=?")?.query_map(params![file_id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        let mut gone = Vec::new();
        for c in &canvases { gone.extend(erase(&tx, c)?); }
        tx.execute("DELETE FROM blobs WHERE sha NOT IN (SELECT sha FROM refs)", [])?;
        tx.execute("DELETE FROM files WHERE id=?1", params![file_id])?;
        tx.commit()?;
        self.tidy(&gone)?;
        Ok(json!({"id": file_id}))
    }

    /// Delete for good, through `purge_file` and `purge_canvas`, every file and canvas in the trash for more than `TRASH_TTL`
    /// seconds (14 days).
    pub fn purge_expired(&self) -> Result<()> {
        for r in self.all("SELECT id FROM files WHERE deleted_at < ?", params![now() - TRASH_TTL])? { self.purge_file(&s(&r, "id"))?; }
        for r in self.all("SELECT id FROM canvases WHERE deleted_at < ?", params![now() - TRASH_TTL])? { self.purge_canvas(&s(&r, "id"))?; }
        Ok(())
    }

    /// Return the folders as {id, name}, by name (case ignored).
    pub fn list_folders(&self) -> Result<Value> {
        Ok(Value::Array(self.all("SELECT id, name FROM folders ORDER BY lower(name), created_at", [])?.into_iter().map(Value::Object).collect()))
    }

    /// Create a folder named `name` (trimmed, at most 120 characters) and return {id, name}; fail with `Bad` for an empty name.
    pub fn create_folder(&self, name: &str) -> Result<Value> {
        let name: String = name.trim().chars().take(120).collect();
        if name.is_empty() { return Err(Error::Bad("name is empty".into())); }
        let id = new_id();
        self.write("INSERT INTO folders (id, name, created_at) VALUES (?,?,?)", params![id, name, now()])?;
        Ok(json!({"id": id, "name": name}))
    }

    /// Name folder `folder_id` `name` (trimmed, at most 120 characters) and return {id, name}; fail with `Bad` for an empty name
    /// and `NotFound` for an unknown folder.
    pub fn rename_folder(&self, folder_id: &str, name: &str) -> Result<Value> {
        let name: String = name.trim().chars().take(120).collect();
        if name.is_empty() { return Err(Error::Bad("name is empty".into())); }
        if self.write("UPDATE folders SET name=? WHERE id=?", params![name, folder_id])?.0 != 1 {
            return Err(Error::NotFound(folder_id.into()));
        }
        Ok(json!({"id": folder_id, "name": name}))
    }

    /// Delete folder `folder_id`, sending its files back to Drafts, and return {id}; fail with `NotFound` for an unknown folder.
    pub fn delete_folder(&self, folder_id: &str) -> Result<Value> {
        if self.write("DELETE FROM folders WHERE id=?", params![folder_id])?.0 != 1 {
            return Err(Error::NotFound(folder_id.into()));
        }
        self.write("UPDATE files SET folder_id=NULL WHERE folder_id=?", params![folder_id])?;
        Ok(json!({"id": folder_id}))
    }

    /// Put file `file_id`, when it is in Drafts and `name` is not empty, in the folder named `name` (case ignored), created when
    /// missing, so an agent can file what it creates; return the folder id the file is in afterwards (null for Drafts). A file
    /// already in a folder stays there. Fail with `NotFound` for an unknown file.
    pub fn file_to_folder(&self, file_id: &str, name: &str) -> Result<Value> {
        let cur = self.one("SELECT folder_id FROM files WHERE id=?", params![file_id], file_id)?.remove("folder_id").unwrap_or(Value::Null);
        let name: String = name.trim().chars().take(120).collect();
        if !cur.is_null() || name.is_empty() { return Ok(cur); }
        let rows = self.all("SELECT id FROM folders WHERE lower(name)=lower(?) ORDER BY created_at LIMIT 1", params![name])?;
        let folder = match rows.first() { Some(r) => s(r, "id"), None => s(self.create_folder(&name)?.as_object().unwrap_or(&Map::new()), "id") };
        self.write("UPDATE files SET folder_id=? WHERE id=?", params![folder, file_id])?;
        Ok(json!(folder))
    }

    /// Put file `file_id` in folder `folder_id`, or in Drafts when it is empty, and return {id, folder_id}; fail with `NotFound`
    /// for an unknown file or folder.
    pub fn move_file(&self, file_id: &str, folder_id: &str) -> Result<Value> {
        let folder = (!folder_id.is_empty()).then_some(folder_id);
        if let Some(f) = folder { self.one("SELECT id FROM folders WHERE id=?", params![f], f)?; }
        if self.write("UPDATE files SET folder_id=? WHERE id=?", params![folder, file_id])?.0 != 1 {
            return Err(Error::NotFound(file_id.into()));
        }
        Ok(json!({"id": file_id, "folder_id": folder}))
    }

    /// Return the briefs of the `kind` item `item_id` and of the items that hold it: {artboard, page, file} for an artboard,
    /// {page, file} for a page (canvas), {file} for a file; a missing brief is "". Fails with `Bad` for another kind and
    /// `NotFound` for an unknown item.
    pub fn briefs(&self, kind: &str, item_id: &str) -> Result<Value> {
        let r = self.one(&chain_sql(kind, "brief")?, params![item_id], item_id)?;
        Ok(Value::Object(r.into_iter().map(|(k, v)| (k, if v.is_null() { json!("") } else { v })).collect()))
    }

    /// Return the ids of the canvases that show the brief of the `kind` item `item_id`: every canvas of a file, the page itself,
    /// or the canvas of a stored artboard; none for an unknown item or kind.
    pub fn brief_canvases(&self, kind: &str, item_id: &str) -> Result<Vec<String>> {
        let sql = match kind {
            "file" => "SELECT id FROM canvases WHERE file_id=?",
            "page" => "SELECT id FROM canvases WHERE id=?",
            "artboard" => "SELECT canvas_id id FROM artboards WHERE id=?",
            _ => return Ok(Vec::new()),
        };
        Ok(self.all(sql, params![item_id])?.iter().map(|r| s(r, "id")).collect())
    }

    /// Return the briefs of the `kind` item `item_id` as `briefs` does, with `links`: the link list ({url, label}) of the item
    /// and of each item that holds it, under the same keys ({artboard, page, file} for an artboard); a missing list is [], and
    /// `links` is left out when every list is empty. Fails as `briefs` does.
    pub fn brief_of(&self, kind: &str, item_id: &str) -> Result<Value> {
        let mut out = self.briefs(kind, item_id)?;
        let r = self.one(&chain_sql(kind, "links")?, params![item_id], item_id)?;
        out["links"] = Value::Object(r.iter().map(|(k, _)| (k.clone(), decoded(&r, k, json!([])))).map(|(k, v)| (k, if v.is_array() { v } else { json!([]) })).collect());
        Ok(lean(out))
    }

    /// Change the brief of the `kind` item `item_id` (file, page or artboard) as the request body `b` asks: `brief` (text)
    /// replaces its text when present, and its links change as `edit_links` describes; return it as `brief_of` does, with
    /// `warning` when its text is longer than 800 characters (it is kept all the same). Fails with `Bad` for another kind or a
    /// refused link, writing nothing then, and `NotFound` for an unknown item.
    pub fn annotate(&self, kind: &str, item_id: &str, b: &Value) -> Result<Value> {
        let table = match kind { "file" => "files", "page" => "canvases", "artboard" => "artboards", _ => return Err(Error::Bad("kind must be file, page or artboard".into())) };
        let text = brief_text(b)?;
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let kept: Option<String> = tx.query_row(&format!("SELECT links FROM {table} WHERE id=?"), params![item_id], |r| r.get(0)).optional()?
            .ok_or_else(|| Error::NotFound(item_id.into()))?;
        let links = edit_links(&kept.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null), b)?;
        tx.execute(&format!("UPDATE {table} SET brief=COALESCE(?, brief), links=? WHERE id=?"), params![text, links.to_string(), item_id])?;
        tx.commit()?;
        let mut out = self.brief_of(kind, item_id)?;
        if out[kind].as_str().unwrap_or("").chars().count() > 800 { out["warning"] = json!("brief is over 800 characters; keep it about 800"); }
        Ok(out)
    }

    /// Return the brief of artboard `artboard_id` of canvas `canvas_id` as `brief_of` returns an artboard's: for a flow canvas the
    /// screen or variant's own brief and links come from flow.json (see `flow::annotation`), otherwise from the stored artboard.
    /// Fails with `NotFound` for an unknown canvas or when the canvas has no such artboard.
    pub fn screen_brief(&self, canvas_id: &str, artboard_id: &str) -> Result<Value> {
        let Some(d) = self.flow_dir(canvas_id)? else {
            self.one("SELECT id FROM artboards WHERE id=? AND canvas_id=?", params![artboard_id, canvas_id], artboard_id)?;
            return self.brief_of("artboard", artboard_id);
        };
        let own = flow::annotation(Path::new(&d), artboard_id)?;
        let page = self.brief_of("page", canvas_id)?;
        let none = json!([]);
        let up = |k: &str| page.get("links").and_then(|l| l.get(k)).cloned().unwrap_or_else(|| none.clone());
        Ok(lean(json!({"artboard": own["brief"], "page": page["page"], "file": page["file"],
                       "links": {"artboard": own["links"], "page": up("page"), "file": up("file")}})))
    }

    /// Change the brief of artboard `artboard_id` of canvas `canvas_id` as `annotate` does, written into flow.json for a flow
    /// canvas (see `flow::annotate`) and kept in the database otherwise, and return it as `screen_brief` does, with `warning`
    /// when its text is longer than 800 characters. Fails with `Bad` for a refused link, writing nothing then, and `NotFound` for
    /// an unknown canvas or when the canvas has no such artboard.
    pub fn annotate_screen(&self, canvas_id: &str, artboard_id: &str, b: &Value) -> Result<Value> {
        let Some(d) = self.flow_dir(canvas_id)? else {
            self.one("SELECT id FROM artboards WHERE id=? AND canvas_id=?", params![artboard_id, canvas_id], artboard_id)?;
            return self.annotate("artboard", artboard_id, b);
        };
        let text = brief_text(b)?;
        flow::annotate(Path::new(&d), artboard_id, |a| {
            a["links"] = edit_links(&a["links"], b)?;
            if let Some(t) = text { a["brief"] = json!(t); }
            Ok(())
        })?;
        let mut out = self.screen_brief(canvas_id, artboard_id)?;
        if out["artboard"].as_str().unwrap_or("").chars().count() > 800 { out["warning"] = json!("brief is over 800 characters; keep it about 800"); }
        Ok(out)
    }

    /// Replace the brief of the `kind` item `item_id` (file, page or artboard) with `text`, the goal, the person's tastes and
    /// what matters in about 800 characters or fewer, and return its briefs as `briefs` does, with `warning` when `text` is
    /// longer than 800 characters (it is kept all the same). Fails with `Bad` for another kind
    /// and `NotFound` for an unknown item.
    pub fn set_brief(&self, kind: &str, item_id: &str, text: &str) -> Result<Value> {
        let table = match kind {
            "file" => "files",
            "page" => "canvases",
            "artboard" => "artboards",
            _ => return Err(Error::Bad("kind must be file, page or artboard".into())),
        };
        if self.write(&format!("UPDATE {table} SET brief=? WHERE id=?"), params![text, item_id])?.0 != 1 {
            return Err(Error::NotFound(item_id.into()));
        }
        let mut out = self.briefs(kind, item_id)?;
        if text.chars().count() > 800 { out["warning"] = json!("brief is over 800 characters; keep it about 800"); }
        Ok(out)
    }

    /// Set the situation of file `file_id` to `status`, one of doing, abandoned, rejected, approved and delivered, or "" to clear
    /// it, and return {id, status}; fail with `Bad` for any other value and `NotFound` for an unknown file.
    pub fn set_file_status(&self, file_id: &str, status: &str) -> Result<Value> {
        if !["", "doing", "abandoned", "rejected", "approved", "delivered"].contains(&status) {
            return Err(Error::Bad("status must be doing, abandoned, rejected, approved, delivered or empty".into()));
        }
        if self.write("UPDATE files SET status=? WHERE id=?", params![status, file_id])?.0 != 1 {
            return Err(Error::NotFound(file_id.into()));
        }
        Ok(json!({"id": file_id, "status": status}))
    }

    /// Set the title of file `file_id` to `title` (trimmed, at most 200 characters) and return {id, title}; fail with `Bad` for an
    /// empty title and `NotFound` for an unknown file.
    pub fn rename_file(&self, file_id: &str, title: &str) -> Result<Value> {
        let title: String = title.trim().chars().take(200).collect();
        if title.is_empty() { return Err(Error::Bad("title is empty".into())); }
        if self.write("UPDATE files SET title=? WHERE id=?", params![title, file_id])?.0 != 1 {
            return Err(Error::NotFound(file_id.into()));
        }
        Ok(json!({"id": file_id, "title": title}))
    }

    /// Return (title, bytes) of file `file_id` packed as .anyc: its canvases outside the trash, their artboards with HTML and the blobs it names,
    /// links and comments with replies and the images attached to them. A flow canvas carries every file of its flow, in the app
    /// or in its folder (see [`flow::files`]), as `flow_files` rows sorted by path, each file's bytes stored once per sha among the
    /// assets, a JSON file without the text typed by its fill steps (see [`flow::clean`]), and only the folder's name ("flow" for one in the app) as its `flow_dir`. Fail with `NotFound` for an unknown file, with `Bad` when the file is in the trash or a flow folder
    /// is missing, is a symlink rather than a real folder, cannot be resolved or read, or the file's flow folders hold more than [`MAX_FLOW_FILES`] files, and with a `Limit` of kind
    /// "file_bytes" when the flow files, each counted as at least [`MIN_FLOW_FILE_BYTES`], add up to more than
    /// [`crate::MAX_FILE_BYTES`].
    pub fn export_file(&self, file_id: &str) -> Result<(String, Vec<u8>)> {
        let f = self.one("SELECT id, title, deleted_at FROM files WHERE id=?", params![file_id], file_id)?;
        if !f["deleted_at"].is_null() { return Err(Error::Bad(format!("file {file_id} is in the trash: restore it on the home page first"))); }
        let mut canvases = self.all(&format!("SELECT v.id, v.title, v.chat_label, v.created_at, v.flow_dir, v.next_number FROM canvases v WHERE v.file_id=? AND {LIVE} ORDER BY v.created_at"), params![file_id])?;
        let ids: Vec<Sql> = canvases.iter().map(|c| Sql::Text(s(c, "id"))).collect();
        let q = if ids.is_empty() { "''".to_string() } else { vec!["?"; ids.len()].join(",") };
        let artboards = self.all(&format!("SELECT id, canvas_id, label, state, rev, width, height, pos, x, y, updated_at, view_h, unz(html) AS html FROM artboards WHERE canvas_id IN ({q})"), params_from_iter(ids.clone()))?;
        let links = self.all(&format!("SELECT canvas_id, key, artboard_id, selector FROM links WHERE canvas_id IN ({q}) ORDER BY rowid"), params_from_iter(ids.clone()))?;
        let comments = self.all(&format!("SELECT id, canvas_id, artboard_id, parent_id, number, anchor, text, author, files, state, reason, created_at, meta \
                                          FROM comments WHERE canvas_id IN ({q}) ORDER BY id"), params_from_iter(ids.clone()))?;
        let pics = self.all(&format!("SELECT substr(r.artboard_id, 3) id, r.sha FROM refs r JOIN comments c ON 'c:'||c.id=r.artboard_id \
                                      WHERE c.canvas_id IN ({q}) ORDER BY r.rowid"), params_from_iter(ids.clone()))?;
        let mut images = Map::new();
        for p in &pics {
            if let Some(list) = images.entry(s(p, "id")).or_insert_with(|| json!([])).as_array_mut() { list.push(json!(s(p, "sha"))); }
        }
        let assets = {
            let db = self.db()?;
            let mut st = db.prepare(&format!("SELECT sha, mime, data FROM blobs WHERE sha IN (SELECT r.sha FROM refs r JOIN artboards a ON a.id=r.artboard_id \
                                              WHERE a.canvas_id IN ({q}) UNION SELECT r.sha FROM refs r JOIN comments c ON 'c:'||c.id=r.artboard_id \
                                              WHERE c.canvas_id IN ({q}))"))?;
            let rows = st.query_map(params_from_iter(ids.iter().chain(ids.iter())),|r| Ok(Blob { sha: r.get(0)?, mime: r.get(1)?, data: r.get(2)? }))?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        let mut assets = assets;
        let mut packed: std::collections::HashSet<String> = assets.iter().map(|b| b.sha.clone()).collect();
        let (mut flow_files, mut total) = (Rows::new(), 0u64);
        for c in canvases.iter_mut() {
            let Some(dir) = c.get("flow_dir").and_then(Value::as_str).map(|d| PathBuf::from(self.at(&s(c, "id"), d))) else { continue };
            let app = shelf::place(&dir).is_some();
            let real = app || std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) && std::fs::canonicalize(&dir).is_ok();
            if !real {
                return Err(Error::Bad(format!("canvas {}: flow folder {} is missing or is not a real folder", s(c, "id"), dir.display())));
            }
            let list = flow::files(&dir).map_err(|e| Error::Bad(format!("flow folder {} cannot be read: {e}", dir.display())))?;
            if flow_files.len() + list.len() > MAX_FLOW_FILES {
                return Err(Error::Bad(format!("the flow folders of this file hold more than {MAX_FLOW_FILES} files")));
            }
            for (rel, path) in list {
                total = total.saturating_add(shelf::stat(&path).map_or(0, |m| m.len).max(MIN_FLOW_FILE_BYTES));
                if total > crate::MAX_FILE_BYTES {
                    return Err(Error::Limit { kind: "file_bytes", max: crate::MAX_FILE_BYTES, value: total });
                }
                let data = flow::clean(&rel, shelf::read(&path)?)?;
                let sha = shelf::sha(&data);
                flow_files.push(json!({"canvas_id": s(c, "id"), "path": rel, "sha": sha}).as_object().cloned().unwrap_or_default());
                if packed.insert(sha.clone()) { assets.push(Blob { sha, mime: "application/octet-stream".into(), data }); }
            }
            let name = if app { "flow".into() } else { dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() };
            c.insert("flow_dir".into(), json!(name));
        }
        let title = s(&f, "title");
        let mut meta = Map::new();
        meta.insert("title".into(), json!(title));
        meta.insert("exported_at".into(), json!(now().to_string()));
        meta.insert("app".into(), json!("anyfeedback"));
        if !images.is_empty() { meta.insert("comment_images".into(), Value::Object(images)); }
        let notes = self.notes_of(file_id, &ids, &q)?;
        if !notes.is_empty() { meta.insert("briefs".into(), Value::Object(notes)); }
        let approvals = self.approvals_of(&canvases.iter().map(|c| s(c, "id")).collect::<Vec<_>>())?;
        if !approvals.is_empty() { meta.insert("approvals".into(), Value::Object(approvals)); }
        let mut shapes = Map::new();
        for c in &canvases {
            let list = self.shapes(&s(c, "id"))?;
            if list.as_array().is_some_and(|l| !l.is_empty()) { shapes.insert(s(c, "id"), list); }
        }
        if !shapes.is_empty() { meta.insert("shapes".into(), Value::Object(shapes)); }
        Ok((title.clone(), anyc::pack(&meta, &canvases, &artboards, &links, &comments, &assets, &flow_files)?))
    }

    /// Load the .anyc bytes `data` as a new file with new canvas, artboard and comment ids, bound to `chat_id` ("" for none),
    /// titled `title` or the title stored in the file, and return {id, title, canvases, flows, warnings}; the comments come back as history
    /// (see `history`), which reaches no chat until a person replies to one or reopens it. The `flow_files` of each canvas become its flow, kept in the app (see [`shelf`]), and `flows` lists
    /// {canvas} for those canvases. Any other canvas has no folder: the folder path a version 1 or 2 file was saved
    /// with is ignored, and `warnings` names each canvas that came without its flow folder that way. Base64 data: URIs in the HTML are moved to blobs as by `publish`; the file's own blobs whose bytes match
    /// their SHA-256 are stored too, each artboard's `refs` are the blobs its HTML names, and each comment gets back the images
    /// the file lists for it under the meta key `comment_images`. The shapes of each canvas come back too, `warnings` telling
    /// how many were refused (see `restore_shapes`). A saved session among the flow files is left out, with a warning, and so is the text typed by their fill steps (see [`flow::clean`]). Fail with `Bad` when `data` is not
    /// a valid .anyc file, one of its comments has an anchor, meta or files that is not the JSON it must be, or one of its flow files has a path refused by [`flow::check_new`], appears twice in its canvas, belongs
    /// to no canvas of the file or has no matching asset, or the file holds more than [`MAX_FLOW_FILES`] flow files, writing
    /// nothing then; with the `Limit` of [`crate::check_page`] when one of its canvases fails it, and with a `Limit` of kind
    /// "file_bytes" when its screens' HTML and distinct blobs plus its flow files, each counted as at least
    /// [`MIN_FLOW_FILE_BYTES`], pass [`crate::MAX_FILE_BYTES`].
    pub fn import_file(&self, data: &[u8], chat_id: &str, title: &str) -> Result<Value> {
        let mut d = anyc::unpack(data)?;
        history(&mut d.comments)?;
        let mut assets: HashMap<String, Blob> = std::mem::take(&mut d.assets).into_iter()
            .filter(|b| format!("{:x}", sha2::Sha256::digest(&b.data)) == b.sha).map(|b| (b.sha.clone(), b)).collect();
        for a in d.artboards.iter_mut() {
            let (h, found) = blob::extract(&s(a, "html"));
            for b in found { assets.entry(b.sha.clone()).or_insert(b); }
            a.insert("html".into(), Value::String(h));
        }
        let stored = |sha: &str| self.db().ok()?.query_row("SELECT length(data) FROM blobs WHERE sha=?", params![sha], |r| r.get::<_, i64>(0)).ok().map(|n| n.max(0) as u64);
        let refs: HashMap<String, Vec<(String, u64)>> = d.artboards.iter().map(|a| {
            let r = blob::refs(&s(a, "html")).into_iter().filter_map(|sha| {
                let n = assets.get(&sha).map(|b| b.data.len() as u64).or_else(|| stored(&sha));
                n.map(|n| (sha, n))
            }).collect();
            (s(a, "id"), r)
        }).collect();
        let mut pages: HashMap<String, (u64, u64, u64, Vec<(String, u64)>)> = HashMap::new();
        for a in &d.artboards {
            let side = |k: &str| a[k].as_i64().unwrap_or(0).max(0) as u64;
            let p = pages.entry(s(a, "canvas_id")).or_default();
            p.0 += 1;
            p.1 = p.1.saturating_add(side("width").saturating_mul(side("height")));
            p.2 += s(a, "html").len() as u64;
            p.3.extend(refs[&s(a, "id")].iter().cloned());
        }
        for (n, area, bytes, r) in pages.values() {
            crate::check_page(*n, *area, Self::weight(*bytes, r.iter().cloned()))?;
        }
        let cmap: HashMap<String, String> = d.canvases.iter().map(|c| (s(c, "id"), new_id())).collect();
        let mut tree: HashMap<String, Vec<(String, &Blob)>> = HashMap::new();
        let mut seen = std::collections::HashSet::new();
        let mut flow_bytes = 0u64;
        if d.flow_files.len() > MAX_FLOW_FILES {
            return Err(Error::Bad(format!("the file holds more than {MAX_FLOW_FILES} flow files")));
        }
        for f in &d.flow_files {
            let (cid, rel) = (s(f, "canvas_id"), s(f, "path"));
            flow::check_new(&rel)?;
            let new = cmap.get(&cid).ok_or_else(|| Error::Bad(format!("flow file {rel:?} belongs to no canvas of the file")))?;
            if !seen.insert((cid.clone(), rel.to_lowercase())) { return Err(Error::Bad(format!("flow file {rel:?} appears twice"))); }
            let b = assets.get(&s(f, "sha")).ok_or_else(|| Error::Bad(format!("flow file {rel:?} has no content")))?;
            flow_bytes = flow_bytes.saturating_add((b.data.len() as u64).max(MIN_FLOW_FILE_BYTES));
            tree.entry(new.clone()).or_default().push((rel, b));
        }
        let mut sessions = Vec::new();
        for (cid, files) in tree.iter_mut() {
            let all: Vec<(String, Vec<u8>)> = files.iter().filter(|(rel, _)| !flow::is_asset(rel)).map(|(rel, b)| (rel.clone(), b.data.clone())).collect();
            for x in flow::secrets(&all).iter().filter(|x| x["kind"] == "session") {
                files.retain(|(rel, _)| x["file"] != rel.as_str());
                sessions.push(format!("canvas {cid}: the saved session {} of the file was left out; freeze its screens again with --state", x["file"]));
            }
        }
        let total = Self::weight(pages.values().map(|p| p.2).sum(), pages.values().flat_map(|p| p.3.iter().cloned())).saturating_add(flow_bytes);
        if total > crate::MAX_FILE_BYTES {
            return Err(Error::Limit { kind: "file_bytes", max: crate::MAX_FILE_BYTES, value: total });
        }
        let stored = d.meta.get("title").and_then(Value::as_str).unwrap_or("");
        let title: String = (if !title.is_empty() { title } else if !stored.is_empty() { stored } else { "Imported" }).trim().chars().take(200).collect();
        let amap: HashMap<String, String> = d.artboards.iter().map(|a| (s(a, "id"), new_id())).collect();
        let (fid, mmap) = self.import_rows(&d, chat_id, &title, &cmap, &amap, &refs, &assets, &tree)?;
        let pics: Map<String, Value> = d.meta.get("comment_images").and_then(Value::as_str).and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default();
        for (old, shas) in &pics {
            let Some(new) = old.parse::<i64>().ok().and_then(|o| mmap.get(&o)) else { continue };
            let blobs: Vec<Blob> = shas.as_array().into_iter().flatten().filter_map(|h| assets.get(h.as_str()?))
                .map(|b| Blob { sha: b.sha.clone(), mime: b.mime.clone(), data: b.data.clone() }).collect();
            self.attach(*new, &blobs)?;
        }
        let notes: Map<String, Value> = d.meta.get("briefs").and_then(Value::as_str).and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default();
        self.restore_notes(&fid, &notes, &cmap, &amap)?;
        let approvals: Map<String, Value> = d.meta.get("approvals").and_then(Value::as_str).and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default();
        self.restore_approvals(&approvals, &cmap, &amap, &mmap)?;
        let flows: Vec<Value> = d.canvases.iter().filter_map(|c| { let cid = &cmap[&s(c, "id")]; tree.contains_key(cid).then(|| json!({"canvas": cid})) }).collect();
        let mut warnings: Vec<String> = d.canvases.iter().filter(|c| d.version < 3 && c["flow_dir"].as_str().is_some_and(|f| !f.is_empty()))
            .map(|c| format!("canvas {} came without its flow folder: this .anyc was saved before flow folders travelled; copy that folder here and run: anyfeedback relink-flow --canvas {} --flow <folder>", cmap[&s(c, "id")], cmap[&s(c, "id")])).collect();
        warnings.extend(sessions);
        warnings.extend(self.restore_shapes(&d, &cmap, &amap, &mmap)?);
        Ok(json!({"id": fid, "title": title, "canvases": cmap.len(), "flows": flows, "warnings": warnings}))
    }

    /// Write the shapes of the unpacked .anyc `d`, kept under its meta key `shapes` as {canvas id: [shape]}, onto the imported canvases
    /// (old to new ids in `cmap`), with the same ids and what a person had changed in them (see `shapes::was_of`): arrows end on the new ids of the artboards (`amap`) and questions name the new id of their
    /// comment (`mmap`). The ones `shapes::shape_of` refuses, those with the id of another and those past MAX_SHAPES of a canvas are left out, and so are
    /// arrows that lost an end and canvases the file does not hold; return one warning per canvas that lost any.
    fn restore_shapes(&self, d: &anyc::Unpacked, cmap: &HashMap<String, String>, amap: &HashMap<String, String>, mmap: &HashMap<i64, i64>) -> Result<Vec<String>> {
        let shapes: Map<String, Value> = d.meta.get("shapes").and_then(Value::as_str).and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default();
        let mut warnings = Vec::new();
        for (old, list) in &shapes {
            let (Some(cid), Some(list)) = (cmap.get(old), list.as_array()) else { continue };
            let mut ids = HashSet::new();
            let mut kept: Vec<Value> = list.iter().filter_map(|v| {
                let mut x = shapes::shape_of(v, shapes::id_of(v, new_id).ok()?).ok()?;
                if let Some(w) = shapes::was_of(&x, v) { x["was"] = w; }
                for k in ["from", "to"] { if let Some(a) = x[k]["artboard"].as_str().and_then(|a| amap.get(a)) { x[k]["artboard"] = json!(a); } }
                if x["kind"] == "question" { x["ask"] = json!(mmap.get(&x["ask"].as_i64()?)?); }
                ids.insert(s(x.as_object()?, "id")).then_some(x)
            }).take(MAX_SHAPES).collect();
            shapes::prune(&mut kept);
            if kept.len() < list.len() { warnings.push(format!("canvas {cid}: {} shapes of the file are not valid and were left out", list.len() - kept.len())); }
            if !kept.is_empty() { self.write("INSERT OR REPLACE INTO meta VALUES (?, ?)", params![format!("shapes:{cid}"), Value::Array(kept).to_string()])?; }
        }
        Ok(warnings)
    }

    /// Return the briefs of file `file_id`, of its canvases (`ids`, bound to the placeholders `q`) and of their stored artboards
    /// that have a text or links, as {file: {brief, links}, canvases: {id: {brief, links}}, artboards: {id: {brief, links}}},
    /// leaving out each part that is empty; the briefs of flow screens travel in their flow.json.
    fn notes_of(&self, file_id: &str, ids: &[Sql], q: &str) -> Result<Map<String, Value>> {
        let note = |r: &Map<String, Value>| -> Option<Value> {
            let links = decoded(r, "links", json!([]));
            let links = if links.is_array() { links } else { json!([]) };
            (!s(r, "brief").is_empty() || links.as_array().is_some_and(|l| !l.is_empty())).then(|| json!({"brief": s(r, "brief"), "links": links}))
        };
        let group = |rows: Rows| -> Map<String, Value> { rows.iter().filter_map(|r| note(r).map(|n| (s(r, "id"), n))).collect() };
        let mut out = Map::new();
        if let Some(n) = self.all("SELECT brief, links FROM files WHERE id=?", params![file_id])?.first().and_then(note) { out.insert("file".into(), n); }
        let canvases = group(self.all(&format!("SELECT id, brief, links FROM canvases WHERE id IN ({q}) ORDER BY id"), params_from_iter(ids.to_vec()))?);
        let artboards = group(self.all(&format!("SELECT id, brief, links FROM artboards WHERE canvas_id IN ({q}) ORDER BY id"), params_from_iter(ids.to_vec()))?);
        if !canvases.is_empty() { out.insert("canvases".into(), Value::Object(canvases)); }
        if !artboards.is_empty() { out.insert("artboards".into(), Value::Object(artboards)); }
        Ok(out)
    }

    /// Write the briefs `notes` read from an .anyc file (shaped as `notes_of` returns them) onto the imported file `fid`, its
    /// canvases (old to new ids in `cmap`) and artboards (`amap`), each text cut to 4000 characters and each link refused by
    /// `web_link` left out; ids the file does not hold are skipped.
    fn restore_notes(&self, fid: &str, notes: &Map<String, Value>, cmap: &HashMap<String, String>, amap: &HashMap<String, String>) -> Result<()> {
        let put = |table: &str, id: &str, n: &Value| -> Result<()> {
            let text: String = n["brief"].as_str().unwrap_or("").chars().take(4000).collect();
            let links: Vec<Value> = n["links"].as_array().into_iter().flatten().take(50)
                .filter_map(|l| web_link(l["url"].as_str().unwrap_or(""), l["label"].as_str().unwrap_or("")).ok()).collect();
            self.write(&format!("UPDATE {table} SET brief=?, links=? WHERE id=?"), params![text, Value::Array(links).to_string(), id])?;
            Ok(())
        };
        if let Some(n) = notes.get("file") { put("files", fid, n)?; }
        for (table, key, map) in [("canvases", "canvases", cmap), ("artboards", "artboards", amap)] {
            for (old, n) in notes.get(key).and_then(Value::as_object).into_iter().flatten() {
                if let Some(new) = map.get(old) { put(table, new, n)?; }
            }
        }
        Ok(())
    }

    /// Insert, in one transaction, the file of the unpacked .anyc `d` titled `title` for `chat_id` with its canvases (new ids in
    /// `cmap`, each with the files `tree` holds for its new id as its flow, and with no flow when it holds none),
    /// artboards (new ids in `amap`, their blobs of `refs` taken from `assets`), links and comments; return the new file id and
    /// the map from old to new comment ids.
    #[allow(clippy::too_many_arguments)]
    fn import_rows(&self, d: &anyc::Unpacked, chat_id: &str, title: &str, cmap: &HashMap<String, String>, amap: &HashMap<String, String>,
                   refs: &HashMap<String, Vec<(String, u64)>>, assets: &HashMap<String, Blob>, tree: &HashMap<String, Vec<(String, &Blob)>>) -> Result<(String, HashMap<i64, i64>)> {
        let fid = new_id();
        let mut mmap: HashMap<i64, i64> = HashMap::new();
        let art = |v: &Value| -> Sql { v.as_str().map(|a| Sql::Text(amap.get(a).cloned().unwrap_or_else(|| a.to_string()))).unwrap_or(Sql::Null) };
        let or_now = |v: &Value| v.as_f64().unwrap_or_else(now);
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("INSERT INTO files (id, title, chat_id, created_at) VALUES (?,?,?,?)", params![fid, title, chat_id, now()])?;
        for c in &d.canvases {
            tx.execute("INSERT INTO canvases (id, title, chat_id, chat_label, created_at, flow_dir, next_number, file_id) VALUES (?,?,?,?,?,?,?,?)",
                       params![cmap[&s(c, "id")], c["title"].as_str(), chat_id, s(c, "chat_label"), or_now(&c["created_at"]),
                               tree.get(&cmap[&s(c, "id")]).map(|_| shelf::APP),
                               c["next_number"].as_i64().filter(|n| *n != 0).unwrap_or(1), fid])?;
            let files: Vec<shelf::Change> = tree.get(&cmap[&s(c, "id")]).into_iter().flatten().map(|(rel, b)| { let b = flow::clean(rel, b.data.clone())?; Ok((rel.clone(), Some(if rel == "flow.json" { flow::unapproved(b) } else { b }))) }).collect::<Result<_>>()?;
            shelf::put(&tx, &cmap[&s(c, "id")], &files)?;
        }
        for a in &d.artboards {
            let Some(cid) = cmap.get(&s(a, "canvas_id")) else { continue };
            tx.execute("INSERT INTO artboards (id, canvas_id, label, html, state, rev, width, height, pos, updated_at, x, y, view_h) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
                       params![amap[&s(a, "id")], cid, a["label"].as_str(), squeeze::page(&tx, cid, &s(a, "html"))?, a["state"].as_str().map(|t| if t == "approved" { "active" } else { t }), a["rev"].as_i64().filter(|n| *n != 0).unwrap_or(1),
                               a["width"].as_i64(), a["height"].as_i64(), a["pos"].as_i64(), or_now(&a["updated_at"]), a["x"].as_f64(), a["y"].as_f64(), a["view_h"].as_f64()])?;
            for (sha, _) in &refs[&s(a, "id")] {
                if let Some(b) = assets.get(sha) { tx.execute("INSERT OR IGNORE INTO blobs VALUES (?,?,?)", params![b.sha, b.mime, b.data])?; }
                tx.execute("INSERT OR IGNORE INTO refs VALUES (?,?)", params![amap[&s(a, "id")], sha])?;
            }
        }
        for k in &d.links {
            let Some(cid) = cmap.get(&s(k, "canvas_id")) else { continue };
            tx.execute("INSERT INTO links VALUES (?,?,?,?)", params![cid, k["key"].as_str(), art(&k["artboard_id"]), k["selector"].as_str()])?;
        }
        for c in &d.comments {
            let Some(cid) = cmap.get(&s(c, "canvas_id")) else { continue };
            let parent = c["parent_id"].as_i64();
            if parent.is_some_and(|p| !mmap.contains_key(&p)) { continue; }
            let seq = if parent.is_none() { next_seq(&tx)? } else { 0 };
            tx.execute("INSERT INTO comments (canvas_id, artboard_id, parent_id, number, anchor, text, author, files, state, reason, created_at, seq, meta) \
                        VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
                       params![cid, art(&c["artboard_id"]), parent.map(|p| mmap[&p]), c["number"].as_i64(), s(c, "anchor"), c["text"].as_str(),
                               c["author"].as_str(), s(c, "files"), s(c, "state"), c["reason"].as_str(), or_now(&c["created_at"]), seq, s(c, "meta")])?;
            if let Some(old) = c["id"].as_i64() { mmap.insert(old, tx.last_insert_rowid()); }
        }
        tx.commit()?;
        Ok((fid, mmap))
    }

    /// Return [{id, title, chat_id, chat_label, pending}] for every canvas bound to `chat_id` that is not in the trash, oldest first, `pending` being its open comment count, without a release the agent received and answered last (see `answered_release`).
    pub fn canvases_for_chat(&self, chat_id: &str) -> Result<Value> {
        self.expire_claims()?;
        self.pending("v.chat_id=?", chat_id)
    }

    /// Return the canvases outside the trash of every other chat than `chat_id` that have pending comments, as `canvases_for_chat` does.
    pub fn pending_elsewhere(&self, chat_id: &str) -> Result<Value> {
        self.expire_claims()?;
        let all = self.pending("v.chat_id<>?", chat_id)?;
        Ok(Value::Array(all.as_array().into_iter().flatten().filter(|c| c["pending"].as_i64() > Some(0)).cloned().collect()))
    }

    /// Return the canvases outside the trash whose chat matches `which`, an SQL condition on `chat_id`, as `canvases_for_chat` does.
    fn pending(&self, which: &str, chat_id: &str) -> Result<Value> {
        Ok(list(self.all(&format!("SELECT v.id, v.title, v.chat_id, v.chat_label, (SELECT COUNT(*) FROM comments c WHERE c.canvas_id=v.id AND c.parent_id IS NULL AND c.state='open' \
                          AND NOT (json_extract(CASE WHEN json_valid(c.anchor) THEN c.anchor ELSE '{{}}' END, '$.kind')='release' AND c.delivered_at IS NOT NULL \
                                   AND COALESCE((SELECT r.author FROM comments r WHERE r.parent_id=c.id ORDER BY r.id DESC LIMIT 1), '')='agent')) pending \
                          FROM canvases v WHERE {which} AND {LIVE} ORDER BY v.created_at"), params![chat_id])?))
    }
}

#[cfg(test)]
mod around_tests {
    /// The words around the match are cut to 60 characters on each side, whatever the case and the accents.
    #[test]
    fn around_cuts_the_text_on_both_sides() {
        assert_eq!(super::around("Total da AÇÃO", "ação").as_deref(), Some("Total da AÇÃO"));
        let got = super::around(&format!("{} Meta {}", "é".repeat(90), "b".repeat(90)), "meta").unwrap();
        assert!(got.starts_with("…é") && got.ends_with("b…") && got.chars().count() == 126, "{got}");
        assert_eq!(super::around("nothing", "meta"), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    fn sample_flow(root: &Path, screens: usize) {
        std::fs::create_dir_all(root.join("screens")).unwrap();
        std::fs::create_dir_all(root.join("shared")).unwrap();
        std::fs::write(root.join("shared/app.css"), ".go{color:rgb(255, 0, 0)}\n".repeat(200)).unwrap();
        let list: Vec<Value> = (0..screens).map(|i| {
            let body = format!("<html><head><link rel=\"stylesheet\" href=\"../shared/app.css\"></head><body><a class=\"go\">Screen {i}</a>{}</body></html>", "<p>lorem ipsum dolor</p>".repeat(100));
            std::fs::write(root.join(format!("screens/s{i}.html")), body).unwrap();
            json!({"id": format!("s{i}"), "label": format!("S{i}"), "file": format!("screens/s{i}.html"), "width": 1440, "height": 900, "x": i * 1600, "y": 0})
        }).collect();
        let edges: Vec<Value> = (1..screens).map(|i| json!({"id": format!("e{i}"), "from": format!("s{}", i - 1), "to": format!("s{i}"), "label": "Next"})).collect();
        std::fs::write(root.join("flow.json"), json!({"version": 1, "title": "Sample", "screens": list, "edges": edges}).to_string()).unwrap();
    }


    #[test]
    fn a_file_without_canvases_lists_an_empty_chat_label() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-label-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let fid = st.file_for("chat", "", "t", false).unwrap();
        st.trash_file(&fid).unwrap();
        assert_eq!(st.list_files("", true).unwrap()[0]["chat_label"], json!(""));
    }

    /// Return the ids a plan (see `handover_plan`) releases, in order, and its skipped artboards as (id, why).
    fn split(plan: &Value) -> (Vec<String>, Vec<(String, String)>) {
        let text = |v: &Value| v.as_str().unwrap().to_string();
        let of = |k: &str| plan["pages"].as_array().unwrap().iter().flat_map(|p| p[k].as_array().unwrap().clone()).collect::<Vec<_>>();
        (of("artboards").iter().map(|a| text(&a["id"])).collect(), of("skipped").iter().map(|a| (text(&a["id"]), text(&a["why"]))).collect())
    }

    #[test]
    fn a_release_covers_exactly_what_its_preview_named_and_reaches_the_agent_once() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-handover-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let c = st.create_canvas("1 Orders", "chat", "", "", false).unwrap();
        let (one, file) = (c["id"].as_str().unwrap().to_string(), c["file_id"].as_str().unwrap().to_string());
        let two = st.create_canvas("2 Stock", "chat", "", &file, false).unwrap()["id"].as_str().unwrap().to_string();
        let add = |cid: &str, l: &str| st.publish(cid, l, Some("<p>x</p>"), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        let (list, order, sent, no, hidden) = (add(&one, "List"), add(&one, "Order"), add(&one, "Mobile"), add(&one, "Old"), add(&one, "Hidden"));
        let stock = add(&two, "Stock");
        st.set_artboard_state(&list, "approved").unwrap();
        st.set_artboard_state(&sent, "approved").unwrap();
        st.record_verify(&sent, &json!({"ok": true, "approved_version": 1})).unwrap();
        st.set_artboard_state(&sent, "delivered").unwrap();
        st.set_artboard_state(&no, "rejected").unwrap();
        st.set_artboard_state(&hidden, "archived").unwrap();
        let why = |id: &String, w: &str| (id.clone(), w.to_string());
        let out = vec![why(&sent, "delivered"), why(&no, "rejected"), why(&hidden, "archived")];
        let approved = st.handover_plan(&one, "approved").unwrap();
        assert_eq!(split(&approved), (vec![list.clone()], [vec![why(&order, "unapproved")], out.clone()].concat()));
        assert_eq!(split(&st.handover_plan(&one, "page").unwrap()), (vec![list.clone(), order.clone()], out.clone()));
        let plan = st.handover_plan(&one, "file").unwrap();
        assert_eq!(split(&plan), (vec![list.clone(), order.clone(), stock.clone()], out));
        assert_eq!((plan["total"].clone(), plan["approves"].clone()), (json!(3), json!(2)));

        assert!(matches!(st.hand_over(&one, "file", &approved["pages"], "go", "Ana"), Err(Error::Conflict(_))));
        assert_eq!(st.artboard(&order).unwrap()["state"], json!("active"));
        assert!(st.inbox("chat", 0).unwrap().is_empty());
        let r = st.hand_over(&one, "file", &plan["pages"], "go", "Ana").unwrap();
        let inbox = st.inbox("chat", 0).unwrap();
        assert_eq!((inbox.len(), inbox[0]["id"].clone()), (1, r["id"].clone()));
        assert_eq!(r["anchor"], json!({"kind": "release", "scope": "file", "artboards": [list, order], "pages": [
            {"canvas_id": one, "title": "1 Orders", "artboards": [list, order]}, {"canvas_id": two, "title": "2 Stock", "artboards": [stock]}]}));
        for id in [&list, &order, &stock] { assert_eq!(st.artboard(id).unwrap()["state"], json!("approved")); }

        let again = st.handover_plan(&one, "file").unwrap();
        assert_eq!(again["total"], json!(0));
        assert_eq!(split(&again).1.iter().filter(|(_, w)| w == "developing").count(), 3);
        assert!(matches!(st.hand_over(&one, "file", &again["pages"], "go", "Ana"), Err(Error::Bad(_))));
        let seen = st.get_canvas(&two).unwrap()["releases"][0].clone();
        assert_eq!((seen["id"].clone(), seen["total"].clone(), seen["done"].clone()), (r["id"].clone(), json!(3), json!(0)));
        st.record_verify(&stock, &json!({"ok": true, "approved_version": 1})).unwrap();
        st.set_artboard_state(&stock, "delivered").unwrap();
        assert_eq!(st.releases(&one).unwrap()[0]["done"], json!(1));
        st.resolve(r["id"].as_i64().unwrap(), true).unwrap();
        assert_eq!(st.releases(&one).unwrap()[0]["done"], json!(1));
        assert!(split(&st.handover_plan(&one, "page").unwrap()).1.contains(&why(&list, "developing")));
        st.fail(r["id"].as_i64().unwrap(), "no project").unwrap();
        assert_eq!(st.handover_plan(&one, "file").unwrap()["total"], json!(2));
        assert!(matches!(st.handover_plan(&one, "all"), Err(Error::Bad(_))));
        assert!(matches!(st.handover_plan("nope", "page"), Err(Error::NotFound(_))));
    }

    #[test]
    fn a_release_of_a_flow_approves_its_screens_and_leaves_the_other_versions_out() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-handflow-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("anyfeedback.db")).unwrap();
        let cid = st.open_app("Orders", "", Vec::new(), "chat", "lbl", "", true).unwrap()["id"].as_str().unwrap().to_string();
        for l in ["List", "New"] { st.publish(&cid, l, Some("<h1>x</h1>"), None, None, None, None, None, None).unwrap(); }
        st.set_artboard_state(&st.ref_of(&cid, "new").unwrap(), "archived").unwrap();
        let plan = st.handover_plan(&cid, "page").unwrap();
        assert_eq!(split(&plan), (vec!["list".to_string()], vec![("new".to_string(), "archived".to_string())]));
        st.hand_over(&cid, "page", &plan["pages"], "go", "Ana").unwrap();
        assert!(st.approved(&st.ref_of(&cid, "list").unwrap()).unwrap());
        let r = st.releases(&cid).unwrap()[0].clone();
        assert_eq!(r["total"], json!(1));
        st.resolve(r["id"].as_i64().unwrap(), false).unwrap();
        assert_eq!(split(&st.handover_plan(&cid, "page").unwrap()).1[0], ("list".to_string(), "delivered".to_string()));
        st.add_comment(&cid, Some("list"), &json!({}), "one more thing", "p", false, &json!({})).unwrap();
        assert_eq!(split(&st.handover_plan(&cid, "page").unwrap()).0, vec!["list".to_string()]);
    }

    #[test]
    fn a_held_reply_keeps_the_comment_held_until_it_is_released() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-heldreply-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = st.create_canvas("t", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let id = st.add_comment(&cid, None, &json!({}), "first", "p", false, &json!({})).unwrap()["id"].as_i64().unwrap();
        st.resolve(id, false).unwrap();
        st.answer(id, "later", "p", true).unwrap();
        assert_eq!(st.comment(id).unwrap()["state"], json!("held"));
        assert_eq!(st.release(&cid, None).unwrap(), 1);
        assert_eq!(st.comment(id).unwrap()["state"], json!("open"));
        st.answer(id, "now", "p", false).unwrap();
        assert_eq!(st.comment(id).unwrap()["state"], json!("open"));
    }

    #[test]
    fn the_queue_shows_the_comment_worked_on_now_and_numbers_the_ones_waiting() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-queue-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = st.create_canvas("t", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let ids: Vec<i64> = (0..4).map(|i| st.add_comment(&cid, None, &json!({}), &format!("c{i}"), "p", false, &json!({})).unwrap()["id"].as_i64().unwrap()).collect();
        st.claim(ids[0], "chat").unwrap();
        st.claim(ids[2], "chat").unwrap();
        st.set_step(ids[0], "Planejando").unwrap();
        let q = |i: usize| st.get_canvas(&cid).unwrap()["comments"].as_array().unwrap().iter().find(|c| c["id"] == json!(ids[i])).unwrap()["queue"].clone();
        assert_eq!(q(0), json!({"now": true, "step": "Planejando"}));
        assert_eq!(q(1), json!({"pos": 1, "of": 3}));
        assert_eq!(q(2), json!({"pos": 2, "of": 3}));
        assert_eq!(q(3), json!({"pos": 3, "of": 3}));
        st.order(ids[3], ids[1], false).unwrap();
        assert_eq!((q(3)["pos"].clone(), q(1)["pos"].clone(), q(2)["pos"].clone()), (json!(1), json!(2), json!(3)));
        st.order(ids[3], ids[1], true).unwrap();
        assert_eq!((q(1)["pos"].clone(), q(3)["pos"].clone(), q(2)["pos"].clone()), (json!(1), json!(2), json!(3)));
        st.order(ids[3], ids[2], true).unwrap();
        assert!(st.order(ids[3], ids[3], true).is_err());
        let last = st.add_comment(&cid, None, &json!({"kind": "canvas"}), "last", "p", false, &json!({})).unwrap()["id"].as_i64().unwrap();
        assert!(st.stop(last).is_err());
        st.claim(last, "chat").unwrap();
        assert_eq!(st.stop(last).unwrap()["state"], "held");
        let heard = |id: i64| st.inbox("chat", 0).unwrap().into_iter().find(|i| i["id"] == id).map(|i| i["stopped"].clone());
        assert_eq!(heard(last), Some(json!(true)));
        assert!(st.set_step(last, "x").is_err() && st.set_comment_state(last, "doing", "").is_err());
        st.deliver(&[last]).unwrap();
        assert_eq!(heard(last), None);
        st.release(&cid, None).unwrap();
        assert_eq!(heard(last), Some(json!(false)));
        st.delete(last).unwrap();
        st.resolve(ids[0], false).unwrap();
        assert_eq!(q(0), Value::Null);
        assert_eq!(q(2), json!({"now": true, "step": ""}));
        assert_eq!(q(1), json!({"pos": 1, "of": 2}));
    }

    #[test]
    fn rejecting_an_artboard_takes_its_requests_out_of_the_queue_and_undoing_it_brings_them_back() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-stop-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = st.create_canvas("t", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let art = |name: &str| st.publish(&cid, name, Some("<p>x</p>"), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        let (one, two) = (art("one"), art("two"));
        let ask = |a: &str, held: bool, meta: Value| st.add_comment(&cid, Some(a), &json!({"selector": "p"}), "bigger", "p", held, &meta).unwrap()["id"].as_i64().unwrap();
        let sent = ask(&one, false, json!({}));
        let kept = ask(&one, true, json!({}));
        let both = ask(&one, false, json!({"targets": [{"artboard_id": one}, {"artboard_id": two}]}));
        let other = ask(&two, false, json!({}));
        let busy = ask(&one, false, json!({}));
        st.claim(busy, "chat").unwrap();
        st.reply(busy, "On it", &[]).unwrap();
        let states = || [sent, kept, both, other, busy].map(|c| st.comment(c).unwrap()["state"].as_str().unwrap().to_string());
        let verdict = |v: &str| st.add_comment(&cid, Some(&one), &json!({"kind": "verdict", "verdict": v}), v, "p", false, &json!({"via": "verdict"})).unwrap();
        let before = verdict("approved")["id"].as_i64().unwrap();
        assert_eq!(verdict("rejected")["state"], json!("open"));
        assert_eq!(states(), ["resolved", "resolved", "open", "open", "resolved"]);
        assert!(!st.queue_of("chat").unwrap().contains_key(&busy));
        assert_eq!(st.thread(busy).unwrap()[0]["text"], json!("On it"));
        verdict("active");
        assert_eq!(states(), ["open", "held", "open", "open", "open"]);
        assert!(st.comment(kept).unwrap()["meta"]["rejected"].is_null());
        assert_eq!(st.comment(before).unwrap()["state"], json!("resolved"));
    }

    #[test]
    fn a_verdict_comment_sets_the_state_of_its_screen_and_reaches_the_chat() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-verdict-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = st.create_canvas("t", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let aid = st.publish(&cid, "one", Some("<p>x</p>"), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        let verdict = |v: &str| st.add_comment(&cid, Some(&aid), &json!({"kind": "verdict", "verdict": v}), "why", "p", false, &json!({"via": "verdict"}));
        assert_eq!(verdict("approved").unwrap()["state"], json!("open"));
        assert_eq!(st.artboard(&aid).unwrap()["state"], json!("approved"));
        st.set_artboard_state(&aid, "developing").unwrap();
        assert!(st.approved(&aid).unwrap());
        verdict("rejected").unwrap();
        assert_eq!(st.artboard(&aid).unwrap()["state"], json!("rejected"));
        assert!(!st.approved(&aid).unwrap());
        verdict("active").unwrap();
        assert_eq!(st.artboard(&aid).unwrap()["state"], json!("active"));
        assert!(verdict("chosen").is_err());
        assert!(st.add_comment(&cid, None, &json!({"kind": "verdict", "verdict": "approved"}), "x", "p", false, &json!({})).is_err());
        assert_eq!(st.set_artboard_state(&aid, "approved").unwrap()["state"], json!("approved"));
    }

    #[test]
    fn announced_screens_hold_their_place_until_they_arrive_fail_or_the_import_goes_silent() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-arrivals-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = st.create_canvas("C", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let seen = || st.get_canvas(&cid).unwrap()["artboards"].as_array().unwrap().iter()
            .map(|a| (a["id"].as_str().unwrap().to_string(), a["state"].as_str().unwrap().to_string(), a["error"].as_str().map(String::from))).collect::<Vec<_>>();
        let screens: Vec<Value> = ["a", "b", "c", "d"].iter().map(|i| json!({"id": i, "label": i, "width": 390, "height": 700})).collect();
        assert_eq!(st.announce(&cid, &json!({"screens": screens})).unwrap()["waiting"], 4);
        assert_eq!(seen().iter().map(|a| a.0.as_str()).collect::<Vec<_>>(), ["a", "b", "c", "d"]);
        assert!(seen().iter().all(|a| a.1 == "generating" && a.2.is_none()));
        let page = |id: &str| (format!("screens/{id}.html"), Some(b"<p>x</p>".to_vec()));
        let flow = |ids: &[&str]| ("flow.json".to_string(), Some(json!({"version": 1, "title": "C", "edges": [],
            "screens": ids.iter().map(|i| json!({"id": i, "label": i, "file": format!("screens/{i}.html")})).collect::<Vec<_>>()}).to_string().into_bytes()));
        st.into_app(&cid, vec![page("a"), page("c"), flow(&["a", "c"])]).unwrap();
        st.announce(&cid, &json!({"failed": [{"id": "b", "error": "the page did not load"}]})).unwrap();
        let now = seen();
        assert_eq!(now.iter().map(|a| a.0.as_str()).collect::<Vec<_>>(), ["a", "b", "c", "d"]);
        assert_eq!((now[0].1.as_str(), now[1].2.as_deref(), now[3].2.as_deref()), ("active", Some("the page did not load"), None));
        assert!(st.expire_arrivals().is_empty());
        st.arrivals.lock().unwrap().get_mut(&cid).unwrap().until = 0.0;
        assert_eq!(st.expire_arrivals(), vec![cid.clone()]);
        assert!(st.expire_arrivals().is_empty());
        assert_eq!(seen()[3].2.as_deref(), Some(""));
        assert!(st.forget_arrival(&cid, "d") && !st.forget_arrival(&cid, "d") && !st.forget_arrival(&cid, "a"));
        st.announce(&cid, &json!({"done": true})).unwrap();
        assert_eq!(seen().iter().map(|a| a.0.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        st.announce(&cid, &json!({"screens": [{"id": "e", "label": "e"}, {"id": "f", "label": "f"}]})).unwrap();
        assert_eq!(st.announce(&cid, &json!({"stop": true})).unwrap(), json!({"id": cid, "waiting": 0, "stopped": true}));
        assert_eq!(seen().iter().map(|a| a.0.as_str()).collect::<Vec<_>>(), ["a", "c"]);
        assert_eq!(st.announce(&cid, &json!({})).unwrap()["stopped"], true);
        assert_eq!(st.announce(&cid, &json!({"done": true})).unwrap()["stopped"], true);
        assert_eq!(st.announce(&cid, &json!({})).unwrap()["stopped"], false);
        st.announce(&cid, &json!({"screens": [{"id": "g", "label": "g", "recipe": {"page": {"id": "g"}}}, {"id": "h", "label": "h"}], "failed": [{"id": "g", "error": "x"}, {"id": "h", "error": "y"}]})).unwrap();
        assert_eq!((st.retry(&cid, "g"), st.retry(&cid, "g"), st.retry(&cid, "h")), (Some(json!({"page": {"id": "g"}})), None, None));
        st.announce(&cid, &json!({"screens": [{"id": "g", "label": "g"}]})).unwrap();
        assert_eq!(seen()[2..].iter().map(|a| (a.0.as_str(), a.2.as_deref())).collect::<Vec<_>>(), [("g", None), ("h", Some("y"))]);
        st.recaptured(&cid, &json!({"unfrozen": [{"id": "a", "error": "no answer"}]})).unwrap();
        assert_eq!(st.get_canvas(&cid).unwrap()["artboards"][0]["trouble"], "no answer");
        st.recaptured(&cid, &json!({"settled": ["a"]})).unwrap();
        assert!(st.get_canvas(&cid).unwrap()["artboards"][0]["trouble"].is_null());
        assert!(st.announce("nope", &json!({})).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn republish_keeps_the_last_versions_until_the_artboard_goes() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-versions-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = st.create_canvas("t", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let page = |n: usize| format!("<p>v{n}</p><img src=\"data:image/png;base64,{}\">", format!("{n:04}").repeat(blob::MIN_BLOB / 4 + 1));
        let aid = st.publish(&cid, "s", Some(&page(1)), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        let blobs = || st.all("SELECT sha FROM blobs", []).unwrap().len();
        let revs = || st.get_canvas(&cid).unwrap()["artboards"][0]["versions"].as_array().unwrap().iter().map(|v| v["rev"].as_i64().unwrap()).collect::<Vec<_>>();
        st.publish(&cid, "s", Some(&page(1)), Some(&aid), None, None, None, None, None).unwrap();
        assert!(revs().is_empty());
        st.publish(&cid, "s", Some(&page(2)), Some(&aid), None, None, None, None, None).unwrap();
        st.publish(&cid, "s", None, Some(&aid), None, None, None, None, None).unwrap();
        st.publish(&cid, "s", Some(&page(3)), Some(&aid), None, None, None, None, None).unwrap();
        assert_eq!(revs(), [2, 3]);
        assert!(st.version_html(&aid, 3).unwrap().0.contains("<p>v2</p>"));
        assert!(st.version_html(&aid, 9).is_err());
        assert_eq!(blobs(), 3);
        for n in 4..30 { st.publish(&cid, "s", Some(&page(n)), Some(&aid), None, None, None, None, None).unwrap(); }
        assert_eq!(revs().len(), MAX_VERSIONS as usize);
        assert_eq!(blobs(), MAX_VERSIONS as usize + 1);
        st.delete_artboard(&aid).unwrap();
        assert_eq!(blobs(), 0);
        assert!(st.all("SELECT rev FROM versions", []).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn republish_keeps_the_screen_state_and_only_fills_generating() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-republish-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = st.create_canvas("t", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let gen = st.publish(&cid, "g", None, None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        assert_eq!(st.artboard(&gen).unwrap()["state"], json!("generating"));
        let a = st.publish(&cid, "g", Some("<p>v1</p>"), Some(&gen), None, None, None, None, None).unwrap();
        assert_eq!(a["state"], json!("active"));
        assert_eq!(a["rev"], json!(2));
        for state in ["approved", "chosen", "rejected", "archived"] {
            let aid = st.publish(&cid, "s", Some("<p>x</p>"), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
            st.set_artboard_state(&aid, state).unwrap();
            let rev0 = st.artboard(&aid).unwrap()["rev"].as_i64().unwrap();
            let r = st.publish(&cid, "s", Some("<p>y</p>"), Some(&aid), None, None, None, None, None).unwrap();
            assert_eq!(r["state"], json!(state));
            assert_eq!(r["rev"].as_i64().unwrap(), rev0 + 1);
        }
    }

    #[test]
    fn relabel_renames_an_artboard_and_refuses_an_empty_label() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-relabel-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = st.create_canvas("t", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let aid = st.publish(&cid, "one", Some("<p>x</p>"), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        assert_eq!(st.relabel(&cid, &aid, "  Login  ").unwrap()["label"], json!("Login"));
        assert_eq!(st.artboard(&aid).unwrap()["label"], json!("Login"));
        assert!(st.relabel(&cid, &aid, " ").is_err());
        assert!(st.relabel(&cid, "nope", "x").is_err());
    }

    #[test]
    fn shapes_hold_texts_and_sections_and_refuse_bad_ones() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-shapes-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = st.create_canvas("t", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let out = st.draw(&cid, &[json!({"kind": "text", "x": 10, "y": -20, "w": 200, "h": 40, "text": "  Login flow "})], &[], "person", "").unwrap();
        let id = out[0]["id"].as_str().unwrap().to_string();
        assert_eq!(out[0]["text"], json!("Login flow"));
        st.draw(&cid, &[json!({"id": id, "kind": "text", "x": 30, "y": 0, "w": 200, "h": 40, "text": "Sign in"})], &[], "person", "").unwrap();
        st.draw(&cid, &[json!({"kind": "section", "x": 0, "y": 0, "w": 1600, "h": 1000, "text": "Checkout"})], &[], "person", "").unwrap();
        let all = st.get_canvas(&cid).unwrap()["shapes"].clone();
        assert_eq!(all.as_array().unwrap().len(), 2);
        assert_eq!(all[0]["text"], json!("Sign in"));
        assert!(st.draw(&cid, &[json!({"kind": "circle", "x": 0, "y": 0, "w": 1, "h": 1, "text": "x"})], &[], "person", "").is_err());
        assert!(st.draw(&cid, &[json!({"kind": "text", "x": 0, "y": 0, "w": 0, "h": 1, "text": "x"})], &[], "person", "").is_err());
        assert_eq!(st.draw(&cid, &[], &[id.clone()], "person", "").unwrap().as_array().unwrap().len(), 1);
        assert!(st.draw("nope", &[json!({"kind": "text", "x": 0, "y": 0, "w": 1, "h": 1, "text": "x"})], &[], "person", "").is_err());
    }

    #[test]
    fn the_agent_writes_on_the_page_and_hears_ticks_and_answers() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-write-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let c = st.create_canvas("t", "chat", "", "", false).unwrap();
        let (cid, fid) = (c["id"].as_str().unwrap().to_string(), c["file_id"].as_str().unwrap().to_string());
        let aid = st.publish(&cid, "one", Some("<p>x</p>"), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        let page = [
            json!({"id": "s", "kind": "section", "x": 0, "y": 0, "w": 900, "h": 700, "text": "Your call", "color": "amber"}),
            json!({"id": "n", "kind": "note", "x": 10, "y": 60, "w": 300, "text": "No way in"}),
            json!({"id": "c", "kind": "check", "x": 10, "y": 120, "w": 300, "items": ["Keep the blocks", "Late in red"]}),
            json!({"id": "q", "kind": "question", "x": 10, "y": 300, "w": 300, "text": "Where?", "options": ["Right", "Top"]}),
            json!({"id": "a", "kind": "arrow", "from": {"shape": "n"}, "to": {"artboard": aid, "selector": "p"}}),
        ];
        let write = |put: &[Value], by: &str| st.draw(&cid, put, &[], by, "Ana");
        let get = |id: &str| st.shapes(&cid).unwrap().as_array().unwrap().iter().find(|x| x["id"] == id).cloned();
        write(&page, "agent").unwrap();
        write(&[json!({"id": "plain", "kind": "section", "x": 0, "y": 900, "w": 900, "h": 300})], "agent").unwrap();
        assert_eq!(get("plain").unwrap()["color"], json!("blue"));
        write(&[json!({"id": "n", "x": 500})], "person").unwrap();
        write(&[json!({"id": "n", "text": "Only a number"})], "agent").unwrap();
        let n = get("n").unwrap();
        assert_eq!((&n["x"], &n["text"], &n["by"]), (&json!(500.0), &json!("Only a number"), &json!("agent")));
        for bad in [json!({"kind": "arrow", "from": {"shape": "zz"}, "to": {"shape": "n"}}), json!({"kind": "arrow", "from": {"shape": "a"}, "to": {"shape": "n"}}),
                    json!({"kind": "question", "x": 0, "y": 0, "w": 9, "text": "?"}), json!({"id": "n", "kind": "text"}), json!({"id": "a b", "kind": "text", "x": 0, "y": 0, "w": 9})] {
            assert!(write(&[json!({"id": "n", "text": "lost"}), bad.clone()], "agent").is_err(), "{bad}");
        }
        assert_eq!(get("n").unwrap()["text"], json!("Only a number"));

        let tick = |a: bool, b: bool| write(&[json!({"id": "c", "items": [{"id": "i1", "text": "Keep the blocks", "done": a}, {"id": "i2", "text": "Late in red", "done": b}]})], "person").unwrap();
        tick(true, false);
        tick(true, true);
        let inbox = st.inbox("chat", 0).unwrap();
        assert_eq!((inbox.len(), &inbox[0]["text"]), (1, &json!("☑ Keep the blocks · ☑ Late in red")));
        st.deliver(&[inbox[0]["id"].as_i64().unwrap()]).unwrap();
        tick(false, true);
        assert_eq!(st.inbox("chat", 0).unwrap().len(), 2);

        write(&page, "agent").unwrap();
        assert_eq!(st.shapes(&cid).unwrap().as_array().unwrap().len(), 6);
        assert_eq!(get("n").unwrap()["x"], json!(500.0));
        write(&[json!({"id": "c", "items": [{"id": "i1", "text": "Keep three blocks", "done": true}, {"id": "i2", "text": "Late in red", "done": true}]})], "person").unwrap();
        let mut again = page[2].clone();
        again["items"] = json!(["Keep the blocks", {"text": "Late in red", "done": false}, "One more"]);
        write(&[again.clone(), json!({"id": "n", "x": 700})], "agent").unwrap();
        write(&[again], "agent").unwrap();
        let items = get("c").unwrap()["items"].clone();
        assert_eq!(items.as_array().unwrap().iter().map(|i| (i["text"].as_str().unwrap(), i["done"] == true)).collect::<Vec<_>>(), vec![("Keep three blocks", true), ("Late in red", true), ("One more", false)]);
        assert_eq!(get("n").unwrap()["x"], json!(700.0));
        assert_eq!(get("c").unwrap()["items"][1]["done"], json!(true));
        let ask = get("q").unwrap()["ask"].as_i64().unwrap();
        assert_eq!((st.comment(ask).unwrap()["state"].clone(), st.comment(ask).unwrap()["meta"]["options"].clone()), (json!("asking"), json!(["Right", "Top"])));

        let new = st.import_file(&st.export_file(&fid).unwrap().1, "", "").unwrap();
        assert_eq!(new["warnings"], json!([]));
        let nid = s(&st.all("SELECT id FROM canvases WHERE file_id=?", params![new["id"].as_str()]).unwrap()[0], "id");
        let copy = st.get_canvas(&nid).unwrap();
        let of = |id: &str| copy["shapes"].as_array().unwrap().iter().find(|x| x["id"] == id).unwrap().clone();
        assert_eq!(of("a")["to"]["artboard"], copy["artboards"][0]["id"]);
        assert_eq!(st.comment(of("q")["ask"].as_i64().unwrap()).unwrap()["canvas_id"], json!(nid));

        st.answer(ask, "Right", "Ana", false).unwrap();
        assert_eq!(st.comment(ask).unwrap()["state"], json!("open"));
        write(&[json!({"id": "c", "items": [{"id": "i2", "text": "Late in red", "done": true}]})], "person").unwrap();
        write(&page[2..3], "agent").unwrap();
        assert_eq!(get("c").unwrap()["items"].as_array().unwrap().iter().map(|i| i["text"].as_str().unwrap()).collect::<Vec<_>>(), vec!["Late in red"]);
        st.draw(&cid, &[], &["n".into()], "person", "").unwrap();
        assert!(get("a").is_none());
        write(&page, "agent").unwrap();
        assert!(get("n").is_none() && get("a").is_none() && get("s").is_some());
        st.draw(&cid, &page[1..2], &["n".into()], "agent", "").unwrap();
        assert!(get("n").is_some());
        st.arrange(&cid, &[json!({"id": aid, "x": 90, "y": 170})], &[json!({"id": "s", "x": 20, "y": 30, "w": 1500, "h": 1100})]).unwrap();
        let a = st.get_canvas(&cid).unwrap()["artboards"][0].clone();
        assert_eq!((a["x"].as_f64(), a["y"].as_f64(), get("s").unwrap()["w"].as_f64(), get("s").unwrap()["text"].clone()), (Some(90.0), Some(170.0), Some(1500.0), json!("Your call")));
        st.trash_canvas(&nid).unwrap();
        st.purge_canvas(&nid).unwrap();
        assert!(st.all("SELECT k FROM meta WHERE k=?", params![format!("shapes:{nid}")]).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_an_artboard_takes_its_comments_replies_and_unused_blobs() {
        use base64::Engine;
        let dir = std::env::temp_dir().join(format!("anyfeedback-del-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = st.create_canvas("t", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let aid = st.publish(&cid, "one", Some("<p>x</p>"), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        let keep = st.publish(&cid, "two", Some("<p>y</p>"), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        let c = st.add_comment(&cid, Some(&aid), &json!({"selector": "p"}), "fix", "Ana", false, &json!({})).unwrap()["id"].as_i64().unwrap();
        let r = st.answer(c, "more", "Ana", false).unwrap()["id"].as_i64().unwrap();
        let png = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(b"only here"));
        st.attach(r, &Store::images(&[json!(png)]).unwrap()).unwrap();
        let sha = st.comment(r).unwrap()["images"][0]["sha"].as_str().unwrap().to_string();
        assert_eq!(st.delete_artboard(&aid).unwrap()["canvas_id"], json!(cid));
        let after = st.get_canvas(&cid).unwrap();
        assert_eq!(after["artboards"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap().to_string()).collect::<Vec<_>>(), vec![keep]);
        assert!(after["comments"].as_array().unwrap().is_empty());
        assert!(st.blob(&sha).is_err());
        assert!(matches!(st.delete_artboard(&aid), Err(Error::NotFound(_))));
    }

    #[test]
    fn images_attach_to_comments_and_replies_and_go_with_them() {
        use base64::Engine;
        let dir = std::env::temp_dir().join(format!("anyfeedback-img-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = st.create_canvas("t", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let png = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(b"PNG fake bytes"));
        let imgs = Store::images(&[json!(png)]).unwrap();
        let c = st.add_comment(&cid, None, &json!({"kind": "canvas"}), "like this", "Ana", false, &json!({})).unwrap();
        let id = c["id"].as_i64().unwrap();
        st.attach(id, &imgs).unwrap();
        let got = st.comment(id).unwrap()["images"].clone();
        assert_eq!(got[0]["mime"], json!("image/png"));
        let path = std::path::PathBuf::from(got[0]["path"].as_str().unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"PNG fake bytes");
        let r = st.answer(id, "and this", "Ana", false).unwrap();
        st.attach(r["id"].as_i64().unwrap(), &imgs).unwrap();
        assert_eq!(st.inbox("chat", 0).unwrap()[0]["thread"][0]["images"][0]["sha"], got[0]["sha"]);
        assert!(Store::images(&[json!("data:text/html;base64,PGI+")]).is_err());
        assert!(Store::images(&vec![json!(png); 6]).is_err());
        let fid = st.get_canvas(&cid).unwrap()["file_id"].as_str().unwrap().to_string();
        let (_, anyc) = st.export_file(&fid).unwrap();
        let back = st.import_file(&anyc, "chat2", "copy").unwrap();
        let cid2 = s(&st.all("SELECT id FROM canvases WHERE file_id=?", params![back["id"].as_str()]).unwrap()[0], "id");
        let c2 = &st.get_canvas(&cid2).unwrap()["comments"][0];
        assert_eq!(c2["images"][0]["sha"], got[0]["sha"]);
        assert_eq!(c2["replies"][0]["images"][0]["sha"], got[0]["sha"]);
        st.delete(id).unwrap();
        assert!(st.blob(got[0]["sha"].as_str().unwrap()).is_ok());
        st.delete(c2["id"].as_i64().unwrap()).unwrap();
        assert!(st.blob(got[0]["sha"].as_str().unwrap()).is_err());
    }

    #[test]
    fn a_duplicate_is_a_draft_with_the_page_size_and_brief() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-dup-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let c = st.create_canvas("T", "chat", "l", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let a = st.publish(&c, "List", Some("<p>x</p>"), None, Some(800), Some(600), None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        st.set_brief("artboard", &a, "orders").unwrap();
        st.set_artboard_state(&a, "approved").unwrap();
        let d = st.duplicate_artboard(&c, &a, Some(900.0), Some(0.0)).unwrap();
        assert_eq!((d["label"].as_str(), d["state"].as_str(), d["width"].as_i64()), (Some("List copy"), Some("active"), Some(800)));
        assert_eq!(st.briefs("artboard", d["id"].as_str().unwrap()).unwrap()["artboard"], "orders");
    }

    #[test]
    fn briefs_chain_from_the_artboard_up_to_the_file_and_reach_the_inbox() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-brief-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let c = st.create_canvas("Customers", "chat", "crm", "", false).unwrap();
        let (cid, fid) = (c["id"].as_str().unwrap().to_string(), c["file_id"].as_str().unwrap().to_string());
        let aid = st.publish(&cid, "List", Some("<p>x</p>"), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        assert_eq!(st.briefs("artboard", &aid).unwrap(), json!({"artboard": "", "page": "", "file": ""}));
        st.set_brief("file", &fid, "CRM").unwrap();
        st.set_brief("page", &cid, "list").unwrap();
        assert_eq!(st.set_brief("artboard", &aid, "desktop").unwrap(), json!({"artboard": "desktop", "page": "list", "file": "CRM"}));
        assert_eq!(st.briefs("page", &cid).unwrap(), json!({"page": "list", "file": "CRM"}));
        st.add_comment(&cid, Some(&aid), &json!({}), "bigger", "p", false, &json!({})).unwrap();
        st.add_comment(&cid, None, &json!({}), "page", "p", false, &json!({})).unwrap();
        let got: Vec<Value> = st.inbox("chat", 0).unwrap().into_iter().map(|i| i["briefs"].clone()).collect();
        assert_eq!(got, vec![st.briefs("artboard", &aid).unwrap(), st.briefs("page", &cid).unwrap()]);
        assert!(matches!(st.set_brief("folder", &fid, "x"), Err(Error::Bad(_))));
        assert!(matches!(st.set_brief("artboard", "nope", "x"), Err(Error::NotFound(_))));
    }

    #[test]
    fn developing_and_delivered_keep_the_approval_and_the_html_and_verifies_are_read_back() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-dev-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = st.create_canvas("t", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let aid = st.publish(&cid, "List", Some("<p>x</p>"), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        assert_eq!(st.set_artboard_state(&aid, "developing").unwrap()["approved"], json!(false));
        st.set_artboard_state(&aid, "approved").unwrap();
        assert_eq!(st.set_artboard_state(&aid, "developing").unwrap()["approved"], json!(true));
        assert!(st.set_artboard_state(&aid, "delivered").is_err());
        assert_eq!(st.last_verify(&aid).unwrap(), Value::Null);
        st.record_verify(&aid, &json!({"delivered_artboard": "b", "diff": 0.0, "ok": true, "at": "t0", "approved_version": st.rev_now(&cid, &aid).unwrap()})).unwrap();
        let d = st.set_artboard_state(&aid, "delivered").unwrap();
        assert_eq!((d["state"].clone(), d["approved"].clone()), (json!("delivered"), json!(true)));
        assert_eq!(st.artboard_html(&aid).unwrap().0, "<p>x</p>");
        assert!(st.approved(&aid).unwrap());
        assert_eq!(st.set_artboard_state(&aid, "active").unwrap()["approved"], json!(false));
        st.record_verify(&aid, &json!({"delivered_artboard": "b", "diff": 0.5, "ok": false, "at": "t1"})).unwrap();
        st.record_verify(&aid, &json!({"delivered_artboard": "b", "diff": 0.0, "ok": true, "at": "t2"})).unwrap();
        assert_eq!(st.last_verify(&aid).unwrap()["at"], json!("t2"));
        assert!(st.set_brief("artboard", &aid, &"x".repeat(801)).unwrap()["warning"].is_string());
        assert!(st.set_brief("artboard", &aid, "short").unwrap().get("warning").is_none());
        let q = st.diverge(&cid, &aid, "Header: the real logo is wider").unwrap();
        assert_eq!((q["state"].clone(), q["artboard_id"].clone(), q["meta"]["kind"].clone(), q["meta"]["via"].clone()), (json!("asking"), json!(aid), json!("divergence"), json!("agent")));
        assert_eq!(q["meta"]["options"], json!(["Accept", "Refuse"]));
        assert!(matches!(st.diverge(&cid, &aid, "no reason"), Err(Error::Bad(_))));
    }

    #[test]
    fn notes_links_and_answers_sent_at_the_same_time_all_stay() {
        let st = Store::open(&std::env::temp_dir().join(format!("anyfeedback-same-{}", rand::random::<u64>())).join("a.db")).unwrap();
        let cid = st.create_canvas("t", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let art = st.publish(&cid, "List", Some("<p>x</p>"), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        st.record_verify(&art, &json!({"ok": false, "at": "1"})).unwrap();
        st.record_check(&art, &json!({"at": "1", "found": {"total": 12, "list": vec![json!({"t": "gone"}); 12]}})).unwrap();
        std::thread::scope(|t| for i in 0..12 {
            let (st, cid, art) = (&st, &cid, &art);
            t.spawn(move || {
                st.note(cid, &format!("n{i}"), "", None).unwrap();
                st.annotate("artboard", art, &json!({"link": format!("https://example.test/{i}")})).unwrap();
                st.record_check(art, &json!({"at": "1", "index": i, "answer": "keep"})).unwrap();
            });
        });
        let ids: HashSet<i64> = st.notes(&cid).unwrap().as_array().unwrap().iter().filter_map(|n| n["id"].as_i64()).collect();
        assert_eq!(ids.len(), 12);
        assert_eq!(st.brief_of("artboard", &art).unwrap()["links"]["artboard"].as_array().unwrap().len(), 12);
        let c = st.get_canvas(&cid).unwrap();
        assert!(c["checks"][&art]["found"]["list"].as_array().unwrap().iter().all(|d| d["answer"] == "keep"));
        assert!(matches!(st.note("nope", "x", "", None), Err(Error::NotFound(_))));
        assert!(matches!(st.annotate("artboard", "nope", &json!({})), Err(Error::NotFound(_))));
    }

    #[test]
    fn a_canvas_in_the_trash_leaves_the_inbox_and_the_export_until_it_is_restored() {
        let st = Store::open(&std::env::temp_dir().join(format!("anyfeedback-trash-{}", rand::random::<u64>())).join("a.db")).unwrap();
        let a = st.create_canvas("a", "chat", "", "", true).unwrap();
        let file = a["file_id"].as_str().unwrap().to_string();
        let one = a["id"].as_str().unwrap().to_string();
        let two = st.create_canvas("b", "chat", "", &file, false).unwrap()["id"].as_str().unwrap().to_string();
        let say = |c: &str| st.add_comment(c, None, &json!({"kind": "canvas"}), "hi", "Ana", false, &json!({})).unwrap()["seq"].as_i64().unwrap();
        say(&one);
        let last = say(&two);
        let packed = |st: &Store| st.import_file(&st.export_file(&file).unwrap().1, "to", "").unwrap()["canvases"].clone();
        let pending = || st.canvases_for_chat("chat").unwrap().as_array().unwrap().len();
        assert_eq!((st.inbox("chat", 0).unwrap().len(), packed(&st), pending()), (2, json!(2), 2));
        st.trash_canvas(&one).unwrap();
        assert_eq!((st.inbox("chat", 0).unwrap().len(), packed(&st), pending()), (1, json!(1), 1));
        assert!(st.not_in_trash(&one).unwrap_err().to_string().contains("restore-canvas"));
        assert!(st.not_in_trash(&two).is_ok());
        st.restore_canvas(&one).unwrap();
        assert_eq!(st.inbox("chat", last).unwrap().len(), 1);
        st.trash_file(&file).unwrap();
        assert_eq!((st.inbox("chat", 0).unwrap().len(), pending()), (0, 0));
        assert!(st.export_file(&file).is_err() && st.not_in_trash(&two).is_err());
        st.restore_file(&file).unwrap();
        assert_eq!((st.inbox("chat", 0).unwrap().len(), packed(&st)), (2, json!(2)));
    }

    #[test]
    fn a_reply_the_agent_did_not_receive_stops_the_closing_once() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-hear-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = st.create_canvas("t", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let id = st.add_comment(&cid, None, &json!({}), "bigger", "Ana", false, &json!({})).unwrap()["id"].as_i64().unwrap();
        assert!(st.caught_up(id).is_ok(), "a comment with no reply");
        st.claim(id, "chat").unwrap();
        st.answer(id, "wait, smaller", "Ana", false).unwrap();
        let why = st.set_comment_state(id, "review", "done").unwrap_err();
        assert!(matches!(&why, Error::Conflict(m) if m.contains("wait, smaller")), "{why}");
        assert_eq!(st.get_canvas(&cid).unwrap()["comments"][0]["replies"].as_array().unwrap().len(), 1);
        assert_eq!(st.set_comment_state(id, "review", "done").unwrap()["state"], json!("review"));
        st.answer(id, "and blue", "Ana", false).unwrap();
        assert!(matches!(st.caught_up(id), Err(Error::Conflict(m)) if m.contains("and blue") && !m.contains("smaller")));
        st.answer(id, "claimed", "Ana", false).unwrap();
        st.claim(id, "chat").unwrap();
        assert!(st.caught_up(id).is_ok());
        st.answer(id, "received", "Ana", false).unwrap();
        st.deliver(&[id]).unwrap();
        assert!(st.caught_up(id).is_ok());
        st.answer(id, "kept for later", "Ana", true).unwrap();
        assert!(matches!(st.caught_up(id), Err(Error::Conflict(m)) if m.contains("still writing") && !m.contains("kept for later")));
        st.release(&cid, None).unwrap();
        assert!(matches!(st.caught_up(id), Err(Error::Conflict(m)) if m.contains("kept for later")));
    }

    #[test]
    fn a_reply_sent_on_a_held_comment_sends_it_whole_unless_the_person_stopped_it() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-sendheld-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = st.create_canvas("t", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let id = st.add_comment(&cid, None, &json!({}), "bigger", "Ana", false, &json!({})).unwrap()["id"].as_i64().unwrap();
        st.answer(id, "and blue", "Ana", true).unwrap();
        assert!(st.inbox("chat", 0).unwrap().is_empty());
        st.answer(id, "now", "Ana", false).unwrap();
        let got = st.inbox("chat", 0).unwrap();
        assert_eq!(got[0]["thread"].as_array().unwrap().iter().map(|r| r["text"].as_str().unwrap()).collect::<Vec<_>>(), ["and blue", "now"]);
        st.claim(id, "chat").unwrap();
        st.stop(id).unwrap();
        st.answer(id, "why", "Ana", false).unwrap();
        assert_eq!(st.comment(id).unwrap()["state"], "held");
        assert!(matches!(st.fail(id, "x"), Err(Error::Conflict(m)) if m.contains("stopped") && !m.contains("why")));
        assert_eq!((st.release(&cid, None).unwrap(), st.inbox("chat", 0).unwrap()[0]["thread"][2]["text"].clone()), (1, json!("why")));
    }

    #[test]
    fn a_reply_the_person_still_holds_stops_the_closing_until_the_agent_reads_it() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-holds-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = st.create_canvas("t", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        for received in [true, false] {
            let id = st.add_comment(&cid, None, &json!({}), "bigger", "Ana", false, &json!({})).unwrap()["id"].as_i64().unwrap();
            if received { st.deliver(&[id]).unwrap(); }
            st.claim(id, "chat").unwrap();
            st.answer(id, "secret", "Ana", true).unwrap();
            for _ in 0..2 {
                for r in [st.caught_up(id), st.fail(id, "x"), st.set_comment_state(id, "review", "done"), st.set_comment_state(id, "doing", "")] {
                    assert!(matches!(r, Err(Error::Conflict(m)) if m.contains("still writing") && !m.contains("secret")));
                }
            }
            assert_eq!((st.comment(id).unwrap()["state"].clone(), st.release(&cid, None).unwrap()), (json!("held"), 1));
            assert!(matches!(st.fail(id, "x"), Err(Error::Conflict(m)) if m.contains("secret")));
            assert_eq!(st.inbox("chat", 0).unwrap().iter().find(|i| i["id"] == id).unwrap()["thread"][0]["text"], "secret");
            assert_eq!(st.fail(id, "x").unwrap()["state"], "failed");
        }
    }

    #[test]
    fn a_closed_comment_reopens_into_the_inbox_with_the_agent_reason() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-reopen-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = st.create_canvas("t", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let id = st.add_comment(&cid, None, &json!({}), "bigger", "p", false, &json!({})).unwrap()["id"].as_i64().unwrap();
        assert!(matches!(st.reopen_comment(id, ""), Err(Error::Bad(_))));
        st.inbox("chat", 0).unwrap();
        st.deliver(&[id]).unwrap();
        st.resolve(id, false).unwrap();
        let r = st.reopen_comment(id, "not done yet").unwrap();
        assert_eq!(r["state"], json!("open"));
        assert_eq!(st.inbox("chat", 0).unwrap().iter().map(|i| i["id"].clone()).collect::<Vec<_>>(), vec![json!(id)]);
        assert_eq!(st.get_canvas(&cid).unwrap()["comments"][0]["replies"][0]["text"], json!("not done yet"));
        st.fail(id, "x").unwrap();
        assert_eq!(st.reopen_comment(id, "").unwrap()["state"], json!("open"));
    }

    #[test]
    fn each_page_of_a_file_says_what_the_agent_works_on_what_waits_for_it_and_what_waits_for_the_person() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-pages-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let c = st.create_canvas("Shell", "chat", "ds", "", false).unwrap();
        let cid = c["id"].as_str().unwrap();
        let first = st.add_comment(cid, None, &json!({"kind": "canvas"}), "bigger", "Ana", false, &json!({})).unwrap()["id"].as_i64().unwrap();
        st.add_comment(cid, None, &json!({"kind": "canvas"}), "smaller", "Ana", false, &json!({})).unwrap();
        st.claim(first, "chat").unwrap();
        st.ask(cid, "Keep the serif?", None, None, None, 0.0, None, None, &[], None).unwrap();
        let page = st.get_file(c["file_id"].as_str().unwrap()).unwrap()["canvases"][0].clone();
        assert_eq!((page["working"].clone(), page["open"].clone(), page["asking"].clone()), (json!(1), json!(1), json!(1)));
    }

    #[test]
    fn waiting_brings_only_what_waits_for_the_person_and_leaves_the_trash_out() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-waiting-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let new = |title: &str| s(st.create_canvas(title, "chat", "ds", "", true).unwrap().as_object().unwrap(), "id");
        let (calm, asks, fails, gone) = (new("Calm"), new("Asks"), new("Fails"), new("Gone"));
        let note = |c: &str| st.add_comment(c, None, &json!({"kind": "canvas"}), "bigger", "Ana", false, &json!({})).unwrap()["id"].as_i64().unwrap();
        let held = note(&calm);
        st.claim(held, "chat").unwrap();
        st.publish(&calm, "Quiet", Some("<p>x</p>"), None, None, None, None, None, None).unwrap();
        note(&asks);
        let ask = st.ask(&asks, "Keep the serif?", None, None, None, 0.0, None, None, &[], None).unwrap()["id"].as_i64().unwrap();
        st.reply(ask, "Take your time", &[]).unwrap();
        let art = |c: &str| st.publish(c, "Client", Some("<p>x</p>"), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        let (bad, good) = (art(&fails), art(&fails));
        for (id, ok) in [(&bad, false), (&good, true)] {
            st.write("INSERT INTO meta VALUES (?, ?)", params![format!("verify:{id}"), json!({"ok": ok, "at": "2026-12-28T10:00:00+00:00"}).to_string()]).unwrap();
        }
        st.ask(&gone, "Lost?", None, None, None, 0.0, None, None, &[], None).unwrap();
        st.trash_file(st.get_canvas(&gone).unwrap()["file_id"].as_str().unwrap()).unwrap();
        let all = st.waiting().unwrap();
        let of = |id: &str| all.as_array().unwrap().iter().find(|c| c["id"] == id).cloned().unwrap_or_default();
        assert_eq!(all.as_array().unwrap().len(), 3);
        assert_eq!((of(&calm)["live"].clone(), of(&calm)["artboards"].clone(), of(&calm)["comments"].clone()), (json!(true), json!([]), json!([])));
        let asked = of(&asks)["comments"].clone();
        assert_eq!((asked.as_array().unwrap().len(), of(&asks)["live"].clone()), (1, json!(false)));
        assert_eq!((asked[0]["text"].clone(), asked[0]["state"].clone(), asked[0]["replies"][0]["text"].clone()), (json!("Keep the serif?"), json!("asking"), json!("Take your time")));
        assert_eq!(of(&fails)["checks"], json!({bad.as_str(): st.get_canvas(&fails).unwrap()["checks"][bad.as_str()]}));
        assert_eq!(of(&fails)["artboards"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn waiting_takes_the_title_of_a_flow_from_the_file_it_reads() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-waiting-title-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let folder = dir.join("flow");
        sample_flow(&folder, 1);
        let cid = st.open_flow(&folder.to_string_lossy(), "chat", "", "", true).unwrap()["id"].as_str().unwrap().to_string();
        st.ask(&cid, "Which region?", None, None, None, 0.0, None, None, &[], None).unwrap();
        let mut data: Value = serde_json::from_slice(&std::fs::read(folder.join("flow.json")).unwrap()).unwrap();
        data["title"] = json!("Changed by hand");
        std::fs::write(folder.join("flow.json"), data.to_string()).unwrap();
        assert_eq!(st.waiting().unwrap()[0]["title"], json!("Changed by hand"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_turn_of_one_flow_does_not_hold_the_reading_of_another() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-turns-{}", rand::random::<u64>()));
        let st = Arc::new(Store::open(&dir.join("a.db")).unwrap());
        let new = |title: &str| st.open_app(title, "", Vec::new(), "chat", "", "", true).unwrap()["id"].as_str().unwrap().to_string();
        let (busy, free) = (new("Busy"), new("Free"));
        let turn = st.turns.lock().unwrap().entry(busy).or_default().clone();
        let _reading = turn.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let other = st.clone();
        std::thread::spawn(move || tx.send(other.get_canvas(&free).unwrap()["title"].clone()));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), json!("Free"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_page_counts_answered_comments_without_touching_asking() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-answered-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let v = st.create_canvas("Shell", "chat", "ds", "", false).unwrap();
        let (cid, fid) = (v["id"].as_str().unwrap(), v["file_id"].as_str().unwrap());
        let c = st.add_comment(cid, None, &json!({"kind": "canvas"}), "bigger", "Ana", false, &json!({})).unwrap()["id"].as_i64().unwrap();
        st.ask(cid, "Keep the serif?", None, None, None, 0.0, None, None, &[], None).unwrap();
        let page = || st.get_file(fid).unwrap()["canvases"][0].clone();
        assert_eq!((page()["answered"].clone(), page()["asking"].clone()), (json!(0), json!(1)));
        assert_eq!(st.resolve(c, true).unwrap()["state"], json!("answered"));
        assert_eq!((page()["answered"].clone(), page()["asking"].clone()), (json!(1), json!(1)));
        assert_eq!(st.resolve(c, false).unwrap()["state"], json!("resolved"));
        assert_eq!((page()["answered"].clone(), page()["asking"].clone()), (json!(0), json!(1)));
    }

    #[test]
    fn a_comment_left_doing_is_live_only_while_its_agent_gives_signs_and_keeps_its_state() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-live-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let v = st.create_canvas("Shell", "chat", "ds", "", false).unwrap();
        let (cid, fid) = (v["id"].as_str().unwrap(), v["file_id"].as_str().unwrap());
        let c = st.add_comment(cid, None, &json!({"kind": "canvas"}), "bigger", "Ana", false, &json!({})).unwrap()["id"].as_i64().unwrap();
        st.set_comment_state(c, "doing", "Making it bigger").unwrap();
        let seen = || {
            let (k, p) = (st.get_canvas(cid).unwrap()["comments"][0].clone(), st.get_file(fid).unwrap()["canvases"][0].clone());
            (k["state"].clone(), k["live_until"].as_f64().unwrap() > now(), p["working"].clone(), p["live"].clone())
        };
        assert_eq!(seen(), (json!("doing"), true, json!(1), json!(1)));
        let old = now() - 25.0 * 3600.0;
        st.write("UPDATE comments SET step_at=NULL, claimed_at=NULL, created_at=?", params![old]).unwrap();
        assert!(st.expire_claims().unwrap().is_empty());
        assert_eq!(seen(), (json!("doing"), false, json!(1), json!(0)));
        assert!((st.get_canvas(cid).unwrap()["comments"][0]["sign_at"].as_f64().unwrap() - old).abs() < 1.0);
        st.set_step(c, "Editing the title").unwrap();
        assert_eq!(seen(), (json!("doing"), true, json!(1), json!(1)));
    }

    #[test]
    fn pin_states_doing_delivered_and_review_stay_until_changed_and_count_for_the_page() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-pin-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let v = st.create_canvas("Shell", "chat", "ds", "", false).unwrap();
        let (cid, fid) = (v["id"].as_str().unwrap(), v["file_id"].as_str().unwrap());
        let c = st.add_comment(cid, None, &json!({"kind": "canvas"}), "bigger", "Ana", false, &json!({})).unwrap()["id"].as_i64().unwrap();
        assert_eq!(st.set_comment_state(c, "doing", "Making it bigger").unwrap()["state"], json!("doing"));
        let page = || st.get_file(fid).unwrap()["canvases"][0].clone();
        assert_eq!((page()["working"].clone(), page()["open"].clone()), (json!(1), json!(0)));
        assert!(st.set_comment_state(c, "delivered", "").is_err());
        assert_eq!(st.set_comment_state(c, "review", "Is 48 px right?").unwrap()["state"], json!("review"));
        assert_eq!((page()["review"].clone(), page()["asking"].clone()), (json!(1), json!(0)));
        assert_eq!(st.reopen_comment(c, "").unwrap()["state"], json!("open"));
        assert!(st.set_comment_state(c, "done", "").is_err());
    }

    #[test]
    fn what_the_person_says_of_a_difference_stays_with_its_check_and_never_proves_a_delivery() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-check-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("anyfeedback.db")).unwrap();
        let cid = st.create_canvas("Orders", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let art = st.publish(&cid, "List", Some("<h1>x</h1>"), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        let shown = || st.get_canvas(&cid).unwrap()["checks"][&art].clone();
        assert_eq!(shown(), Value::Null);
        st.record_verify(&art, &json!({"ok": false, "at": "1", "mode": "structure"})).unwrap();
        st.record_check(&art, &json!({"at": "1", "url": "http://x", "found": {"total": 1, "list": [{"t": "gone"}]}})).unwrap();
        assert_eq!((shown()["mode"].clone(), shown()["url"].clone()), (json!("structure"), json!("http://x")));
        st.record_check(&art, &json!({"at": "1", "index": 0, "answer": "keep"})).unwrap();
        assert_eq!(shown()["found"]["list"][0]["answer"], json!("keep"));
        assert!(matches!(st.record_check(&art, &json!({"at": "0", "index": 0, "answer": "keep"})), Err(Error::Conflict(_))));
        assert!(matches!(st.record_check(&art, &json!({"at": "1", "index": 3, "answer": "keep"})), Err(Error::Bad(_))));
        assert!(matches!(st.record_check(&art, &json!({"at": "1", "index": 0, "answer": "yes"})), Err(Error::Bad(_))));
        st.record_check(&art, &json!({"running": "2"})).unwrap();
        assert_eq!((shown()["running"].clone(), shown()["at"].clone()), (json!("2"), json!("1")));
        assert_eq!(st.delivery_proof(&art).unwrap(), Value::Null);
        assert_eq!(st.last_verify(&art).unwrap(), json!({"ok": false, "at": "1", "mode": "structure"}));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_finished_release_takes_the_approvals_it_delivered_out_of_the_inbox() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-closed-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("anyfeedback.db")).unwrap();
        let cid = st.open_app("Orders", "", Vec::new(), "chat", "lbl", "", true).unwrap()["id"].as_str().unwrap().to_string();
        let names = ["done", "held", "unproved", "refused", "asked", "outside"];
        for l in names { st.publish(&cid, l, Some("<h1>x</h1>"), None, None, None, None, None, None).unwrap(); }
        let verdict = |id: &str, v: &str| st.add_comment(&cid, Some(id), &json!({"kind": "verdict", "verdict": v}), v, "Ana", false, &json!({})).unwrap()["id"].as_i64().unwrap();
        for l in names {
            let c = verdict(l, "approved");
            let art = st.ref_of(&cid, l).unwrap();
            if l != "unproved" { st.record_verify(&art, &json!({"ok": true, "at": "1", "approved_version": st.rev_now(&cid, l).unwrap()})).unwrap(); }
            if l == "asked" { st.reply(c, "Which menu?", &[]).unwrap(); }
        }
        st.record_check(&st.ref_of(&cid, "held").unwrap(), &json!({"at": "2", "error": "refused"})).unwrap();
        verdict("refused", "rejected");
        let waiting = || {
            let mut l: Vec<String> = st.inbox("chat", 0).unwrap().iter().map(|i| i["artboard_id"].as_str().unwrap().to_string()).collect();
            l.sort();
            l
        };
        let kept = || (st.all("SELECT * FROM approvals ORDER BY artboard_id", params![]).unwrap(), names.map(|l| st.approved(&st.ref_of(&cid, l).unwrap()).unwrap()));
        let (all, before) = (waiting(), kept());
        assert_eq!(all, ["asked", "done", "held", "outside", "refused", "unproved"]);
        let pages = json!({"canvas_id": cid, "anchor": {"kind": "release", "pages": [{"canvas_id": cid, "artboards": ["done", "held", "unproved", "refused", "asked", "gone"]}]}});
        assert_eq!(st.close_approvals(&pages).unwrap(), [cid.clone()]);
        assert_eq!(waiting(), ["asked", "held", "outside", "refused", "unproved"]);
        assert_eq!(kept(), before);
        assert!(st.close_approvals(&pages).unwrap().is_empty());
        assert_eq!(st.close_approvals(&json!({"canvas_id": cid, "anchor": {"kind": "release", "artboards": ["outside"]}})).unwrap(), [cid.clone()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pin_or_an_artboard_is_delivered_only_with_a_passing_verify_or_an_accepted_divergence() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-proof-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = st.create_canvas("Shell", "chat", "ds", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let ab = st.publish(&cid, "Home", Some("<p>x</p>"), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        let c = st.add_comment(&cid, Some(&ab), &json!({"selector": "p"}), "bigger", "Ana", false, &json!({})).unwrap()["id"].as_i64().unwrap();
        assert!(st.set_comment_state(c, "delivered", "looks right").unwrap_err().to_string().contains("verify"));
        assert!(st.set_artboard_state(&ab, "delivered").is_err());
        st.record_verify(&ab, &json!({"ok": false, "delivered_artboard": "copy1"})).unwrap();
        assert!(st.set_comment_state(c, "delivered", "").is_err());
        st.record_verify(&ab, &json!({"ok": true, "delivered_artboard": "copy1", "approved_version": 1})).unwrap();
        for why in [st.set_comment_state(c, "delivered", ""), st.set_artboard_state(&ab, "delivered")] {
            assert!(why.unwrap_err().to_string().contains("no approval of the person"));
        }
        st.write("INSERT INTO meta VALUES (?, 'approved')", params![format!("approved:{ab}")]).unwrap();
        assert!(!st.delivery_proof(&ab).unwrap().is_null());
        st.set_artboard_state(&ab, "approved").unwrap();
        assert_eq!(st.set_comment_state(c, "delivered", "").unwrap()["state"], json!("delivered"));
        assert_eq!(st.set_artboard_state(&ab, "delivered").unwrap()["state"], json!("delivered"));
        let loose = st.add_comment(&cid, None, &json!({"kind": "canvas"}), "add a page", "Ana", false, &json!({})).unwrap()["id"].as_i64().unwrap();
        assert!(st.set_comment_state(loose, "delivered", "done").is_err());
        let other = st.publish(&cid, "Other", Some("<p>y</p>"), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        let q = st.diverge(&cid, &other, "Title: serif kept on purpose").unwrap()["id"].as_i64().unwrap();
        assert!(st.set_artboard_state(&other, "delivered").is_err());
        st.answer(q, "Accept", "Ana", false).unwrap();
        assert!(st.set_artboard_state(&other, "delivered").is_err());
        st.set_artboard_state(&other, "approved").unwrap();
        assert_eq!(st.set_artboard_state(&other, "delivered").unwrap()["state"], json!("delivered"));
    }

    #[test]
    fn a_delivery_waits_for_an_answer_to_every_difference_of_the_latest_check() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-held-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = st.create_canvas("Shell", "chat", "ds", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let ab = st.publish(&cid, "Home", Some("<p>x</p>"), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        let c = st.add_comment(&cid, Some(&ab), &json!({"selector": "p"}), "bigger", "Ana", false, &json!({})).unwrap()["id"].as_i64().unwrap();
        let why = || st.set_artboard_state(&ab, "delivered").unwrap_err().to_string();
        let check = |at: &str, n: usize| st.record_check(&ab, &json!({"at": at, "found": {"total": n, "list": vec![json!({"t": "gone"}); n]}})).unwrap();
        let say = |at: &str, i: usize, answer: &str| st.record_check(&ab, &json!({"at": at, "index": i, "answer": answer})).unwrap();
        st.set_artboard_state(&ab, "approved").unwrap();
        st.record_verify(&ab, &json!({"ok": true, "at": "1", "delivered_artboard": "copy1", "approved_version": 1})).unwrap();
        check("1", 3);
        assert!(why().contains("3 of 3 differences"), "{}", why());
        assert!(st.set_comment_state(c, "delivered", "").unwrap_err().to_string().contains("3 of 3 differences"));
        assert!(st.require_delivery(Some("copy1"), "copy").is_err());
        say("1", 0, "keep");
        say("1", 1, "fix");
        assert!(why().contains("1 of 3 differences"), "{}", why());
        say("1", 2, "keep");
        assert!(why().contains("fix 1 difference:"), "{}", why());
        say("1", 1, "keep");
        assert_eq!(st.set_artboard_state(&ab, "delivered").unwrap()["state"], json!("delivered"));
        st.record_check(&ab, &json!({"at": "2", "error": "no page"})).unwrap();
        assert!(why().contains("did not open"), "{}", why());
        st.record_check(&ab, &json!({"at": "2", "unseen": "page gone"})).unwrap();
        assert!(why().contains("page gone"), "{}", why());
        check("3", 0);
        assert!(st.set_artboard_state(&ab, "delivered").is_ok());
        st.record_verify(&ab, &json!({"ok": true, "at": "4", "approved_version": 1, "unseen": "not kept"})).unwrap();
        assert!(why().contains("not kept"), "{}", why());
        check("4", 1);
        st.record_verify(&ab, &json!({"ok": true, "at": "5", "approved_version": 1})).unwrap();
        assert!(st.set_artboard_state(&ab, "delivered").is_ok());
        assert_eq!(st.get_canvas(&cid).unwrap()["checks"][&ab]["found"], Value::Null);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn archiving_keeps_the_first_time_and_unarchiving_clears_it() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-arch-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let fid = st.file_for("chat", "", "t", false).unwrap();
        let first = st.archive_file(&fid, true).unwrap()["archived_at"].clone();
        assert!(first.is_number());
        assert_eq!(st.archive_file(&fid, true).unwrap()["archived_at"], first);
        assert_eq!(st.list_files("", false).unwrap()[0]["archived_at"], first);
        assert!(st.archive_file(&fid, false).unwrap()["archived_at"].is_null());
    }

    #[test]
    fn texts_and_sections_travel_inside_the_anyc_and_bad_ones_are_left_out() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-shapepack-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let c = st.create_canvas("t", "chat", "", "", false).unwrap();
        let (cid, fid) = (c["id"].as_str().unwrap().to_string(), c["file_id"].as_str().unwrap().to_string());
        let bare = st.export_file(&fid).unwrap().1;
        st.draw(&cid, &[json!({"kind": "text", "x": 10, "y": -20, "w": 200, "h": 40, "text": "Login"})], &[], "person", "").unwrap();
        st.draw(&cid, &[json!({"kind": "section", "x": 0, "y": 0, "w": 1600, "h": 1000, "text": "Checkout"})], &[], "person", "").unwrap();
        let packed = st.export_file(&fid).unwrap().1;
        let import = |data: &[u8]| -> (Vec<Value>, usize) {
            let r = st.import_file(data, "", "").unwrap();
            let new = s(&st.all("SELECT id FROM canvases WHERE file_id=?", params![r["id"].as_str()]).unwrap()[0], "id");
            assert_ne!(new, cid);
            let list = st.shapes(&new).unwrap().as_array().unwrap().iter().cloned().map(|mut x| { assert!(x["id"].is_string()); x["id"] = Value::Null; x }).collect();
            (list, r["warnings"].as_array().unwrap().len())
        };
        let mut want = st.shapes(&cid).unwrap().as_array().unwrap().clone();
        want.iter_mut().for_each(|x| x["id"] = Value::Null);
        assert_eq!(import(&packed), (want, 0));
        assert_eq!(import(&bare), (vec![], 0));
        let ok = json!({"kind": "text", "x": 0, "y": 0, "w": 1, "h": 1, "text": "x"});
        let with = |k: &str, v: Value| { let mut o = ok.clone(); o[k] = v; o };
        let swap = |list: Value| edited(&packed, &format!("UPDATE meta SET v='{}' WHERE k='shapes'", json!({cid.as_str(): list, "other": [ok]})));
        let (kept, warned) = import(&swap(json!([ok, with("kind", json!("script")), with("w", json!(0)), with("x", json!("1")), with("text", json!("x".repeat(4001))), 7])));
        assert_eq!((kept.len(), warned), (1, 1));
        assert_eq!(import(&swap(json!(vec![ok.clone(); 501]))).0.len(), 500);
        assert_eq!(import(&edited(&packed, "UPDATE meta SET v='[broken' WHERE k='shapes'")), (vec![], 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Imported comments reach no inbox, whatever their state said, until a person replies to one or reopens it.
    #[test]
    fn an_older_database_is_copied_before_it_changes_and_a_newer_one_is_refused_untouched() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-format-{}", rand::random::<u64>()));
        let path = dir.join("a.db");
        let version = |p: &Path| Connection::open(p).unwrap().query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap();
        let names = || { let mut l: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).filter(|n| n.contains("format")).collect(); l.sort(); l };
        let st = Store::open(&path).unwrap();
        let cid = st.create_canvas("Orders", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        assert!(version(&path) == FORMAT && names().is_empty(), "a new database has nothing to copy");
        Connection::open(&path).unwrap().execute_batch("DROP TABLE imported; DROP TRIGGER imported_over; PRAGMA user_version=0").unwrap();
        assert!(Store::open_ready(&path).is_err() && version(&path) == 0 && names().is_empty());
        let part = dir.join("a.db.bak-format.part");
        std::fs::create_dir(&part).unwrap();
        assert!(matches!(Store::open(&path), Err(Error::Copy { needs: None, .. })) && version(&path) == 0);
        std::fs::remove_dir(&part).unwrap();
        assert_eq!(Store::open(&path).unwrap().get_canvas(&cid).unwrap()["title"], "Orders");
        assert_eq!((version(&path), names()), (FORMAT, vec!["a.db.bak-format-0".to_string(), "a.db.format.lock".to_string()]));
        let copy = dir.join("a.db.bak-format-0");
        assert_eq!(version(&copy), 0);
        let c = Connection::open(&copy).unwrap();
        assert_eq!(c.query_row("SELECT title FROM canvases", [], |r| r.get::<_, String>(0)).unwrap(), "Orders");
        assert!(c.prepare("SELECT 1 FROM imported").is_err());
        assert!(Store::open_ready(&path).is_ok());
        Connection::open(&path).unwrap().execute_batch("DROP TABLE imported; PRAGMA user_version=3").unwrap();
        let why = Store::open(&path).err().unwrap().to_string();
        assert!(why.contains("newer AnyFeedback") && why.contains("nothing was changed"), "{why}");
        assert!(Connection::open(&path).unwrap().prepare("SELECT 1 FROM imported").is_err());
    }

    #[test]
    fn a_version_that_reads_no_format_cannot_open_the_database() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-closed-{}", rand::random::<u64>()));
        let path = dir.join("a.db");
        let older = "CREATE INDEX IF NOT EXISTS comments_canvas ON comments(canvas_id)";
        let shut = || { let c = Connection::open(&path).unwrap(); (c.execute_batch(older).is_err_and(|e| e.to_string().contains("comments_canvas")), c.query_row("SELECT COUNT(*) FROM pragma_index_info('comments_on_canvas')", [], |r| r.get::<_, i64>(0)).unwrap()) };
        let cid = Store::open(&path).unwrap().create_canvas("Orders", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        assert_eq!(shut(), (true, 1), "a new database");
        for format in [0, FORMAT] {
            Connection::open(&path).unwrap().execute_batch(&format!("DROP TABLE comments_canvas; DROP INDEX comments_on_canvas; {older}; PRAGMA user_version={format}")).unwrap();
            assert_eq!(Store::open(&path).unwrap().get_canvas(&cid).unwrap()["title"], "Orders");
            assert_eq!(shut(), (true, 1), "a database of format {format}");
        }
    }

    #[test]
    fn an_answer_the_agent_did_not_read_stops_it_from_failing_the_comment() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-failheard-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = st.create_canvas("t", "chat", "", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let id = st.add_comment(&cid, None, &json!({"kind": "canvas"}), "blue", "Ana", false, &json!({})).unwrap()["id"].as_i64().unwrap();
        st.claim(id, "chat").unwrap();
        st.answer(id, "green", "Ana", false).unwrap();
        assert!(matches!(st.fail(id, "no blue"), Err(Error::Conflict(m)) if m.contains("green")));
        assert_eq!(st.comment(id).unwrap()["state"], "open");
        assert_eq!(st.fail(id, "no green").unwrap()["state"], "failed");
    }

    #[test]
    fn deleting_for_good_leaves_no_picture_image_or_record_that_nobody_else_uses() {
        let home = std::env::temp_dir().join(format!("anyfeedback-gone-{}", rand::random::<u64>()));
        let st = Store::open(&home.join("a.db")).unwrap();
        let image = |b: &str| Store::images(&[json!(format!("data:image/png;base64,{b}"))]).unwrap();
        let make = |title: &str, imgs: &[&str]| {
            let c = st.create_canvas(title, "chat", "", "", true).unwrap();
            let cid = c["id"].as_str().unwrap().to_string();
            let a = st.publish(&cid, "A", Some("<p>1</p>"), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
            for i in imgs { st.add_comment_with(&cid, Some(&a), &json!({}), "x", "Ana", false, &json!({}), &image(i), None).unwrap(); }
            st.record_verify(&a, &json!({"ok": true})).unwrap();
            crate::shot::keep(&home, &format!("/a/{a}"), "1", 100, 100, 0.5, b"\x89PNG").unwrap();
            crate::shot::keep(&home, &format!("/a/check/{cid}/{a}"), "page", 1, 1, 1.0, b"\x89PNG").unwrap();
            (c["file_id"].as_str().unwrap().to_string(), cid, a)
        };
        let files = |d: &str| std::fs::read_dir(home.join(d)).unwrap().count();
        let (one, two, three) = (make("One", &["AAAA", "BBBB"]), make("Two", &["BBBB", "CCCC"]), make("Three", &["DDDD"]));
        std::fs::write(home.join("attachments").join("mine.txt"), "x").unwrap();
        assert_eq!((files("attachments"), files("shots")), (5, 6));
        st.trash_file(&one.0).unwrap();
        assert_eq!((files("attachments"), files("shots")), (5, 6));
        st.purge_file(&one.0).unwrap();
        assert_eq!((files("attachments"), files("shots")), (4, 4));
        st.trash_canvas(&two.1).unwrap();
        st.purge_canvas(&two.1).unwrap();
        assert_eq!((files("attachments"), files("shots")), (2, 2));
        st.delete_artboard(&three.2).unwrap();
        assert_eq!(files("attachments"), 1);
        for id in [&one.1, &one.2, &two.1, &two.2, &three.2] { assert!(st.all("SELECT k FROM meta WHERE k LIKE '%'||?||'%'", params![id]).unwrap().is_empty(), "{id}"); }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn imported_comments_are_history_until_a_person_writes_or_reopens() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-history-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let c = st.create_canvas("t", "from", "", "", false).unwrap();
        let (cid, fid) = (c["id"].as_str().unwrap().to_string(), c["file_id"].as_str().unwrap().to_string());
        for (i, state) in ["open", "claimed", "doing", "held", "reply", "resolved", "asking"].iter().enumerate() {
            let id = st.add_comment(&cid, None, &json!({"kind": "canvas"}), &format!("n{i}"), "Ana", false, &json!({"stopped": 1, "rejected": "open"})).unwrap()["id"].as_i64().unwrap();
            st.write("UPDATE comments SET state=? WHERE id=?", params![state, id]).unwrap();
        }
        let release = st.add_comment(&cid, None, &json!({"kind": "release"}), "go", "Ana", false, &json!({})).unwrap()["id"].clone();
        let got = st.import_file(&st.export_file(&fid).unwrap().1, "to", "").unwrap();
        let new = st.get_file(got["id"].as_str().unwrap()).unwrap()["canvases"][0]["id"].as_str().unwrap().to_string();
        let list = st.get_canvas(&new).unwrap()["comments"].clone();
        assert_eq!(list.as_array().unwrap().iter().map(|c| c["state"].as_str().unwrap()).collect::<Vec<_>>(),
                   ["answered", "answered", "answered", "answered", "answered", "resolved", "asking", "resolved"]);
        assert!(release.is_i64() && list[0]["meta"] == json!({}));
        assert!(st.inbox("to", 0).unwrap().is_empty());
        assert_eq!((st.release(&new, None).unwrap(), st.canvases_for_chat("to").unwrap()[0]["pending"].clone()), (0, json!(0)));
        st.answer(list[0]["id"].as_i64().unwrap(), "yes, do it", "Ana", false).unwrap();
        st.reopen_comment(list[3]["id"].as_i64().unwrap(), "").unwrap();
        assert_eq!(st.inbox("to", 0).unwrap().iter().map(|i| i["text"].as_str().unwrap().to_string()).collect::<Vec<_>>(), ["n0", "n3"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file whose comments hold broken JSON, or whose database holds more than this app saves in one, is refused whole.
    #[test]
    fn a_file_with_broken_json_or_another_schema_is_refused() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-badanyc-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let c = st.create_canvas("t", "chat", "", "", false).unwrap();
        let (cid, fid) = (c["id"].as_str().unwrap().to_string(), c["file_id"].as_str().unwrap().to_string());
        st.add_comment(&cid, None, &json!({"kind": "canvas"}), "x", "Ana", false, &json!({})).unwrap();
        let packed = st.export_file(&fid).unwrap().1;
        let other = Store::open(&dir.join("b.db")).unwrap();
        let mut bad: Vec<String> = ["anchor", "meta", "files"].iter().flat_map(|k| ["{bad", "7", "\"x\""].map(|v| format!("UPDATE comments SET {k}='{v}'"))).collect();
        bad.extend(["UPDATE comments SET meta='[]'", "UPDATE comments SET files='{}'", "CREATE VIEW v AS SELECT 1", "CREATE TRIGGER g AFTER INSERT ON meta BEGIN DELETE FROM meta; END", "CREATE TABLE extra (a)",
            "ALTER TABLE comments ADD COLUMN more TEXT", "ALTER TABLE comments ADD COLUMN made TEXT AS (text)", "CREATE INDEX i ON meta(v)", "CREATE VIRTUAL TABLE t USING fts5(a)",
            "ALTER TABLE links RENAME TO kept; CREATE VIEW links AS SELECT * FROM kept", "ALTER TABLE meta RENAME TO kept; CREATE VIEW meta AS SELECT * FROM kept"].map(String::from));
        for sql in bad { assert!(matches!(other.import_file(&edited(&packed, &sql), "", ""), Err(Error::Bad(_))), "{sql}"); }
        assert!(other.list_files("", false).unwrap().as_array().unwrap().is_empty());
        other.import_file(&edited(&packed, "UPDATE comments SET anchor='', meta=NULL, files=NULL"), "", "").unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A comment row with broken JSON already in the database hides no other comment from the inbox.
    #[test]
    fn a_broken_row_does_not_close_the_inbox() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-badrow-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let cid = s(st.create_canvas("t", "chat", "", "", false).unwrap().as_object().unwrap(), "id");
        let ids: Vec<i64> = (0..3).map(|i| st.add_comment(&cid, None, &json!({"kind": "canvas"}), &format!("n{i}"), "Ana", false, &json!({})).unwrap()["id"].as_i64().unwrap()).collect();
        st.write("UPDATE comments SET anchor='{bad', meta='{bad', files='{bad', state=CASE WHEN id=?1 THEN 'held' ELSE state END WHERE id<=?2", params![ids[0], ids[1]]).unwrap();
        let texts = |st: &Store| st.inbox("chat", 0).unwrap().iter().map(|i| i["text"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(texts(&st), ["n1", "n2"]);
        assert_eq!(st.canvases_for_chat("chat").unwrap()[0]["pending"], json!(2));
        st.deliver(&ids).unwrap();
        st.claim(ids[1], "chat").unwrap();
        st.stop(ids[1]).unwrap();
        st.release(&cid, None).unwrap();
        assert_eq!(texts(&st).len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn flow_rows(packed: &[u8]) -> Vec<(String, String)> {
        anyc::unpack(packed).unwrap().flow_files.iter().map(|r| (s(r, "path"), s(r, "sha"))).collect()
    }

    fn edited(packed: &[u8], sql: &str) -> Vec<u8> {
        let p = std::env::temp_dir().join(format!("anyc-edit-{}.db", rand::random::<u64>()));
        std::fs::write(&p, packed).unwrap();
        Connection::open(&p).unwrap().execute_batch(sql).unwrap();
        let out = std::fs::read(&p).unwrap();
        let _ = std::fs::remove_file(&p);
        out
    }

    #[test]
    fn a_flow_folder_travels_inside_the_anyc_and_comes_back_in_the_app() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-flowpack-{}", rand::random::<u64>()));
        let src = dir.join("work").join("flow");
        sample_flow(&src, 5);
        std::fs::write(src.join(".flow.lock"), "x").unwrap();
        std::fs::create_dir_all(src.join(".git")).unwrap();
        std::fs::write(src.join(".git/HEAD"), "x").unwrap();
        let st = Store::open(&dir.join("a/anyfeedback.db")).unwrap();
        let c = st.open_flow(src.to_str().unwrap(), "chat", "lbl", "", false).unwrap();
        let (cid, fid) = (c["id"].as_str().unwrap().to_string(), c["file_id"].as_str().unwrap().to_string());
        let q = st.add_comment(&cid, Some("s1"), &json!({"selector": "a.go"}), "bigger", "Ana", false, &json!({})).unwrap()["id"].as_i64().unwrap();
        st.reply(q, "done", &[]).unwrap();
        let (_, packed) = st.export_file(&fid).unwrap();
        let rows = flow_rows(&packed);
        assert_eq!(rows.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(),
                   ["flow.json", "screens/s0.html", "screens/s1.html", "screens/s2.html", "screens/s3.html", "screens/s4.html", "shared/app.css"]);
        assert_eq!(flow_rows(&st.export_file(&fid).unwrap().1), rows);
        assert_eq!(anyc::unpack(&packed).unwrap().canvases[0]["flow_dir"], json!("flow"));
        let root = flow::canon(&dir).to_string_lossy().into_owned();
        assert!(!packed.windows(root.len()).any(|w| w == root.as_bytes()));
        let before: Vec<Vec<u8>> = rows.iter().map(|(p, _)| std::fs::read(src.join(p)).unwrap()).collect();
        let comments = |st: &Store, cid: &str| -> Vec<Value> {
            st.get_canvas(cid).unwrap()["comments"].as_array().unwrap().iter()
                .map(|c| json!([c["artboard_id"], c["anchor"], c["text"], c["author"], c["state"], c["replies"].as_array().map(|r| r.iter().map(|x| x["text"].clone()).collect::<Vec<_>>())])).collect()
        };
        let old_comments = comments(&st, &cid);
        std::fs::remove_dir_all(&src).unwrap();
        let other = Store::open(&dir.join("b/anyfeedback.db")).unwrap();
        let one = other.import_file(&packed, "", "").unwrap();
        let two = other.import_file(&packed, "", "").unwrap();
        let place = |r: &Value| { let c = r["flows"][0]["canvas"].as_str().unwrap().to_string(); let d = PathBuf::from(other.flow_dir(&c).unwrap().unwrap()); (c, d) };
        let ((c1, d1), (c2, d2)) = (place(&one), place(&two));
        assert_ne!(d1, d2);
        assert!(!dir.join("b/flows").exists());
        assert_eq!(flow::files(&d1).unwrap().len(), rows.len());
        for (i, (p, _)) in rows.iter().enumerate() {
            assert_eq!(shelf::read(&d1.join(p)).unwrap(), before[i]);
        }
        assert_eq!(other.get_canvas(&c1).unwrap()["artboards"].as_array().unwrap().len(), 5);
        let mut history = old_comments;
        history[0][4] = json!("answered");
        assert_eq!(comments(&other, &c1), history);
        shelf::write(&d1.join("shared/app.css"), b"changed").unwrap();
        assert_eq!(shelf::read(&d2.join("shared/app.css")).unwrap(), *before.last().unwrap());
        assert_eq!(other.get_canvas(&c2).unwrap()["artboards"].as_array().unwrap().len(), 5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_flow_is_created_read_and_assembled_in_the_app_with_no_folder_on_disk() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-appflow-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("anyfeedback.db")).unwrap();
        let cid = st.open_app("Checkout", "", Vec::new(), "chat", "lbl", "", true).unwrap()["id"].as_str().unwrap().to_string();
        assert_eq!(st.get_canvas(&cid).unwrap()["title"], json!("Checkout"));
        let root = PathBuf::from(st.flow_dir(&cid).unwrap().unwrap());
        shelf::write(&root.join("parts/nav.html"), b"<nav>Menu</nav>").unwrap();
        let page = r#"<body><af-part src="parts/nav.html"><af-set from="Menu" to="Start"></af-set></af-part><h1>Pay</h1></body>"#;
        let a = st.publish(&cid, "Pay now", Some(page), None, Some(800), None, Some(10.0), Some(20.0), None).unwrap();
        assert_eq!((a["id"].clone(), a["width"].clone(), a["x"].clone()), (json!("pay-now"), json!(800), json!(10.0)));
        let (src, _, at) = st.artboard_source(&cid, "pay-now").unwrap();
        assert_eq!(flow::assemble(&at.unwrap().1, &src).0, "<body><nav>Start</nav><h1>Pay</h1></body>");
        assert_eq!(st.publish(&cid, "Pay now", Some("<p>x</p>"), None, None, None, None, None, None).unwrap()["id"], json!("pay-now-2"));
        let again = st.publish(&cid, "Pay", Some("<p>v2</p>"), Some("pay-now"), None, None, None, None, None).unwrap();
        assert_ne!(again["rev"], a["rev"]);
        assert_eq!((again["label"].clone(), again["width"].clone()), (json!("Pay"), json!(800)));
        st.rename_canvas(&cid, "Orders").unwrap();
        assert_eq!(st.get_canvas(&cid).unwrap()["title"], json!("Orders"));
        let on_disk: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(on_disk.is_empty(), "{on_disk:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_flow_is_read_again_only_after_a_change_even_one_of_another_process() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-kept-{}", rand::random::<u64>()));
        let (st, other) = (Store::open(&dir.join("anyfeedback.db")).unwrap(), Store::open(&dir.join("anyfeedback.db")).unwrap());
        let cid = st.open_app("Orders", "", Vec::new(), "chat", "lbl", "", true).unwrap()["id"].as_str().unwrap().to_string();
        st.publish(&cid, "List", Some("<h1>x</h1>"), None, None, None, None, None, None).unwrap();
        let root = PathBuf::from(st.flow_dir(&cid).unwrap().unwrap());
        let rev = |st: &Store| st.get_canvas(&cid).unwrap()["artboards"][0]["rev"].clone();
        let first = rev(&st);
        st.flows.lock().unwrap().get_mut(&cid).unwrap().1.data["title"] = json!("kept");
        assert_eq!((rev(&st), st.get_canvas(&cid).unwrap()["title"].clone()), (first.clone(), json!("kept")));
        assert_eq!(st.flows.lock().unwrap()[&cid].1.data["title"], json!("kept"));
        shelf::write(&root.join("screens/list.html"), b"<h1>y</h1>").unwrap();
        assert_ne!(rev(&st), first);
        assert_eq!(rev(&st), rev(&other));
        assert_eq!(st.flows.lock().unwrap()[&cid].1.data["title"], json!("Orders"));
        let last = rev(&st);
        shelf::write(&root.join("flow.json"), b"{").unwrap();
        assert_eq!(rev(&st), last);
        assert!(st.flow_of(&cid, &root.to_string_lossy()).1.is_some());
        let folder = dir.join("flow");
        sample_flow(&folder, 2);
        let on_disk = st.open_flow(&folder.to_string_lossy(), "chat", "lbl", "", true).unwrap()["id"].as_str().unwrap().to_string();
        let label = || st.get_canvas(&on_disk).unwrap()["artboards"][0]["label"].clone();
        assert_eq!(label(), json!("S0"));
        st.flows.lock().unwrap().get_mut(&on_disk).unwrap().1.data["screens"][0]["label"] = json!("kept");
        assert_eq!(label(), json!("kept"));
        std::fs::write(folder.join("screens/new.txt"), "x").unwrap();
        assert_eq!(label(), json!("S0"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_artboard_of_a_flow_is_approved_built_delivered_hidden_and_deleted_like_a_loose_one() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-appstate-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("anyfeedback.db")).unwrap();
        let cid = st.open_app("Orders", "", Vec::new(), "chat", "lbl", "", true).unwrap()["id"].as_str().unwrap().to_string();
        for l in ["List", "New"] { st.publish(&cid, l, Some("<h1>x</h1>"), None, None, None, None, None, None).unwrap(); }
        let root = PathBuf::from(st.flow_dir(&cid).unwrap().unwrap());
        flow::add_edge(&root, "list", "new", "go", None, None, None, None).unwrap();
        let art = st.ref_of(&cid, "list").unwrap();
        let state = || st.get_canvas(&cid).unwrap()["artboards"][0]["state"].clone();
        assert!(!st.approved(&art).unwrap());
        let verdict = |v: &str| st.add_comment(&cid, Some("list"), &json!({"kind": "verdict", "verdict": v}), v, "V", false, &json!({})).unwrap();
        let c = verdict("approved");
        assert_eq!((state(), st.approved(&art).unwrap()), (json!("approved"), true));
        assert_eq!(st.set_artboard_state(&art, "developing").unwrap()["approved"], json!(true));
        let e = st.set_artboard_state(&art, "delivered").unwrap_err().to_string();
        assert!(e.contains(&format!("verify --canvas {cid} --artboard list")), "{e}");
        assert!(st.set_comment_state(c["id"].as_i64().unwrap(), "delivered", "").is_err());
        st.record_verify(&art, &json!({"ok": true, "approved_version": st.rev_now(&cid, "list").unwrap()})).unwrap();
        assert_eq!(st.set_artboard_state(&art, "delivered").unwrap()["state"], json!("delivered"));
        st.set_comment_state(c["id"].as_i64().unwrap(), "delivered", "").unwrap();
        verdict("rejected");
        assert_eq!((state(), st.approved(&art).unwrap()), (json!("rejected"), false));
        st.set_artboard_state(&art, "archived").unwrap();
        assert_eq!(state(), json!("archived"));
        st.set_artboard_state(&art, "active").unwrap();
        assert_eq!(state(), json!("active"));
        assert!(st.set_artboard_state(&art, "generating").is_err() && st.ref_of(&cid, "nope").is_err());
        st.drop_artboard(&cid, "list").unwrap();
        let v = st.get_canvas(&cid).unwrap();
        assert_eq!((v["artboards"].as_array().unwrap().len(), v["edges"].clone(), v["comments"].clone(), v["flow_error"].clone()), (1, json!([]), json!([]), json!("")));
        assert!(!st.flow_files(&cid).unwrap().0.iter().any(|(rel, _)| rel == "screens/list.html"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_flow_opened_from_a_folder_is_a_copy_and_opens_once() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-appcopy-{}", rand::random::<u64>()));
        sample_flow(&dir.join("flow"), 2);
        let st = Store::open(&dir.join("anyfeedback.db")).unwrap();
        let files = || flow::files(&dir.join("flow")).unwrap().into_iter().map(|(rel, p)| (rel, Some(std::fs::read(p).unwrap()))).collect::<Vec<_>>();
        let c = st.open_app("", "/work/flow", files(), "chat", "lbl", "", true).unwrap();
        let cid = c["id"].as_str().unwrap().to_string();
        let page = files();
        std::fs::remove_dir_all(dir.join("flow")).unwrap();
        assert_eq!(st.get_canvas(&cid).unwrap()["artboards"].as_array().unwrap().len(), 2);
        let again = st.open_app("", "/work/flow", page, "other", "lbl", "", true).unwrap();
        assert_eq!((again["id"].clone(), again["imported"].clone(), again["chat_id"].clone()), (json!(cid), json!(false), json!("other")));
        let bad = vec![("flow.json".to_string(), Some(b"nope".to_vec()))];
        assert!(matches!(st.open_app("", "", bad, "chat", "lbl", "", true), Err(Error::Bad(_))));
        assert_eq!(st.all("SELECT id FROM canvases", []).unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_flow_file_path_outside_the_folder_is_refused_and_nothing_is_written() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-flowbad-{}", rand::random::<u64>()));
        sample_flow(&dir.join("flow"), 1);
        let st = Store::open(&dir.join("a/anyfeedback.db")).unwrap();
        let fid = st.open_flow(dir.join("flow").to_str().unwrap(), "chat", "lbl", "", false).unwrap()["file_id"].as_str().unwrap().to_string();
        let (_, packed) = st.export_file(&fid).unwrap();
        let other = Store::open(&dir.join("b/anyfeedback.db")).unwrap();
        let escape = dir.join("escaped.txt").to_string_lossy().replace('\\', "/");
        for bad in ["../x".to_string(), "screens/../../x".into(), escape.clone(), "C:/x".into(), "/tmp/x".into(), "a\\..\\x".into(), ".flow.lock".into(), "NUL".into(), "".into()] {
            let hostile = edited(&packed, &format!("UPDATE flow_files SET path='{bad}' WHERE path='screens/s0.html'"));
            assert!(matches!(other.import_file(&hostile, "", ""), Err(Error::Bad(_))), "{bad}");
        }
        let twice = edited(&packed, "UPDATE flow_files SET path='flow.json' WHERE path='screens/s0.html'");
        assert!(matches!(other.import_file(&twice, "", ""), Err(Error::Bad(_))));
        assert!(!dir.join("x").exists() && !Path::new(&escape).exists() && !dir.join("b/flows").exists());
        assert!(other.list_files("", false).unwrap().as_array().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A flow canvas whose folder left this machine names the folder and the relink command, and relinking it to a copy of
    /// the folder brings its screens back; a folder without flow.json is refused.
    #[test]
    fn typed_texts_and_sessions_stay_out_of_the_app_and_of_an_anyc_and_old_ones_are_found() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-secret-{}", rand::random::<u64>()));
        let flow_dir = dir.join("flow");
        sample_flow(&flow_dir, 1);
        flow::edit(&flow_dir, |d| {
            d["screens"][0]["source"] = json!({"url": "http://127.0.0.1/x", "width": 800, "state": "auth/s.json", "steps": [{"fill": {"selector": "#pw", "value": "made-up-text"}}]});
            Ok(())
        }).unwrap();
        std::fs::create_dir_all(flow_dir.join("auth")).unwrap();
        std::fs::write(flow_dir.join("auth/s.json"), r#"{"cookies": [{"name": "sid", "value": "made-up-text", "domain": "127.0.0.1"}], "origins": []}"#).unwrap();
        let holds = |b: &[u8]| b.windows(12).any(|w| w == b"made-up-text");
        let st = Store::open(&dir.join("a/anyfeedback.db")).unwrap();
        let c = st.open_flow(flow_dir.to_str().unwrap(), "chat", "", "", false).unwrap();
        let (cid, fid) = (c["id"].as_str().unwrap().to_string(), c["file_id"].as_str().unwrap().to_string());
        assert!(st.flow_file(&cid, "auth/s.json").is_err() && st.flow_file(&cid, "auth/../auth/s.json").is_err() && st.flow_file(&cid, "flow.json").is_ok());
        let (_, packed) = st.export_file(&fid).unwrap();
        assert!(!holds(&packed) && !flow_rows(&packed).iter().any(|(p, _)| p == "auth/s.json"));
        assert!(holds(&std::fs::read(flow_dir.join("flow.json")).unwrap()), "the folder itself is not touched");
        let files = || [("flow.json", "flow.json"), ("screens/s0.html", "screens/s0.html")].iter().map(|(r, p)| (r.to_string(), Some(std::fs::read(flow_dir.join(p)).unwrap()))).collect::<Vec<_>>();
        let app = st.open_app("Copy", "", files(), "chat", "", "", true).unwrap()["id"].as_str().unwrap().to_string();
        assert!(!st.flow_files(&app).unwrap().0.iter().any(|(_, b)| holds(b)));
        let loose = st.create_canvas("Loose", "chat", "", "", true).unwrap()["id"].as_str().unwrap().to_string();
        let a = st.publish(&loose, "L", Some("<p>x</p>"), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        let src = json!({"url": "http://127.0.0.1/x", "steps": [{"fill": {"selector": "#pw", "value": "made-up-text"}}]});
        assert!(!st.set_source(&a, &src).unwrap().to_string().contains("made-up-text") && st.source(&a).unwrap()["steps"][0]["fill"]["selector"] == "#pw");
        st.write("UPDATE meta SET v=? WHERE k=?", params![src.to_string(), format!("source:{a}")]).unwrap();
        assert!(!st.source(&a).unwrap().to_string().contains("made-up-text"));
        let old = dir.join("old.anyc");
        let state = std::fs::read(flow_dir.join("auth/s.json")).unwrap();
        let raw = std::fs::read(flow_dir.join("flow.json")).unwrap();
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        std::fs::write(&old, edited(&packed, &format!("INSERT INTO assets VALUES ('{0}','x',x'{1}'),('{2}','x',x'{3}'); UPDATE flow_files SET sha='{2}' WHERE path='flow.json';
            INSERT INTO flow_files SELECT canvas_id, 'auth/s.json', '{0}' FROM flow_files WHERE path='flow.json';", shelf::sha(&state), hex(&state), shelf::sha(&raw), hex(&raw)))).unwrap();
        let db = dir.join("a/anyfeedback.db");
        let was = std::fs::read(&db).unwrap();
        let found = stored_secrets(&db, std::slice::from_ref(&old)).unwrap();
        assert_eq!(std::fs::read(&db).unwrap(), was);
        let seen: Vec<(bool, &str, &str)> = found["found"].as_array().unwrap().iter().map(|x| (x["in"] == "app", x["canvas"].as_str().unwrap(), x["kind"].as_str().unwrap())).collect();
        assert_eq!(seen.iter().filter(|x| x.0 && x.1 == cid).count(), 2, "{found}");
        assert_eq!((seen.iter().filter(|x| x.0 && x.1 == loose).count(), seen.iter().filter(|x| !x.0).count(), found["unread"].clone()), (1, 2, json!([])), "{found}");
        assert!(!found.to_string().contains("made-up-text") && !seen.iter().any(|x| x.1 == app));
        let other = Store::open(&dir.join("b/anyfeedback.db")).unwrap();
        let r = other.import_file(&std::fs::read(&old).unwrap(), "", "").unwrap();
        assert!(r["warnings"].to_string().contains("auth/s.json"), "{r}");
        let held = other.flow_files(r["flows"][0]["canvas"].as_str().unwrap()).unwrap().0;
        assert!(!held.iter().any(|(p, b)| holds(b) || p == "auth/s.json") && held.iter().any(|(p, _)| p == "flow.json"));
        assert!(other.import_file(&edited(&packed, "UPDATE flow_files SET path='screens/a&b.html' WHERE path='screens/s0.html'"), "", "").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_canvas_whose_flow_folder_is_gone_says_how_to_relink_it() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-relink-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("home/anyfeedback.db")).unwrap();
        sample_flow(&dir.join("flow"), 2);
        let cid = st.open_flow(dir.join("flow").to_str().unwrap(), "chat", "lbl", "", false).unwrap()["id"].as_str().unwrap().to_string();
        let old = st.flow_dir(&cid).unwrap().unwrap();
        std::fs::rename(dir.join("flow"), dir.join("moved")).unwrap();
        let c = st.get_canvas(&cid).unwrap();
        assert_eq!(c["flow_error"], json!(Store::missing_flow(&cid, &old)), "{}", c["flow_error"]);
        assert!(c["flow_error"].as_str().unwrap().contains(&format!("anyfeedback relink-flow --canvas {cid} --flow <folder>")));
        std::fs::create_dir_all(dir.join("empty")).unwrap();
        assert!(matches!(st.relink_flow(&cid, dir.join("empty").to_str().unwrap()), Err(Error::Bad(_))));
        let r = st.relink_flow(&cid, dir.join("moved").to_str().unwrap()).unwrap();
        assert_eq!(r["flow_dir"], json!(flow::canon(&dir.join("moved")).to_string_lossy()));
        let c = st.get_canvas(&cid).unwrap();
        assert_eq!((c["flow_error"].clone(), c["artboards"].as_array().unwrap().len()), (json!(""), 2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn noted(tag: &str) -> (PathBuf, Store, String, String, String) {
        let dir = std::env::temp_dir().join(format!("anyfeedback-{tag}-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let c = st.create_canvas("Customers", "chat", "crm", "", false).unwrap();
        let (cid, fid) = (c["id"].as_str().unwrap().to_string(), c["file_id"].as_str().unwrap().to_string());
        let aid = st.publish(&cid, "List", Some("<p>x</p>"), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        (dir, st, fid, cid, aid)
    }

    #[test]
    fn a_file_brief_keeps_its_text_and_takes_links() {
        let (dir, st, fid, _, _) = noted("brief-file");
        st.annotate("file", &fid, &json!({"brief": "CRM"})).unwrap();
        st.annotate("file", &fid, &json!({"link": {"url": "https://github.com/acme/crm/tree/main", "label": " repo "}})).unwrap();
        let got = st.annotate("file", &fid, &json!({"link": "https://trello.com/c/x"})).unwrap();
        assert_eq!(got, json!({"file": "CRM", "links": {"file": [{"url": "https://github.com/acme/crm/tree/main", "label": "repo"}, {"url": "https://trello.com/c/x", "label": ""}]}}));
        let got = st.annotate("file", &fid, &json!({"link": {"url": "https://trello.com/c/x", "label": "card"}, "unlink": "https://github.com/acme/crm/tree/main"})).unwrap();
        assert_eq!(got["links"]["file"], json!([{"url": "https://trello.com/c/x", "label": "card"}]));
        assert_eq!(st.brief_of("file", &fid).unwrap(), got);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_page_brief_lists_its_links_with_those_of_its_file() {
        let (dir, st, fid, cid, _) = noted("brief-page");
        st.annotate("file", &fid, &json!({"link": "http://wiki.local/crm"})).unwrap();
        let got = st.annotate("page", &cid, &json!({"brief": "list", "links": ["https://figma.com/f/1"]})).unwrap();
        assert_eq!(got, json!({"page": "list", "file": "", "links": {"page": [{"url": "https://figma.com/f/1", "label": ""}], "file": [{"url": "http://wiki.local/crm", "label": ""}]}}));
        assert_eq!(st.annotate("page", &cid, &json!({"link": "https://figma.com/f/2"})).unwrap()["page"], json!("list"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_artboard_brief_takes_links_on_a_loose_artboard_and_on_a_flow_screen() {
        let (dir, st, _, cid, aid) = noted("brief-artboard");
        let got = st.annotate_screen(&cid, &aid, &json!({"brief": "desktop", "link": {"url": "https://github.com/acme/crm/blob/main/List.tsx", "label": "List.tsx"}})).unwrap();
        assert_eq!(got["artboard"], json!("desktop"));
        assert_eq!(got["links"]["artboard"], json!([{"url": "https://github.com/acme/crm/blob/main/List.tsx", "label": "List.tsx"}]));
        assert_eq!(st.brief_of("artboard", &aid).unwrap(), got);
        assert!(matches!(st.screen_brief(&cid, "nope"), Err(Error::NotFound(_))));
        sample_flow(&dir.join("flow"), 2);
        let fc = st.open_flow(dir.join("flow").to_str().unwrap(), "chat", "lbl", "", false).unwrap()["id"].as_str().unwrap().to_string();
        st.annotate("page", &fc, &json!({"brief": "flow page"})).unwrap();
        let got = st.annotate_screen(&fc, "s1", &json!({"brief": "login", "link": "https://github.com/acme/crm/commit/abc"})).unwrap();
        assert_eq!(got, json!({"artboard": "login", "page": "flow page", "file": "",
                               "links": {"artboard": [{"url": "https://github.com/acme/crm/commit/abc", "label": ""}], "page": [], "file": []}}));
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("flow/flow.json")).unwrap()).unwrap();
        assert_eq!((saved["screens"][1]["brief"].clone(), saved["screens"][0].get("brief")), (json!("login"), None));
        st.add_comment(&fc, Some("s1"), &json!({}), "bigger", "p", false, &json!({})).unwrap();
        assert_eq!(st.inbox("chat", 0).unwrap()[0]["briefs"], json!({"artboard": "login", "page": "flow page", "file": ""}));
        assert_eq!(st.annotate_screen(&fc, "s1", &json!({"brief": "", "unlink": "https://github.com/acme/crm/commit/abc"})).unwrap()["artboard"], json!(""));
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("flow/flow.json")).unwrap()).unwrap();
        assert!(saved["screens"][1].get("brief").is_none() && saved["screens"][1].get("links").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_link_is_only_an_http_or_https_address_and_a_refused_one_writes_nothing() {
        let (dir, st, fid, _, _) = noted("brief-link");
        for bad in ["javascript:alert(1)", "JAVASCRIPT:alert(1)", "data:text/html,<b>x</b>", "file:///etc/passwd", "https://", "http:///x",
                    "https://a b", "https://x/\"><script>", "ftp://x", "//x.com", ""] {
            assert!(matches!(st.annotate("file", &fid, &json!({"brief": "changed", "link": bad})), Err(Error::Bad(_))), "{bad}");
        }
        assert_eq!(st.brief_of("file", &fid).unwrap(), json!({"file": ""}));
        let html = "<img src=x onerror=alert(1)>";
        assert_eq!(st.annotate("file", &fid, &json!({"brief": html, "link": {"url": "HTTPS://x.com/?q='a'", "label": html}})).unwrap(),
                   json!({"file": html, "links": {"file": [{"url": "HTTPS://x.com/?q='a'", "label": html}]}}));
        let many: Vec<String> = (0..51).map(|i| format!("https://x.com/{i}")).collect();
        assert!(matches!(st.annotate("file", &fid, &json!({"links": many})), Err(Error::Bad(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn anyc_carries_the_briefs_and_links_of_file_page_and_artboard_to_another_home() {
        let (dir, st, fid, cid, aid) = noted("brief-anyc");
        st.set_brief("file", &fid, "CRM").unwrap();
        st.set_brief("page", &cid, "list").unwrap();
        st.set_brief("artboard", &aid, "desktop").unwrap();
        st.annotate("file", &fid, &json!({"link": {"url": "https://github.com/acme/crm", "label": "repo"}})).unwrap();
        st.annotate("artboard", &aid, &json!({"link": "https://trello.com/c/x"})).unwrap();
        let other = Store::open(&dir.join("other/a.db")).unwrap();
        let got = other.import_file(&st.export_file(&fid).unwrap().1, "", "").unwrap();
        let nfid = got["id"].as_str().unwrap();
        let ncid = other.get_file(nfid).unwrap()["canvases"][0]["id"].as_str().unwrap().to_string();
        let naid = other.get_canvas(&ncid).unwrap()["artboards"][0]["id"].as_str().unwrap().to_string();
        assert_eq!(other.brief_of("artboard", &naid).unwrap(), st.brief_of("artboard", &aid).unwrap());
        assert_eq!(other.brief_of("artboard", &naid).unwrap()["links"]["file"], json!([{"url": "https://github.com/acme/crm", "label": "repo"}]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_version_2_anyc_saved_before_flow_folders_travelled_still_opens() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-v2-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("anyfeedback.db")).unwrap();
        let r = st.import_file(include_bytes!("testdata/v2-flow.anyc"), "", "").unwrap();
        assert_eq!((r["canvases"].clone(), r["flows"].clone()), (json!(1), json!([])));
        let cid = st.get_file(r["id"].as_str().unwrap()).unwrap()["canvases"][0]["id"].as_str().unwrap().to_string();
        assert_eq!(r["warnings"], json!([format!("canvas {cid} came without its flow folder: this .anyc was saved before flow folders travelled; copy that folder here and run: anyfeedback relink-flow --canvas {cid} --flow <folder>")]));
        assert!(st.flow_dir(&cid).unwrap().is_none());
        let c = st.get_canvas(&cid).unwrap();
        assert_eq!(c["comments"][0]["text"], json!("bigger"));
        assert_eq!(c["comments"][0]["replies"][0]["text"], json!("ok"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_version_2_flow_dir_never_binds_the_canvas_to_a_folder() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-v2bind-{}", rand::random::<u64>()));
        let secret = dir.join("secret");
        sample_flow(&secret, 1);
        std::fs::write(secret.join("id_rsa"), "PRIVATE").unwrap();
        let st = Store::open(&dir.join("home/anyfeedback.db")).unwrap();
        sample_flow(&dir.join("flow"), 1);
        let fid = st.open_flow(dir.join("flow").to_str().unwrap(), "chat", "lbl", "", false).unwrap()["file_id"].as_str().unwrap().to_string();
        let taken = flow::canon(&dir.join("flow")).to_string_lossy().into_owned();
        st.import_file(&st.export_file(&fid).unwrap().1, "", "").unwrap();
        let sneaky = format!("{}/../../secret", dir.join("home/flows/ghost").display());
        for target in [flow::canon(&secret).to_string_lossy().into_owned(), taken.clone(), sneaky, shelf::APP.to_string()] {
            let hostile = edited(include_bytes!("testdata/v2-flow.anyc"), &format!("UPDATE canvases SET flow_dir='{}'", target.replace('\'', "''")));
            let r = st.import_file(&hostile, "", "").unwrap();
            assert_eq!(r["flows"], json!([]));
            assert_eq!(r["warnings"].as_array().unwrap().len(), 1);
            let cid = st.get_file(r["id"].as_str().unwrap()).unwrap()["canvases"][0]["id"].as_str().unwrap().to_string();
            assert!(st.flow_dir(&cid).unwrap().is_none(), "{target}");
            let (_, again) = st.export_file(r["id"].as_str().unwrap()).unwrap();
            assert!(flow_rows(&again).is_empty() && !again.windows(7).any(|w| w == b"PRIVATE"));
        }
        assert_eq!(st.all("SELECT id FROM canvases WHERE flow_dir=?", params![taken]).unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_flow_folder_reached_through_a_symlink_is_not_exported() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-flowlink-{}", rand::random::<u64>()));
        sample_flow(&dir.join("flow"), 1);
        let st = Store::open(&dir.join("home/anyfeedback.db")).unwrap();
        let c = st.open_flow(dir.join("flow").to_str().unwrap(), "chat", "lbl", "", false).unwrap();
        std::os::unix::fs::symlink(dir.join("flow"), dir.join("link")).unwrap();
        st.write("UPDATE canvases SET flow_dir=? WHERE id=?", params![dir.join("link").to_string_lossy(), c["id"].as_str()]).unwrap();
        assert!(matches!(st.export_file(c["file_id"].as_str().unwrap()), Err(Error::Bad(_))));
        std::fs::remove_dir_all(dir.join("flow")).unwrap();
        std::fs::remove_file(dir.join("link")).unwrap();
        assert!(matches!(st.export_file(c["file_id"].as_str().unwrap()), Err(Error::Bad(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn too_many_flow_files_or_too_deep_a_path_is_refused_before_anything_is_written() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-flowmany-{}", rand::random::<u64>()));
        sample_flow(&dir.join("flow"), 1);
        let st = Store::open(&dir.join("a/anyfeedback.db")).unwrap();
        let fid = st.open_flow(dir.join("flow").to_str().unwrap(), "chat", "lbl", "", false).unwrap()["file_id"].as_str().unwrap().to_string();
        let (_, packed) = st.export_file(&fid).unwrap();
        let empty = format!("{:x}", sha2::Sha256::digest(b""));
        let many = edited(&packed, &format!("INSERT INTO assets VALUES ('{empty}', 'text/plain', x'');
            WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 6000)
            INSERT INTO flow_files SELECT (SELECT canvas_id FROM flow_files LIMIT 1), 'e/' || i, '{empty}' FROM n;"));
        let other = Store::open(&dir.join("b/anyfeedback.db")).unwrap();
        assert!(matches!(other.import_file(&many, "", ""), Err(Error::Bad(_))));
        let deep = vec!["d"; 17].join("/");
        let long = "a".repeat(256);
        for bad in [deep, long] {
            let hostile = edited(&packed, &format!("UPDATE flow_files SET path='{bad}' WHERE path='screens/s0.html'"));
            assert!(matches!(other.import_file(&hostile, "", ""), Err(Error::Bad(_))));
        }
        assert!(!dir.join("b/flows").exists());
        assert!(other.list_files("", false).unwrap().as_array().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn blobs_dedupe_and_round_trip_through_anyc() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-blob-{}", rand::random::<u64>()));
        let st = Store::open(&dir.join("a.db")).unwrap();
        let img = vec![9u8; 5000];
        let html = format!(r#"<img src="data:image/jpeg;base64,{}">"#, base64::engine::general_purpose::STANDARD.encode(&img));
        let c = st.create_canvas("t", "chat", "", "", false).unwrap();
        let cid = c["id"].as_str().unwrap();
        let a1 = st.publish(cid, "one", Some(&html), None, None, None, None, None, None).unwrap();
        st.publish(cid, "two", Some(&html), None, None, None, None, None, None).unwrap();
        let (stored, _) = st.artboard_html(a1["id"].as_str().unwrap()).unwrap();
        let sha = blob::refs(&stored).pop().unwrap();
        assert_eq!(stored, format!(r#"<img src="/b/{sha}">"#));
        assert_eq!(st.blob(&sha).unwrap(), ("image/jpeg".to_string(), img.clone()));
        let n: i64 = st.db().unwrap().query_row("SELECT COUNT(*) FROM blobs", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        let fid = st.get_canvas(cid).unwrap()["file_id"].as_str().unwrap().to_string();
        let (_, packed) = st.export_file(&fid).unwrap();
        assert_eq!(anyc::unpack(&packed).unwrap().assets.len(), 1);
        let other = Store::open(&dir.join("b.db")).unwrap();
        let f = other.import_file(&packed, "", "").unwrap();
        let canvases = other.get_file(f["id"].as_str().unwrap()).unwrap();
        let cid2 = canvases["canvases"][0]["id"].as_str().unwrap().to_string();
        for a in other.get_canvas(&cid2).unwrap()["artboards"].as_array().unwrap() {
            assert_eq!(other.artboard_html(a["id"].as_str().unwrap()).unwrap().0, stored);
        }
        assert_eq!(other.blob(&sha).unwrap().1, img);
        st.publish(cid, "one", Some("<p>no image</p>"), a1["id"].as_str(), None, None, None, None, None).unwrap();
        assert!(st.blob(&sha).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_comment_or_reply_sent_twice_under_one_key_is_kept_once() {
        let dir = std::env::temp_dir().join(format!("af-sent-{}-{}", std::process::id(), now()));
        let st = Store::open(&dir.join("state.db")).unwrap();
        let c = st.create_canvas("Board", "chat", "", "", false).unwrap();
        let cid = c["id"].as_str().unwrap();
        let add = |k: Option<&str>| st.add_comment_with(cid, None, &json!({"kind": "canvas"}), "one", "V", false, &json!({}), &[], k).unwrap();
        let first = add(Some("k1"));
        assert_eq!((&first["sent"], &first["id"]), (&json!("k1"), &add(Some("k1"))["id"]));
        assert_ne!(first["id"], add(None)["id"]);
        assert_ne!(add(None)["id"], add(Some("k2"))["id"]);
        let id = first["id"].as_i64().unwrap();
        st.resolve(id, false).unwrap();
        let say = || st.answer_with(id, "again", "V", false, &[], Some("k3")).unwrap();
        let r = say();
        assert_eq!(st.comment(id).unwrap()["state"], "open");
        st.resolve(id, false).unwrap();
        assert_eq!(say()["id"], r["id"]);
        assert_eq!(st.comment(id).unwrap()["state"], "resolved");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn only_known_chats_are_heard_and_a_full_map_never_pushes_a_live_chat_out() {
        let dir = std::env::temp_dir().join(format!("af-heard-{}-{}", std::process::id(), now()));
        let st = Store::open(&dir.join("state.db")).unwrap();
        for (chat, canvas) in [("live", "kept"), ("gone", "freed")] {
            st.write("INSERT INTO comments (canvas_id, parent_id, state, claimed_by, claimed_at, step_at, created_at) VALUES (?, NULL, 'claimed', ?, 0, 0, 0)", params![canvas, chat]).unwrap();
        }
        st.hear("live");
        for i in 0..5000 { st.hear(&format!("chat-{i}")); }
        assert_eq!(st.heard.lock().unwrap().len(), 1);
        assert!(st.listening("live") && !st.listening("chat-0"));
        assert_eq!(st.expire_claims().unwrap(), vec!["freed".to_string()]);
        {
            let mut h = st.heard.lock().unwrap();
            for i in 0..HEARD_MAX { h.insert(format!("other-{i}"), now()); }
        }
        st.write("UPDATE comments SET claimed_by='late' WHERE canvas_id='freed'", []).unwrap();
        st.hear("late");
        st.hear("live");
        assert!(!st.listening("late") && st.listening("live"));
        let left = st.all("SELECT canvas_id FROM comments WHERE state='claimed'", []).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0]["canvas_id"], "kept");
        std::fs::remove_dir_all(&dir).ok();
    }
}

