use crate::{Error, Result};
use rusqlite::types::{Value as Sql, ValueRef};
use rusqlite::{params_from_iter, Connection, Row};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

pub const APP_ID: i64 = 0x414E5943;
pub const VERSION: i64 = 3;
pub const MAX_ANYC: usize = 1024 * 1024 * 1024;
const SCHEMA: &str = "
CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT);
CREATE TABLE canvases (id TEXT PRIMARY KEY, title TEXT, chat_label TEXT, created_at REAL, flow_dir TEXT, next_number INTEGER);
CREATE TABLE blobs (sha TEXT PRIMARY KEY, data BLOB);
CREATE TABLE assets (sha TEXT PRIMARY KEY, mime TEXT, data BLOB);
CREATE TABLE artboards (id TEXT PRIMARY KEY, canvas_id TEXT, label TEXT, state TEXT, rev INTEGER, width INTEGER, height INTEGER,
  pos INTEGER, x REAL, y REAL, updated_at REAL, view_h REAL, html_sha TEXT);
CREATE TABLE links (canvas_id TEXT, key TEXT, artboard_id TEXT, selector TEXT);
CREATE TABLE comments (id INTEGER PRIMARY KEY, canvas_id TEXT, artboard_id TEXT, parent_id INTEGER, number INTEGER, anchor TEXT,
  text TEXT, author TEXT, files TEXT, state TEXT, reason TEXT, created_at REAL, meta TEXT);
CREATE TABLE flow_files (canvas_id TEXT, path TEXT, sha TEXT);
";
pub const CANVASES: [&str; 6] = ["id", "title", "chat_label", "created_at", "flow_dir", "next_number"];
pub const ARTBOARDS: [&str; 12] = ["id", "canvas_id", "label", "state", "rev", "width", "height", "pos", "x", "y", "updated_at", "view_h"];
pub const FLOW_FILES: [&str; 3] = ["canvas_id", "path", "sha"];
pub const LINKS: [&str; 4] = ["canvas_id", "key", "artboard_id", "selector"];
pub const COMMENTS: [&str; 13] = ["id", "canvas_id", "artboard_id", "parent_id", "number", "anchor", "text", "author", "files", "state", "reason",
    "created_at", "meta"];

const TABLES: [(&str, &[&str]); 8] = [("meta", &["k", "v"]), ("canvases", &CANVASES), ("blobs", &["sha", "data"]), ("assets", &["sha", "mime", "data"]),
    ("artboards", &["id", "canvas_id", "label", "state", "rev", "width", "height", "pos", "x", "y", "updated_at", "view_h", "html_sha"]),
    ("links", &LINKS), ("comments", &COMMENTS), ("flow_files", &FLOW_FILES)];

pub type Rows = Vec<Map<String, Value>>;

pub struct Unpacked {
    pub version: i64,
    pub meta: Map<String, Value>,
    pub canvases: Rows,
    pub artboards: Rows,
    pub links: Rows,
    pub comments: Rows,
    pub assets: Vec<crate::blob::Blob>,
    pub flow_files: Rows,
}

/// Return the JSON value of the SQL value `v`: null, integer, real, text, or a blob decoded as UTF-8 text.
pub fn json_of(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::from(i),
        ValueRef::Real(f) => serde_json::Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null),
        ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
    }
}

/// Return the SQL value of the JSON value `v`: null, integer, real or text; booleans become 0 or 1 and lists and objects their
/// JSON text.
pub fn sql_of(v: &Value) -> Sql {
    match v {
        Value::Null => Sql::Null,
        Value::Bool(b) => Sql::Integer(*b as i64),
        Value::Number(n) => n.as_i64().map(Sql::Integer).unwrap_or_else(|| Sql::Real(n.as_f64().unwrap_or(0.0))),
        Value::String(s) => Sql::Text(s.clone()),
        other => Sql::Text(other.to_string()),
    }
}

/// Return the row `r` as a JSON object keyed by its column names.
pub fn row_map(r: &Row<'_>) -> rusqlite::Result<Map<String, Value>> {
    let mut m = Map::new();
    for (i, name) in r.as_ref().column_names().iter().enumerate() {
        m.insert(name.to_string(), json_of(r.get_ref(i)?));
    }
    Ok(m)
}

/// Return a fresh path in the temporary folder for a scratch database.
fn scratch() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("anyc-{}-{}.db", std::process::id(), rand::random::<u64>()))
}

