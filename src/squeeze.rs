//! Compressed storage of the text the database keeps: the `html` of artboards and versions and the files of a flow in
//! `flow_data`, told apart there by its `size` column. A stored value is one of three forms: the text itself; a zstd frame of
//! it; or `MARK`, the sha256 of a base and a zstd frame that takes that base as its prefix. A base is its own copy of one page,
//! in the table `bases`, compressed alone: it is never a row a person edits and never depends on another base, and the
//! triggers of `crate::store` drop it in the transaction that removes the last row naming it. Nothing decompressed is written
//! to disk.

use rusqlite::functions::{Context, FunctionFlags};
use rusqlite::types::{Value, ValueRef};
use rusqlite::{params, Connection, Error, OptionalExtension};
use sha2::{Digest, Sha256};
use std::sync::Mutex;
use zstd::zstd_safe::{self, CCtx, CParameter, DCtx};

const LEVEL: i32 = 3;
const MARK: &[u8; 4] = b"AFB1";
const HEAD: usize = MARK.len() + 32;
/// Fewest bytes worth compressing.
pub const FLOOR: usize = 1024;

/// The last base read by one connection: its sha256 and its bytes.
type Last = Mutex<Option<(Vec<u8>, Vec<u8>)>>;

fn failed(text: impl ToString) -> Error {
    Error::UserFunctionError(Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, text.to_string())))
}

/// Return `data` as a zstd frame that says its size and carries a checksum, taking `prefix` as known when it is not empty.
fn frame(data: &[u8], prefix: &[u8]) -> rusqlite::Result<Vec<u8>> {
    let code = |n| failed(zstd_safe::get_error_name(n));
    let mut c = CCtx::create();
    c.set_parameter(CParameter::CompressionLevel(LEVEL)).map_err(code)?;
    c.set_parameter(CParameter::ChecksumFlag(true)).map_err(code)?;
    if !prefix.is_empty() {
        c.set_parameter(CParameter::WindowLog(23)).map_err(code)?;
        c.set_parameter(CParameter::EnableLongDistanceMatching(true)).map_err(code)?;
        c.ref_prefix(prefix).map_err(code)?;
    }
    let mut out = Vec::with_capacity(zstd_safe::compress_bound(data.len()));
    c.compress2(&mut out, data).map_err(code)?;
    Ok(out)
}

/// Return how many bytes the zstd frame `z` holds, as it says itself; fail when it does not.
fn size(z: &[u8]) -> rusqlite::Result<usize> {
    let n = zstd_safe::get_frame_content_size(z).ok().flatten();
    n.map(|n| n as usize).ok_or_else(|| failed("not a compressed text of the database"))
}

/// Return the bytes of the zstd frame `z` made with `prefix`; fail when it is damaged or the prefix is another one.
fn whole(z: &[u8], prefix: &[u8]) -> rusqlite::Result<Vec<u8>> {
    let code = |n| failed(zstd_safe::get_error_name(n));
    let mut d = DCtx::create();
    if !prefix.is_empty() { d.ref_prefix(prefix).map_err(code)?; }
    let mut out = Vec::with_capacity(size(z)?);
    d.decompress(&mut out, z).map_err(code)?;
    Ok(out)
}

