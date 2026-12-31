use crate::{Error, Result};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use sha2::{Digest, Sha256};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const APP: &str = "app:";
pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS flow_files (canvas_id TEXT NOT NULL, path TEXT NOT NULL, sha TEXT NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (canvas_id, path));
CREATE INDEX IF NOT EXISTS flow_files_sha ON flow_files(sha);
CREATE TABLE IF NOT EXISTS flow_data (sha TEXT PRIMARY KEY, data BLOB NOT NULL, size INTEGER); CREATE TABLE IF NOT EXISTS bases (sha BLOB PRIMARY KEY, canvas TEXT NOT NULL, data BLOB NOT NULL);
CREATE TRIGGER IF NOT EXISTS flow_files_go AFTER DELETE ON canvases BEGIN
  DELETE FROM flow_files WHERE canvas_id=OLD.id;
  DELETE FROM flow_data WHERE sha NOT IN (SELECT sha FROM flow_files);
END;
";

pub type Change = (String, Option<Vec<u8>>);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stat {
    pub len: u64,
    pub ns: u128,
}

/// Return the root of the flow of canvas `canvas` kept in the database `db`: the path `db`/`canvas`, which exists on no disk.
/// The functions of this module, and those of `crate::flow` that touch files only through it, take such a path like a folder.
pub fn root(db: &Path, canvas: &str) -> PathBuf {
    db.join(canvas)
}

/// Return (database, canvas id, path inside the flow with / separators) when `p` lies at or under the root of a flow kept in a
/// database (see `root`), and None for a path on disk.
pub fn place(p: &Path) -> Option<(PathBuf, String, String)> {
    for db in p.ancestors().skip(1) {
        if !db.extension().is_some_and(|x| x == "db") || !db.is_file() { continue; }
        let names: Vec<String> = p.strip_prefix(db).ok()?.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let (cid, rel) = names.split_first()?;
        return Some((db.to_path_buf(), cid.clone(), rel.join("/")));
    }
    None
}

/// Return `p` with its `.` and `..` names worked out from its text alone.
pub fn tidy(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => { out.pop(); }
            c => out.push(c),
        }
    }
    out
}

struct Idle(Mutex<Vec<(PathBuf, Connection)>>);

impl Idle {
    /// Return what `f` answers with the latest connection to the database `db`, or with a new one that waits up to 10 s for a
    /// lock when all are in use, and keep it for the next call of any thread, with what it has in its cache. The last 4 used are kept.
    fn with<T>(&self, db: &Path, f: impl FnOnce(&mut Connection) -> rusqlite::Result<T>) -> rusqlite::Result<T> {
        let list = || self.0.lock().unwrap_or_else(|e| e.into_inner());
        let kept = { let mut l = list(); l.iter().rposition(|(p, _)| p == db).map(|n| l.remove(n).1) };
        let mut c = match kept {
            Some(c) => c,
            None => {
                let c = Connection::open(db)?;
                c.busy_timeout(Duration::from_secs(10))?;
                c.execute_batch("PRAGMA synchronous=NORMAL")?;
                c
            }
        };
        let out = f(&mut c);
        let mut l = list();
        l.push((db.to_path_buf(), c));
        let old = if l.len() > 4 { Some(l.remove(0)) } else { None };
        drop(l);
        drop(old);
        out
    }
}

/// Return what `f` answers with a connection to the database `db`, one of those the process keeps (see `Idle::with`).
fn with<T>(db: &Path, f: impl FnOnce(&mut Connection) -> rusqlite::Result<T>) -> rusqlite::Result<T> {
    static IDLE: Idle = Idle(Mutex::new(Vec::new()));
    IDLE.with(db, f)
}

/// Return `e` as an I/O error with its message.
fn io(e: rusqlite::Error) -> std::io::Error {
    std::io::Error::other(e.to_string())
}

/// Return the bytes of the file a row of `flow_data` holds: its `data`, decompressed when the row has a `size`, which a database
/// of an earlier format has no column for.
pub fn data(c: &Connection, r: &rusqlite::Row) -> rusqlite::Result<Vec<u8>> {
    let kept: Vec<u8> = r.get("data")?;
    if r.get::<_, Option<i64>>("size").ok().flatten().is_none() { return Ok(kept); }
    crate::squeeze::unpack(c, &kept)
}

/// Return the bytes of the file `p`, from its database or from disk; fail with `ErrorKind::NotFound` when there is none.
pub fn read(p: &Path) -> std::io::Result<Vec<u8>> {
    let Some((db, cid, rel)) = place(p) else { return std::fs::read(p) };
    let found: Option<Vec<u8>> = with(&db, |c| {
        c.query_row("SELECT d.* FROM flow_files f JOIN flow_data d ON d.sha=f.sha WHERE f.canvas_id=? AND f.path=?", params![cid, rel], |r| data(c, r)).optional()
    }).map_err(io)?;
    found.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, format!("{rel} is not in the flow")))
}