/// Return the bytes of an .anyc file: an SQLite database marked with application_id APP_ID ("ANYC") and user_version VERSION
/// holding `meta` as key/value text, the rows of `canvases`, `artboards`, `links` and `comments` (each object carrying the keys
/// of its column list), for each artboard its `html` stored once per distinct content in `blobs` by SHA-256, and `assets`, the
/// embedded files those HTML texts name as `/b/<sha>`, in `assets`, and `flow_files`, the files of each canvas's flow folder as
/// {canvas_id, path, sha} rows whose bytes are the asset of that sha. An asset is stored once per sha, the first given winning.
pub fn pack(meta: &Map<String, Value>, canvases: &Rows, artboards: &Rows, links: &Rows, comments: &Rows, assets: &[crate::blob::Blob],
            flow_files: &Rows) -> Result<Vec<u8>> {
    let path = scratch();
    let out = (|| -> Result<Vec<u8>> {
        let db = Connection::open(&path)?;
        db.execute_batch(&format!("PRAGMA journal_mode=OFF; PRAGMA application_id={APP_ID}; PRAGMA user_version={VERSION}; BEGIN;{SCHEMA}"))?;
        for (k, v) in meta {
            let text = v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
            db.execute("INSERT INTO meta VALUES (?,?)", (k, text))?;
        }
        let put = |table: &str, cols: &[&str], rows: &Rows| -> Result<()> {
            let sql = format!("INSERT INTO {table} ({}) VALUES ({})", cols.join(","), vec!["?"; cols.len()].join(","));
            for r in rows {
                db.execute(&sql, params_from_iter(cols.iter().map(|c| sql_of(r.get(*c).unwrap_or(&Value::Null)))))?;
            }
            Ok(())
        };
        put("canvases", &CANVASES, canvases)?;
        put("links", &LINKS, links)?;
        put("comments", &COMMENTS, comments)?;
        put("flow_files", &FLOW_FILES, flow_files)?;
        let sql = format!("INSERT INTO artboards ({}, html_sha) VALUES ({})", ARTBOARDS.join(","), vec!["?"; ARTBOARDS.len() + 1].join(","));
        for a in artboards {
            let data = a.get("html").and_then(Value::as_str).unwrap_or("").as_bytes().to_vec();
            let sha = format!("{:x}", Sha256::digest(&data));
            db.execute("INSERT OR IGNORE INTO blobs VALUES (?,?)", (&sha, &data))?;
            let mut vals: Vec<Sql> = ARTBOARDS.iter().map(|c| sql_of(a.get(*c).unwrap_or(&Value::Null))).collect();
            vals.push(Sql::Text(sha));
            db.execute(&sql, params_from_iter(vals))?;
        }
        for b in assets {
            db.execute("INSERT OR IGNORE INTO assets VALUES (?,?,?)", (&b.sha, &b.mime, &b.data))?;
        }
        db.execute_batch("COMMIT")?;
        db.close().map_err(|(_, e)| e)?;
        Ok(std::fs::read(&path)?)
    })();
    let _ = std::fs::remove_file(&path);
    out
}

/// Fail with `Bad` unless `db` holds only what `pack` writes: plain tables named in `TABLES` with no column besides theirs, and the
/// indexes SQLite makes for their keys; a view, trigger, virtual table, generated column or any other object is refused.
fn check_schema(db: &Connection) -> Result<()> {
    let bad = |e: rusqlite::Error| Error::Bad(format!("not an .anyc file: {e}"));
    let refuse = |name: &str| Error::Bad(format!("the .anyc file holds something this app never saves in one: {name:?}"));
    let mut st = db.prepare("SELECT type, name, COALESCE(sql, '') FROM sqlite_master").map_err(bad)?;
    let all = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))).map_err(bad)?.collect::<rusqlite::Result<Vec<_>>>().map_err(bad)?;
    for (kind, name, sql) in &all {
        if kind == "index" && sql.is_empty() { continue; }
        let Some((_, cols)) = TABLES.iter().find(|(t, _)| kind == "table" && t == name).filter(|_| !sql.to_lowercase().starts_with("create virtual")) else { return Err(refuse(name)) };
        let mut st = db.prepare("SELECT name, hidden FROM pragma_table_xinfo(?)").map_err(bad)?;
        let has = st.query_map([name], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).map_err(bad)?.collect::<rusqlite::Result<Vec<_>>>().map_err(bad)?;
        if let Some((c, _)) = has.iter().find(|(c, hidden)| *hidden != 0 || !cols.contains(&c.as_str())) { return Err(refuse(&format!("{name}.{c}"))); }
    }
    Ok(())
}