/// Return the value to store for `data`, a page or flow file of canvas `canvas`, or None when it is to be stored as it is:
/// `data` under FLOOR bytes, or one that compression would not take a tenth off, as pictures, videos and fonts. The value
/// takes the newest base of the canvas as its prefix; when there is none, or the result is over a sixteenth of `data`, `data`
/// itself becomes a new base of the canvas, in `db`. Write the row that holds the value right after, in the same transaction:
/// a base with no row is only dropped with one.
pub fn pack(db: &Connection, canvas: &str, data: &[u8]) -> rusqlite::Result<Option<Vec<u8>>> {
    if data.len() < FLOOR { return Ok(None); }
    let under = |key: &[u8], prefix: &[u8]| -> rusqlite::Result<Vec<u8>> { Ok([&MARK[..], key, &frame(data, prefix)?].concat()) };
    let last: Option<Vec<u8>> = db.query_row("SELECT sha FROM bases WHERE canvas=? ORDER BY rowid DESC LIMIT 1", [canvas], |r| r.get(0)).optional()?;
    if let Some(key) = last {
        if let Ok(prefix) = base(db, &key) {
            let out = under(&key, &prefix)?;
            if out.len() <= data.len() / 16 { return Ok(Some(out)); }
        }
    }
    let alone = frame(data, &[])?;
    if alone.len() >= data.len() - data.len() / 10 { return Ok(None); }
    let key = Sha256::digest(data).to_vec();
    db.execute("INSERT OR REPLACE INTO bases (sha, canvas, data) VALUES (?,?,?)", params![key, canvas, alone])?;
    Ok(Some(under(&key, data)?))
}

/// Return the value to store for the page `html` of canvas `canvas` (see `pack`).
pub fn page(db: &Connection, canvas: &str, html: &str) -> rusqlite::Result<Value> {
    Ok(pack(db, canvas, html.as_bytes())?.map_or_else(|| Value::Text(html.to_string()), Value::Blob))
}

/// Return the bytes of the base `key`; fail when it is gone or no longer matches its sha256.
fn base(db: &Connection, key: &[u8]) -> rusqlite::Result<Vec<u8>> {
    let kept: Option<Vec<u8>> = db.query_row("SELECT data FROM bases WHERE sha=?", [key], |r| r.get(0)).optional()?;
    let out = whole(&kept.ok_or_else(|| failed("missing"))?, &[])?;
    if Sha256::digest(&out).as_slice() != key { return Err(failed("changed")); }
    Ok(out)
}

/// Return the text of the error of the base `key`, which `why` says, naming every screen, version and flow file that needs it.
fn lost(db: &Connection, key: &[u8], why: Error) -> Error {
    let named = |sql: &str| -> rusqlite::Result<Vec<String>> { db.prepare(sql)?.query_map([key], |r| r.get(0))?.collect() };
    let of = "typeof(html)='blob' AND substr(html,5,32)=?";
    let screens = named(&format!("SELECT id FROM artboards WHERE {of}")).unwrap_or_default();
    let versions = named(&format!("SELECT artboard_id || ' v' || rev FROM versions WHERE {of}")).unwrap_or_default();
    let files = named("SELECT canvas_id || '/' || path FROM flow_files f JOIN flow_data d ON d.sha=f.sha WHERE typeof(d.data)='blob' AND substr(d.data,5,32)=?").unwrap_or_default();
    failed(format!("the shared base of these pages is damaged ({why}): screens {screens:?}, versions {versions:?}, flow files {files:?}"))
}

/// Return the bytes the stored BLOB `kept` holds, reading its base from `db` and keeping that base in `last` for the next one.
fn read(db: &Connection, kept: &[u8], last: &mut Option<(Vec<u8>, Vec<u8>)>) -> rusqlite::Result<Vec<u8>> {
    if !kept.starts_with(MARK) || kept.len() < HEAD { return whole(kept, &[]); }
    let key = &kept[MARK.len()..HEAD];
    if last.as_ref().is_none_or(|(k, _)| k != key) { *last = Some((key.to_vec(), base(db, key).map_err(|e| lost(db, key, e))?)); }
    let prefix = &last.as_ref().expect("read above").1;
    whole(&kept[HEAD..], prefix).map_err(|e| lost(db, key, e))
}

/// Return the bytes the stored BLOB `kept` holds, reading its base from `db`.
pub fn unpack(db: &Connection, kept: &[u8]) -> rusqlite::Result<Vec<u8>> {
    read(db, kept, &mut None)
}