/// Return the text of the file `p` (see `read`); fail also when it is not UTF-8.
pub fn text(p: &Path) -> std::io::Result<String> {
    String::from_utf8(read(p)?).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// Return the size in bytes of the file `p` and the time of its last change in nanoseconds since the epoch, or None when it is
/// not a file.
pub fn stat(p: &Path) -> Option<Stat> {
    let Some((db, cid, rel)) = place(p) else {
        let m = std::fs::metadata(p).ok().filter(|m| m.is_file())?;
        return Some(Stat { len: m.len(), ns: m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos()) });
    };
    with(&db, |c| c.query_row("SELECT COALESCE(d.size, length(d.data)), f.at FROM flow_files f JOIN flow_data d ON d.sha=f.sha WHERE f.canvas_id=? AND f.path=?",
                              params![cid, rel], |r| Ok(size(r.get(0)?, r.get(1)?)))).ok()
}

/// Return the `Stat` of a file of `len` bytes last changed at `ms` milliseconds since the epoch.
fn size(len: i64, ms: i64) -> Stat {
    Stat { len: len.max(0) as u64, ns: ms.max(0) as u128 * 1_000_000 }
}

/// Return every file under `root` with its size and time (see `stat`), walking sub-folders on disk without following symbolic
/// links; fail with the first folder that cannot be read, or when the database cannot.
pub fn list(root: &Path) -> std::io::Result<Vec<(PathBuf, Stat)>> {
    if let Some((db, cid, rel)) = place(root) {
        let base = db.join(&cid);
        let rows: Vec<(String, Stat)> = with(&db, |c| {
            let mut st = c.prepare("SELECT f.path, COALESCE(d.size, length(d.data)), f.at FROM flow_files f JOIN flow_data d ON d.sha=f.sha WHERE f.canvas_id=? ORDER BY f.path")?;
            let rows = st.query_map(params![cid], |r| Ok((r.get(0)?, size(r.get(1)?, r.get(2)?))))?.collect();
            rows
        }).map_err(io)?;
        let under = if rel.is_empty() { String::new() } else { format!("{rel}/") };
        return Ok(rows.into_iter().filter(|(p, _)| p.starts_with(&under)).map(|(p, s)| (p.split('/').fold(base.clone(), |d, n| d.join(n)), s)).collect());
    }
    let mut out = Vec::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d)? {
            let e = e?;
            let t = e.file_type()?;
            if t.is_dir() {
                todo.push(e.path());
            } else if t.is_file() {
                let p = e.path();
                let s = stat(&p).unwrap_or(Stat { len: 0, ns: 0 });
                out.push((p, s));
            }
        }
    }
    Ok(out)
}

/// Return the SHA-256 of each file of the flow at `root` by its path inside the flow, or None for a folder on disk and when the
/// database cannot be read.
pub fn shas(root: &Path) -> Option<std::collections::BTreeMap<String, String>> {
    let (db, cid, _) = place(root)?;
    with(&db, |c| {
        let mut st = c.prepare("SELECT path, sha FROM flow_files WHERE canvas_id=?")?;
        let rows = st.query_map(params![cid], |r| Ok((r.get(0)?, r.get(1)?)))?.collect();
        rows
    }).ok()
}

/// Return the SHA-256 of `data` as lowercase hex.
pub fn sha(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

/// Write the files `changes` ((path inside the flow, its bytes, or None to delete it)) of canvas `cid` through `db`, which holds
/// a transaction. A file written with the bytes it already has keeps its time; every other one gets a time in milliseconds
/// later than that of any file of the canvas, so each version of a page has its own time. Bytes no file names any more are
/// deleted.
pub fn put(db: &Connection, cid: &str, changes: &[Change]) -> rusqlite::Result<()> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let last: i64 = db.query_row("SELECT COALESCE(MAX(at), 0) FROM flow_files WHERE canvas_id=?", params![cid], |r| r.get(0))?;
    let at = now.max(last + 1);
    for (rel, body) in changes {
        let old: Option<String> = db.query_row("SELECT sha FROM flow_files WHERE canvas_id=? AND path=?", params![cid, rel], |r| r.get(0)).optional()?;
        match body {
            Some(b) => {
                let new = sha(b);
                if old.as_ref() == Some(&new) { continue; }
                if db.query_row("SELECT 1 FROM flow_data WHERE sha=?", params![new], |_| Ok(())).optional()?.is_none() {
                    let z = crate::squeeze::pack(db, cid, b)?;
                    db.execute("INSERT INTO flow_data (sha, data, size) VALUES (?,?,?)", params![new, z.as_deref().unwrap_or(b), z.as_ref().map(|_| b.len() as i64)])?;
                }
                db.execute("INSERT INTO flow_files (canvas_id, path, sha, at) VALUES (?,?,?,?) \
                            ON CONFLICT (canvas_id, path) DO UPDATE SET sha=excluded.sha, at=excluded.at", params![cid, rel, new, at])?;
            }
            None => { db.execute("DELETE FROM flow_files WHERE canvas_id=? AND path=?", params![cid, rel])?; }
        }
        if let Some(o) = old { db.execute("DELETE FROM flow_data WHERE sha=?1 AND NOT EXISTS (SELECT 1 FROM flow_files WHERE sha=?1)", params![o])?; }
    }
    Ok(())
}