/// Read the bytes of an .anyc file and return its parts: `meta` as text values, the other tables as lists of objects with the
/// keys of their column lists, each artboard with its `html` text and a null `view_h` when the file does not say it, comments in id order, artboards in `pos` order and the
/// embedded files of `assets` (none in a version 1 file), the `flow_files` rows in rowid order (none before version 3) and the
/// file's `version`. Fail with `Bad` when `data` is larger than MAX_ANYC, does not start with the SQLite header or is not a
/// readable SQLite database, lacks the application_id APP_ID, has a user_version outside 1 to VERSION or a schema refused by
/// `check_schema`.
pub fn unpack(data: &[u8]) -> Result<Unpacked> {
    if data.len() > MAX_ANYC {
        return Err(Error::Bad("file larger than 1 GB".into()));
    }
    if data.len() < 100 || !data.starts_with(b"SQLite format 3\0") {
        return Err(Error::Bad("not an .anyc file".into()));
    }
    let path = scratch();
    std::fs::write(&path, data)?;
    let out = (|| -> Result<Unpacked> {
        let db = Connection::open(&path).map_err(|e| Error::Bad(format!("not an .anyc file: {e}")))?;
        let head = |p: &str| db.query_row(&format!("PRAGMA {p}"), [], |r| r.get::<_, i64>(0)).map_err(|e| Error::Bad(format!("not an .anyc file: {e}")));
        let (app, ver) = (head("application_id")?, head("user_version")?);
        if app != APP_ID {
            return Err(Error::Bad("not an .anyc file".into()));
        }
        if !(1..=VERSION).contains(&ver) {
            return Err(Error::Bad(format!(".anyc version {ver} is not supported (expected {VERSION})")));
        }
        check_schema(&db)?;
        let all = |sql: &str| -> Result<Rows> {
            let mut st = db.prepare(sql).map_err(|e| Error::Bad(format!("not an .anyc file: {e}")))?;
            let rows = st.query_map([], row_map)?.collect::<rusqlite::Result<Rows>>()?;
            Ok(rows)
        };
        let mut meta = Map::new();
        for r in all("SELECT k, v FROM meta")? {
            if let (Some(Value::String(k)), Some(v)) = (r.get("k"), r.get("v")) { meta.insert(k.clone(), v.clone()); }
        }
        let canvases = all(&format!("SELECT {} FROM canvases ORDER BY rowid", CANVASES.join(",")))?;
        let links = all(&format!("SELECT {} FROM links ORDER BY rowid", LINKS.join(",")))?;
        let comments = all(&format!("SELECT {} FROM comments ORDER BY id", COMMENTS.join(",")))?;
        let has = !all("SELECT 1 FROM pragma_table_info('artboards') WHERE name='view_h'")?.is_empty();
        let cols: Vec<String> = ARTBOARDS.iter().map(|c| if *c == "view_h" && !has { "NULL AS view_h".into() } else { format!("a.{c}") }).collect();
        let artboards = all(&format!("SELECT {}, b.data AS html FROM artboards a LEFT JOIN blobs b ON b.sha=a.html_sha ORDER BY a.pos, a.rowid", cols.join(",")))?
            .into_iter().map(|mut a| { if a["html"].is_null() { a.insert("html".into(), Value::String(String::new())); } a }).collect();
        let assets = if ver == 1 { Vec::new() } else {
            let mut st = db.prepare("SELECT sha, mime, data FROM assets ORDER BY rowid").map_err(|e| Error::Bad(format!("not an .anyc file: {e}")))?;
            let rows = st.query_map([], |r| Ok(crate::blob::Blob { sha: r.get(0)?, mime: r.get(1)?, data: r.get(2)? }))?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        let flow_files = if ver < 3 { Vec::new() } else { all(&format!("SELECT {} FROM flow_files ORDER BY rowid", FLOW_FILES.join(",")))? };
        Ok(Unpacked { version: ver, meta, canvases, artboards, links, comments, assets, flow_files })
    })();
    let _ = std::fs::remove_file(&path);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_file_shared_by_two_canvases_is_stored_once() {
        let sha = format!("{:x}", Sha256::digest(b"a{}"));
        let css = || crate::blob::Blob { sha: sha.clone(), mime: "text/css".into(), data: b"a{}".to_vec() };
        let row = |c: &str| json!({"canvas_id": c, "path": "shared/app.css", "sha": sha}).as_object().unwrap().clone();
        let canvases = vec![json!({"id": "c1"}).as_object().unwrap().clone(), json!({"id": "c2"}).as_object().unwrap().clone()];
        let data = pack(&Map::new(), &canvases, &vec![], &vec![], &vec![], &[css(), css()], &vec![row("c1"), row("c2")]).unwrap();
        let back = unpack(&data).unwrap();
        assert_eq!((back.version, back.assets.len(), back.flow_files.len()), (VERSION, 1, 2));
        assert_eq!(back.assets[0].data, b"a{}");
        assert_eq!(back.flow_files[1], row("c2"));
    }
}