fn cached(c: &Context, kept: &[u8], last: &Last) -> rusqlite::Result<Vec<u8>> {
    let db = unsafe { c.get_connection() }?;
    read(&db, kept, &mut last.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Give `db` the SQL functions the queries on `html` use: `unz(stored)` is the text a stored value holds and `zlen(stored)` how
/// many bytes that text has. Both pass NULL through. The connection keeps the last base it read until it closes.
pub fn register(db: &Connection) -> rusqlite::Result<()> {
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    let last = Last::default();
    db.create_scalar_function("unz", 1, flags, move |c| Ok(match c.get_raw(0) {
        ValueRef::Blob(b) => Value::Text(String::from_utf8(cached(c, b, &last)?).map_err(failed)?),
        ValueRef::Text(t) => Value::Text(String::from_utf8_lossy(t).into_owned()),
        _ => Value::Null,
    }))?;
    db.create_scalar_function("zlen", 1, flags, |c| Ok(match c.get_raw(0) {
        ValueRef::Blob(b) => Some(size(if b.starts_with(MARK) && b.len() >= HEAD { &b[HEAD..] } else { b })? as i64),
        ValueRef::Text(t) => Some(t.len() as i64),
        _ => None,
    }))
}

#[cfg(test)]
mod tests {
    use crate::{shelf, store::Store};
    use rusqlite::Connection;
    use sha2::Digest;

    /// The page of the tests: repeats enough to shrink.
    fn page(n: u32) -> String {
        format!("<!doctype html><style>{}</style><p>{n} ção 漢</p>", ".card{color:#123456;padding:8px}\n".repeat(200))
    }

    #[test]
    fn pages_are_stored_small_and_come_back_byte_for_byte() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-squeeze-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("anyfeedback.db");
        let st = Store::open(&path).unwrap();
        let c = st.create_canvas("Customers", "s1", "proto", "", true).unwrap()["id"].as_str().unwrap().to_string();
        let publish = |aid: Option<&str>, n: u32| st.publish(&c, "A", Some(&page(n)), aid, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string();
        let a = publish(None, 1);
        publish(Some(&a), 2);
        publish(Some(&a), 3);
        publish(Some(&a), 3);
        let db = Connection::open(&path).unwrap();
        let count = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(count("SELECT COUNT(*) FROM artboards WHERE typeof(html)='blob' AND length(html)<1000"), 1);
        assert_eq!(count("SELECT COUNT(*) FROM versions"), 2);
        assert_eq!(st.artboard_html(&a).unwrap().0, page(3));
        assert_eq!(st.version_html(&a, 1).unwrap().0, page(1));

        let file = db.query_row("SELECT file_id FROM canvases WHERE id=?", [&c], |r| r.get::<_, String>(0)).unwrap();
        let packed = st.export_file(&file).unwrap().1;
        assert_eq!(crate::anyc::unpack(&packed).unwrap().artboards[0]["html"], page(3));

        let flow = shelf::root(&path, &c);
        let noise: Vec<u8> = (0..256u32).flat_map(|n| <[u8; 32]>::from(sha2::Sha256::digest(n.to_le_bytes()))).collect();
        shelf::write_all(&flow, &[("screens/a.html".into(), Some(page(3).into_bytes())), ("a.png".into(), Some(noise.clone()))]).unwrap();
        assert_eq!(count("SELECT COUNT(*) FROM flow_data WHERE size IS NOT NULL"), 1);
        assert_eq!(shelf::read(&flow.join("screens/a.html")).unwrap(), page(3).into_bytes());
        assert_eq!(shelf::read(&flow.join("a.png")).unwrap(), noise);
        assert_eq!(shelf::stat(&flow.join("screens/a.html")).unwrap().len, page(3).len() as u64);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_an_earlier_format_wrote_is_compressed_later_and_a_stop_midway_loses_nothing() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-compact-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("anyfeedback.db");
        let st = Store::open(&path).unwrap();
        let c = st.create_canvas("Customers", "s1", "proto", "", true).unwrap()["id"].as_str().unwrap().to_string();
        let ids: Vec<String> = (0..20).map(|n| st.publish(&c, "A", Some(&page(n)), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string()).collect();
        let db = Connection::open(&path).unwrap();
        crate::squeeze::register(&db).unwrap();
        db.execute_batch("UPDATE artboards SET html=unz(html)").unwrap();
        assert_eq!(db.query_row("SELECT COUNT(*) FROM bases", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        db.execute("INSERT INTO flow_data (sha, data) VALUES (?1, ?2)", rusqlite::params![shelf::sha(page(99).as_bytes()), page(99).as_bytes()]).unwrap();
        let count = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        db.execute_batch("CREATE TRIGGER stop BEFORE UPDATE ON artboards WHEN (SELECT COUNT(*) FROM artboards WHERE typeof(html)='blob')>=10 BEGIN SELECT RAISE(ABORT, 'stopped'); END").unwrap();
        assert!(st.compact().is_err());
        assert_eq!(count("SELECT COUNT(*) FROM artboards WHERE typeof(html)='blob'"), 8);
        assert_eq!(count("SELECT COUNT(*) FROM meta WHERE k='compacted'"), 0);
        for (n, id) in ids.iter().enumerate() { assert_eq!(st.artboard_html(id).unwrap().0, page(n as u32)); }
        db.execute_batch("DROP TRIGGER stop").unwrap();
        st.compact().unwrap();
        assert_eq!(count("SELECT COUNT(*) FROM artboards WHERE typeof(html)='text'"), 0);
        assert_eq!(count("SELECT COUNT(*) FROM flow_data WHERE size IS NULL"), 0);
        for (n, id) in ids.iter().enumerate() { assert_eq!(st.artboard_html(id).unwrap().0, page(n as u32)); }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_base_outlives_the_screen_it_came_from_and_a_damaged_one_names_what_it_holds() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-bases-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("anyfeedback.db");
        let st = Store::open(&path).unwrap();
        let c = st.create_canvas("Customers", "s1", "proto", "", true).unwrap()["id"].as_str().unwrap().to_string();
        let ids: Vec<String> = (0..3).map(|n| st.publish(&c, "A", Some(&page(n)), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string()).collect();
        let db = Connection::open(&path).unwrap();
        let count = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(count("SELECT COUNT(*) FROM bases"), 1);
        db.execute("DELETE FROM artboards WHERE id=?", [&ids[0]]).unwrap();
        assert_eq!(count("SELECT COUNT(*) FROM bases"), 1);
        assert_eq!(st.artboard_html(&ids[2]).unwrap().0, page(2));
        db.execute_batch("UPDATE bases SET data=x'28b52ffd'").unwrap();
        let why = Store::open(&path).unwrap().artboard_html(&ids[1]).unwrap_err().to_string();
        assert!(why.contains(&ids[1]) && why.contains(&ids[2]), "{why}");
        db.execute("DELETE FROM artboards", []).unwrap();
        assert_eq!(count("SELECT COUNT(*) FROM bases"), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_room_freed_goes_back_to_the_disk_once_and_only_after_compacting() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-shrink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("anyfeedback.db");
        let st = Store::open(&path).unwrap();
        let c = st.create_canvas("Customers", "s1", "proto", "", true).unwrap()["id"].as_str().unwrap().to_string();
        let ids: Vec<String> = (0..40).map(|n| st.publish(&c, "A", Some(&page(n)), None, None, None, None, None, None).unwrap()["id"].as_str().unwrap().to_string()).collect();
        let db = Connection::open(&path).unwrap();
        crate::squeeze::register(&db).unwrap();
        db.execute_batch("UPDATE artboards SET html=unz(html)").unwrap();
        assert!(!st.shrink(0).unwrap());
        st.compact().unwrap();
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        let before = std::fs::metadata(&path).unwrap().len();
        assert!(!st.shrink(u64::MAX).unwrap());
        assert!(st.shrink(0).unwrap());
        assert!(std::fs::metadata(&path).unwrap().len() < before);
        assert!(!dir.join("anyfeedback.db.shrinking").exists());
        assert!(!st.shrink(0).unwrap());
        for (n, id) in ids.iter().enumerate() { assert_eq!(st.artboard_html(id).unwrap().0, page(n as u32)); }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