/// Write the files `changes` ((path inside the flow with / separators, its bytes, or None to delete it)) of the flow at `root`:
/// in one transaction for a flow kept in a database (see `put`), and one after the other on disk, each through a staged file
/// renamed over it (see `crate::images::put`), creating its folder.
pub fn write_all(root: &Path, changes: &[Change]) -> Result<()> {
    if let Some((db, cid, _)) = place(root) {
        return Ok(with(&db, |c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            put(&tx, &cid, changes)?;
            tx.commit()
        })?);
    }
    for (rel, body) in changes {
        let p = root.join(rel);
        match body {
            Some(b) => {
                if let Some(d) = p.parent() { std::fs::create_dir_all(d)?; }
                crate::images::put(&p, b)?;
            }
            None => std::fs::remove_file(&p).map_err(Error::from)?,
        }
    }
    Ok(())
}

/// Write `body` to the file `p`, in its database or on disk (see `write_all`).
pub fn write(p: &Path, body: &[u8]) -> Result<()> {
    match place(p) {
        Some((db, cid, rel)) => write_all(&root(&db, &cid), &[(rel, Some(body.to_vec()))]),
        None => crate::images::put(p, body),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threads_that_come_and_go_share_one_connection() {
        let db = std::env::temp_dir().join(format!("anyfeedback-idle-{}.db", rand::random::<u64>()));
        let idle = Idle(Mutex::new(Vec::new()));
        idle.with(&db, |c| c.execute_batch("CREATE TEMP TABLE mine (n)")).unwrap();
        for _ in 0..3 {
            std::thread::scope(|s| { s.spawn(|| idle.with(&db, |c| c.execute("INSERT INTO temp.mine VALUES (1)", [])).unwrap()); });
        }
        assert_eq!(idle.with(&db, |c| c.query_row("SELECT COUNT(*) FROM temp.mine", [], |r| r.get::<_, i64>(0))).unwrap(), 3);
        for n in 0..6 { idle.with(&db.with_extension(n.to_string()), |_| Ok(())).unwrap(); }
        assert_eq!(idle.0.lock().unwrap().len(), 4);
    }

    /// Return a new database holding only the tables of the flows and the canvases c1 and c2.
    fn db() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("anyfeedback-shelf-{:016x}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.db");
        Connection::open(&p).unwrap().execute_batch(&format!("CREATE TABLE canvases (id TEXT); INSERT INTO canvases VALUES ('c1'), ('c2'); {SCHEMA}")).unwrap();
        p
    }

    #[test]
    fn a_file_kept_in_the_database_reads_back_and_its_time_only_grows() {
        let db = db();
        let (a, b) = (root(&db, "c1"), root(&db, "c2"));
        let x = a.join("screens").join("x.html");
        write(&x, b"one").unwrap();
        write(&b.join("shared").join("same.html"), b"one").unwrap();
        let t = stat(&x).unwrap();
        assert_eq!((text(&x).unwrap().as_str(), t.len), ("one", 3));
        write(&x, b"one").unwrap();
        assert_eq!(stat(&x).unwrap().ns, t.ns);
        write(&x, b"two").unwrap();
        assert!(stat(&x).unwrap().ns / 1_000_000 > t.ns / 1_000_000);
        assert_eq!(text(&b.join("shared").join("same.html")).unwrap(), "one");
        assert_eq!(list(&a).unwrap().into_iter().map(|(p, _)| p).collect::<Vec<_>>(), [x]);
        assert_eq!(read(&a.join("nope")).unwrap_err().kind(), std::io::ErrorKind::NotFound);
        let c = Connection::open(&db).unwrap();
        c.execute("DELETE FROM canvases WHERE id='c2'", []).unwrap();
        let left: (i64, i64) = c.query_row("SELECT (SELECT COUNT(*) FROM flow_files), (SELECT COUNT(*) FROM flow_data)", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(left, (1, 1));
    }

    #[test]
    fn a_path_that_climbs_out_of_its_canvas_stays_out_of_its_root() {
        let db = db();
        let a = root(&db, "c1");
        assert!(!tidy(&a.join("../c2/screens/x.html")).starts_with(&a));
        assert_eq!(tidy(&a.join("screens/../shared/./a.css")), a.join("shared").join("a.css"));
        assert!(place(&std::env::temp_dir().join("x.db")).is_none());
    }
}
