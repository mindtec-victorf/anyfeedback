use crate::{shelf, Error, Result};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

pub const MAX_HTML: u64 = 20 * 1024 * 1024;
pub const MAX_REL_BYTES: usize = 255;
pub const MAX_REL_DEPTH: usize = 16;
pub const KINDS: [&str; 10] = ["request", "server", "service", "queue", "worker", "db", "external", "done", "fail", "wait"];
static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9-]{0,62}$").unwrap());
static ABS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([a-zA-Z]:)?[\\/]|^[a-zA-Z]:").unwrap());
static WRITE: Mutex<()> = Mutex::new(());
const MAX_HISTORY_BYTES: u64 = 64 << 20;

#[derive(Clone, Debug)]
pub struct Flow {
    pub data: Value,
    pub files: BTreeMap<String, PathBuf>,
}

/// Return `p` without the Windows extended-length prefix, so paths compare and print like the ones the user gave.
fn plain(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy().into_owned();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => p,
    }
}

/// Return the absolute, symlink-free form of `p` when it exists, or `p` made absolute against the current folder otherwise; a
/// path of a flow kept in a database only has its `.` and `..` names worked out (see `shelf::tidy`).
pub fn canon(p: &Path) -> PathBuf {
    if shelf::place(p).is_some() { return shelf::tidy(p); }
    match std::fs::canonicalize(p) {
        Ok(c) => plain(c),
        Err(_) => std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()),
    }
}

/// Return a JSON rendering of `v` for error messages, "None" when it is missing.
fn show(v: Option<&Value>) -> String {
    v.map(|x| x.to_string()).unwrap_or_else(|| "None".into())
}

/// The size and the modification time of the file at a resolved path, None when there is none.
type Stats<'a> = &'a dyn Fn(&Path) -> Option<shelf::Stat>;

/// Return what `shelf::stat` says now of the files of the flow whose canonical folder is `root`, read all at once for a flow kept in a database.
fn held(root: &Path) -> Box<dyn Fn(&Path) -> Option<shelf::Stat>> {
    match shelf::place(root).and_then(|_| shelf::list(root).ok()) {
        Some(all) => { let all: std::collections::HashMap<PathBuf, shelf::Stat> = all.into_iter().collect(); Box::new(move |p| all.get(p).copied()) }
        None => Box::new(shelf::stat),
    }
}

/// Return the resolved path of the HTML file `rel` inside the flow folder `root`; fail with `Bad` when `rel` is not a relative
/// path, points outside `root`, does not exist or is larger than MAX_HTML, by what `stat` says of it.
fn screen_file(root: &Path, rel: Option<&Value>, stat: Stats) -> Result<PathBuf> {
    let r = match rel.and_then(Value::as_str) {
        Some(s) if !s.trim().is_empty() => s,
        _ => return Err(Error::Bad(format!("screen file must be a relative path: {}", show(rel)))),
    };
    if ABS.is_match(r) {
        return Err(Error::Bad(format!("screen file outside the flow folder: {r}")));
    }
    let p = canon(&root.join(r));
    if !p.starts_with(root) {
        return Err(Error::Bad(format!("screen file outside the flow folder: {r}")));
    }
    let len = stat(&p).map(|m| m.len).ok_or_else(|| Error::Bad(format!("screen file missing: {r}")))?;
    if len > MAX_HTML {
        return Err(Error::Bad(format!("screen file larger than 20 MB: {r}")));
    }
    Ok(p)
}

/// Return the resolved path of the file `rel` (relative to `folder`, with / separators) when it is a file inside `folder` of at
/// most MAX_HTML bytes; fail with `NotFound` otherwise, including for paths that climb out of `folder`.
pub fn resolve(folder: &Path, rel: &str) -> Result<PathBuf> {
    let root = canon(folder);
    let p = canon(&root.join(rel));
    let ok = p.starts_with(&root) && p != root && shelf::stat(&p).is_some_and(|m| m.len <= MAX_HTML);
    if ok { Ok(p) } else { Err(Error::NotFound(rel.into())) }
}

/// Return whether `p` is one of the files the flow verbs keep beside the flow while they work: the .flow.lock lock, a
/// temporary flow.json (`.flow.*`) or a staged screen (`*.tmp.html`).
pub(crate) fn scratch(p: &Path) -> bool {
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    name.starts_with(".flow.") || name.ends_with(".tmp.html")
}

/// Return every file under `root` with the time of its last change in ns (see `shelf::list`) except the working files of
/// `scratch`.
fn content(root: &Path) -> std::io::Result<Vec<(PathBuf, u128)>> {
    shelf::list(root).map(|files| files.into_iter().filter(|(p, _)| !scratch(p)).map(|(p, s)| (p, s.ns)).collect())
}

/// Return (path, file) for every file under the flow folder `root` that an .anyc carries, sorted by path: `path` is relative to
/// `root` with / separators, and files or folders whose name starts with a dot (the flow verbs' working files among them),
/// staged `*.tmp.html` screens, the saved sessions (see `private`) and the state directory (see `crate::home`) when it is inside `root` are left out. Symlinks are not followed. Fail with the first folder that cannot be read.
pub fn files(root: &Path) -> std::io::Result<Vec<(String, PathBuf)>> {
    let state = crate::home().canonicalize().ok().zip(root.canonicalize().ok())
        .and_then(|(home, root)| home.strip_prefix(root).ok().map(Path::to_path_buf)).filter(|p| !p.as_os_str().is_empty());
    let mut out: Vec<(String, PathBuf)> = content(root)?.into_iter().filter_map(|(p, _)| {
        let rel = p.strip_prefix(root).ok()?;
        if state.as_ref().is_some_and(|s| rel.starts_with(s)) { return None; }
        let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        (!parts.iter().any(|c| c.starts_with('.'))).then(|| (parts.join("/"), p))
    }).collect();
    let named = states(root);
    out.retain(|(rel, p)| !private(&named, rel, || shelf::read(p).ok()));
    out.sort();
    Ok(out)
}

/// Accept `rel` as the path of a file to create inside a flow folder from an untrusted source: one or more names joined by /,
/// none of which is empty, starts with a dot, ends with a dot or a space, holds a control character or one of
/// `\ : * ? " < > |`, or names a Windows device (CON, PRN, AUX, NUL, COM1-9, LPT1-9, with or without an extension), with at
/// most MAX_REL_DEPTH names and MAX_REL_BYTES bytes in all. Fail with `Bad` otherwise, so an absolute path or one with `..` is
/// refused.
pub fn check_rel(rel: &str) -> Result<()> {
    static DEVICE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(con|prn|aux|nul|com[1-9]|lpt[1-9])(\..*)?$").unwrap());
    let bad = |n: &str| n.is_empty() || n.starts_with('.') || n.ends_with(['.', ' ']) || DEVICE.is_match(n)
        || n.chars().any(|c| c.is_control() || "\\:*?\"<>|".contains(c));
    if rel.len() > MAX_REL_BYTES || rel.split('/').count() > MAX_REL_DEPTH || rel.split('/').any(bad) {
        return Err(Error::Bad(format!("flow file path must be relative and stay inside the folder: {rel:?}")));
    }
    Ok(())
}

/// Accept `rel` as the path of a file that a flow does not have yet, one an import brings included: what `check_rel` accepts, with none of `& % ^ !`, which
/// a command line of Windows reads as its own. Fail with `Bad` otherwise. A file a flow already has under such a name is still read, changed and removed.
pub fn check_new(rel: &str) -> Result<()> {
    check_rel(rel)?;
    if rel.contains(['&', '%', '^', '!']) { return Err(Error::Bad(format!("the name of a flow file cannot hold & % ^ or !: rename {rel:?}"))); }
    Ok(())
}

/// Return the JSON of the file `bytes`, in UTF-8 or in little-endian UTF-16, with or without a byte order mark; None for anything else.
fn parsed(bytes: &[u8]) -> Option<Value> {
    if let Some(b) = bytes.strip_prefix(b"\xff\xfe") {
        let wide: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return serde_json::from_str(&String::from_utf16_lossy(&wide)).ok();
    }
    serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).ok()
}

/// Return the session files that the `source` of each version of the flow at `root` names, with / separators; empty without a flow.json that can be read.
pub(crate) fn states(root: &Path) -> Vec<String> {
    let data = shelf::read(&root.join("flow.json")).ok().and_then(|b| parsed(&b)).unwrap_or_default();
    named_states(&data)
}

/// Return the session files that the `source` of each version of the flow `data` names, with / separators.
fn named_states(data: &Value) -> Vec<String> {
    items(data, "screens").iter().flat_map(|s| std::iter::once(s).chain(items(s, "variants")))
        .filter_map(|v| v["source"]["state"].as_str()).map(|s| s.replace('\\', "/").trim_start_matches("./").to_string()).collect()
}

/// Return whether the file `rel` of a flow is a page or what a page loads (stylesheet, script, image, font, media), by its extension.
pub(crate) fn is_asset(rel: &str) -> bool {
    const PAGE: [&str; 24] = ["html", "htm", "css", "js", "mjs", "svg", "png", "jpg", "jpeg", "gif", "webp", "avif", "ico", "bmp", "woff", "woff2", "ttf", "otf", "eot", "mp4", "webm", "mp3", "md", "map"];
    rel.rsplit('/').next().and_then(|n| n.rsplit_once('.')).is_some_and(|(_, e)| PAGE.contains(&e.to_lowercase().as_str()))
}

/// Return whether the file `rel` of a flow, whose content `read` gives, is a saved browser session: one of `named` (see `states`), by its path or by the end of a longer one,
/// or a JSON file with the cookies list of a storageState. flow.json and the files of `is_asset` never are.
pub(crate) fn private(named: &[String], rel: &str, read: impl FnOnce() -> Option<Vec<u8>>) -> bool {
    if rel == "flow.json" || is_asset(rel) { return false; }
    let low = rel.to_lowercase();
    if named.iter().map(|n| n.to_lowercase()).any(|n| n == low || n.ends_with(&format!("/{low}"))) { return true; }
    let Some(v) = read().and_then(|b| parsed(&b)) else { return false };
    v["cookies"].as_array().is_some_and(|c| v["origins"].is_array() || c.iter().any(|c| c["value"].is_string() && (c["domain"].is_string() || c["url"].is_string())))
}

/// Take out of `v` the text of every {"fill": {selector, value}} step at any depth, leaving its selector, and tell `hear` of each: the id of the
/// nearest object around it that has one (`owner` when none has) and the selector.
fn untype(v: &mut Value, owner: &str, hear: &mut dyn FnMut(&str, &str)) {
    match v {
        Value::Array(l) => for x in l { untype(x, owner, hear); },
        Value::Object(o) => {
            let own = o.get("id").and_then(Value::as_str).unwrap_or(owner).to_string();
            if let Some(f) = o.get_mut("fill").and_then(Value::as_object_mut) {
                if f.remove("value").is_some() { hear(&own, f.get("selector").and_then(Value::as_str).unwrap_or("")); }
            }
            for x in o.values_mut() { untype(x, &own, hear); }
        }
        _ => {}
    }
}

/// Return `v`, a `source` or a whole flow, as it is kept: each fill step with its selector and without the text typed, which `retyped` asks for again.
pub fn untyped(v: &Value) -> Value {
    let mut v = v.clone();
    untype(&mut v, "", &mut |_, _| {});
    v
}

/// Call `each` on every screen and every variant of the flow `data`.
fn each_version(data: &mut Value, mut each: impl FnMut(&mut Value)) {
    for s in data["screens"].as_array_mut().into_iter().flatten() {
        for v in s["variants"].as_array_mut().into_iter().flatten() { each(v); }
        each(s);
    }
}

/// Return the flow.json `bytes` that was sent for a canvas with no decision of its own: a version it says is approved or delivered, when `had`, which
/// gives the state the canvas has for an id, says another, gets that one instead. Anything else, and what is not JSON, stays as it is.
pub fn undecided(bytes: Vec<u8>, had: impl Fn(&str) -> Option<String>) -> Vec<u8> {
    let Some(mut data) = parsed(&bytes).filter(Value::is_object) else { return bytes };
    let mut n = 0;
    each_version(&mut data, |v| {
        let was = had(v["id"].as_str().unwrap_or("")).filter(|s| s != "active");
        if !(v["state"] == "approved" || v["state"] == "delivered") || v["state"].as_str() == was.as_deref() { return; }
        n += 1;
        if let Some(o) = v.as_object_mut() { match was { Some(s) => { o.insert("state".into(), json!(s)); } None => { o.remove("state"); } } }
    });
    if n == 0 { bytes } else { pretty(&data).into_bytes() }
}

/// Return the flow.json `bytes` of an .anyc file with no version approved; what is not JSON stays as it is.
pub fn unapproved(bytes: Vec<u8>) -> Vec<u8> {
    undecided(bytes, |_| None)
}

/// Return the content `bytes` of the file `rel` of a flow as it leaves the app or comes into it: a JSON file without the text of its fill steps (see
/// `untyped`), any other file, and a JSON file with no such text, as it is. Fail with `Bad` for a flow.json that is not JSON and names a fill step.
pub fn clean(rel: &str, bytes: Vec<u8>) -> Result<Vec<u8>> {
    if !rel.to_lowercase().ends_with(".json") { return Ok(bytes); }
    let Some(mut v) = parsed(&bytes) else {
        if rel == "flow.json" && bytes.windows(6).any(|w| w == b"\"fill\"") { return Err(Error::Bad("flow.json is not valid JSON and may hold text typed in a form: fix it first".into())); }
        return Ok(bytes);
    };
    let mut n = 0;
    untype(&mut v, "", &mut |_, _| n += 1);
    Ok(if n == 0 { bytes } else { pretty(&v).into_bytes() })
}

/// Return what the files `files` ((path, content)) of one flow hold that is not kept there: {file, artboard, kind: "fill", field: the selector} for each text
/// typed by a fill step and {file, kind: "session"} for each saved session (see `private`), never the text or the session itself.
pub fn secrets(files: &[(String, Vec<u8>)]) -> Vec<Value> {
    let named = files.iter().find(|(rel, _)| rel == "flow.json").and_then(|(_, b)| parsed(b)).map(|v| named_states(&v)).unwrap_or_default();
    let mut out = Vec::new();
    for (rel, b) in files {
        if private(&named, rel, || Some(b.clone())) { out.push(json!({"file": rel, "kind": "session"})); continue; }
        if !rel.to_lowercase().ends_with(".json") { continue; }
        if let Some(mut v) = parsed(b) { untype(&mut v, "", &mut |id, field| out.push(json!({"file": rel, "artboard": id, "kind": "fill", "field": field}))); }
    }
    out
}

/// Return (path, content) of every file under the flow folder `root` that `secrets` reads: the ones that are not `is_asset`.
pub fn suspects(root: &Path) -> std::io::Result<Vec<(String, Vec<u8>)>> {
    let mut out = Vec::new();
    for (p, _) in content(root)? {
        let Ok(rel) = p.strip_prefix(root) else { continue };
        let rel = rel.to_string_lossy().replace('\\', "/");
        if !is_asset(&rel) { out.push((rel, shelf::read(&p)?)); }
    }
    Ok(out)
}

/// Return the newest modification time in ns of the files under `root` (see `content`) that the screens share: every file
/// other than flow.json, the bases of `root`/base/ and the HTML outside `root`/parts/ (so stylesheets, images, fonts and the
/// HTML parts), or 0 when there are none.
fn assets_mtime(root: &Path) -> u128 {
    let parts = root.join("parts");
    content(root).unwrap_or_default().iter().filter(|(p, _)| {
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        (ext != "html" && ext != "htm" || p.starts_with(&parts)) && !name.starts_with("flow.json") && !p.starts_with(root.join("base"))
    }).map(|(_, ns)| *ns).max().unwrap_or(0)
}

const STATES: [&str; 6] = ["chosen", "archived", "approved", "rejected", "developing", "delivered"];
const MAX_NEST: usize = 16;
pub(crate) static PART: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)<af-part\s+src\s*=\s*"([^"]*)"\s*>(.*?)</af-part\s*>"#).unwrap());
static PART_OPEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<af-part\b[^>]*>").unwrap());
static SET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)<af-set\s+from\s*=\s*"([^"]*)"\s+to\s*=\s*"([^"]*)"\s*>\s*</af-set\s*>"#).unwrap());

/// Return `s` with the entities `&quot;`, `&lt;`, `&gt;` and `&amp;` turned back into the characters they stand for.
fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// Return `s` with `&`, `<`, `>` and `"` written as entities, safe inside HTML text and attribute values.
fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Return the content of the part `src` of the flow whose canonical folder is `root`. Fail with the reason when `src` is not a
/// file under `root`/parts/ (see `check_rel`), parts/ is a symbolic link or resolves elsewhere, the part resolves outside
/// `root`/parts/ (through a symbolic link) or is larger than MAX_HTML.
pub(crate) fn read_part(root: &Path, src: &str) -> std::result::Result<String, String> {
    let outside = || format!("part {src:?} must be a file inside parts/");
    if !src.starts_with("parts/") || check_rel(src).is_err() {
        return Err(outside());
    }
    let dir = root.join("parts");
    if is_link(&dir) || canon(&dir) != dir {
        return Err(format!("parts/ must be a folder of the flow, not a link: {src}"));
    }
    let p = canon(&root.join(src));
    if !p.starts_with(root) || !p.starts_with(&dir) {
        return Err(outside());
    }
    let meta = shelf::stat(&p).ok_or_else(|| format!("part {src} is missing"))?;
    if meta.len > MAX_HTML {
        return Err(format!("part {src} is larger than 20 MB"));
    }
    shelf::text(&p).map_err(|e| format!("part {src} cannot be read: {e}"))
}

/// Return `body`, the part `src`, with the `<af-set from to>` swaps of `inner` (the markup between `<af-part>` and
/// `</af-part>`) applied in order, each replacing its `from` by its `to`; the parts inside `body` are already placed, so a swap
/// reaches their text too. Fail with the reason when `inner` holds anything but
/// `<af-set>` swaps, or a `from` is empty or does not appear exactly once in the part at that point.
pub(crate) fn swap(body: &str, src: &str, inner: &str) -> std::result::Result<String, String> {
    if !SET.replace_all(inner, "").trim().is_empty() {
        return Err(format!("only <af-set from=\"...\" to=\"...\"></af-set> goes inside the <af-part> of {src}"));
    }
    let mut body = body.to_string();
    for c in SET.captures_iter(inner) {
        let (from, to) = (unescape(&c[1]), unescape(&c[2]));
        let n = if from.is_empty() { 0 } else { body.matches(&from).count() };
        if n != 1 {
            return Err(format!("af-set from {from:?} appears {n} times in part {src}; it must appear exactly once"));
        }
        body = body.replacen(&from, &to, 1);
    }
    Ok(body)
}

/// Return the screen `html` of the flow in `root` with each `<af-part src="parts/<file>">…</af-part>` replaced by the content
/// of that part (see `read_part`, each part read once per call), with no element around it, after the parts it holds itself are
/// placed the same way and then its `<af-set from="…" to="…"></af-set>` swaps applied (see `swap`), together with the error of
/// each part that could not be placed. A part that fails, one that holds itself through any chain of parts or one more than
/// MAX_NEST parts deep is replaced by a red banner naming the error, and an `<af-part>` left without its `</af-part>` by the
/// same banner, so the rest of the screen still shows. Once the screen, or one part with the parts it holds, would pass
/// MAX_HTML bytes, the part that crosses the limit becomes a banner, with one error, and every later part is dropped. A screen
/// without `<af-part>` comes back unchanged.
pub fn assemble(root: &Path, html: &str) -> (String, Vec<String>) {
    let mut errors = Vec::new();
    let out = place_parts(&canon(root), html, &mut Vec::new(), &mut Default::default(), &mut errors);
    (out, errors)
}

/// Return `html` with its parts placed (see `assemble`), adding their errors to `errors`: `open` lists the parts being placed
/// around `html`, outermost first, and `cache` keeps each part already placed, or why it failed.
fn place_parts(root: &Path, html: &str, open: &mut Vec<String>, cache: &mut std::collections::HashMap<String, std::result::Result<String, String>>, errors: &mut Vec<String>) -> String {
    if !PART_OPEN.is_match(html) {
        return html.to_string();
    }
    let (mut total, mut full) = (html.len() as u64, false);
    let banner = |e: &str| format!(r#"<div data-af-part-error style="all:initial;display:block;background:#b42318;color:#fff;font:600 13px/1.4 system-ui,sans-serif;padding:8px 12px">{}</div>"#, escape(e));
    let out = PART.replace_all(html, |c: &regex::Captures| {
        if full { return String::new(); }
        let src = &c[1];
        let got = if open.iter().any(|o| o == src) {
            Err(format!("parts hold each other in a circle: {} → {src}", open.join(" → ")))
        } else if open.len() >= MAX_NEST {
            Err(format!("part {src} is more than {MAX_NEST} parts deep"))
        } else if let Some(r) = cache.get(src) {
            r.clone()
        } else {
            open.push(src.to_string());
            let r = read_part(root, src).map(|b| place_parts(root, &b, open, cache, errors));
            open.pop();
            cache.insert(src.to_string(), r.clone());
            r
        };
        let got = got.and_then(|b| swap(&b, src, &c[2])).and_then(|b| {
            total += b.len() as u64;
            if total > MAX_HTML { full = true; Err(format!("the screen with its parts passes 20 MB at part {src}; later parts are left out")) } else { Ok(b) }
        });
        got.unwrap_or_else(|e| { let b = banner(&e); errors.push(e); b })
    }).into_owned();
    PART_OPEN.replace_all(&out, |c: &regex::Captures| {
        let e = format!("{} has no </af-part>", &c[0]);
        let b = banner(&e);
        errors.push(e);
        b
    }).into_owned()
}

/// Add to `out` the range in `html` of each part placed in `at`, the place of `src` (a screen or a part of the flow whose
/// canonical folder is `root`) once assembled, each part after the ones inside it, down to `depth` parts deep. A part whose
/// text a swap of the part around it changed is left out, and what it holds counts as that part around it.
fn spans(root: &Path, src: &str, html: &str, at: std::ops::Range<usize>, depth: usize, out: &mut Vec<(std::ops::Range<usize>, String)>) {
    let mut from = at.start;
    for c in PART.captures_iter(src) {
        let piece = assemble(root, &c[0]).0;
        let Some(start) = html.get(from..at.end).and_then(|h| h.find(&piece)).map(|n| n + from) else { continue };
        from = start + piece.len();
        if let Some(body) = depth.checked_sub(1).and_then(|_| read_part(root, &c[1]).ok()) { spans(root, &body, html, start..from, depth - 1, out); }
        out.push((start..from, c[1].to_string()));
    }
}

/// Return `value` as an id of `what` after checking it matches ID and is not in `seen`, adding it to `seen`; fail with `Bad`
/// otherwise.
fn check_id(value: Option<&Value>, seen: &mut HashSet<String>, what: &str) -> Result<String> {
    let s = match value.and_then(Value::as_str) {
        Some(s) if ID.is_match(s) => s.to_string(),
        _ => return Err(Error::Bad(format!("{what} id must match {}: {}", ID.as_str(), show(value)))),
    };
    if !seen.insert(s.clone()) {
        return Err(Error::Bad(format!("duplicate {what} id: {s}")));
    }
    Ok(s)
}

/// Return true when `v` is a JSON integer of at least `min`.
fn int_at_least(v: &Value, min: i64) -> bool {
    v.is_i64() && v.as_i64().is_some_and(|n| n >= min) || v.is_u64()
}

/// Return `value` as a positive pixel size, or `default` when it is missing; fail with `Bad` when it is not a positive integer.
fn size(value: Option<&Value>, default: i64) -> Result<i64> {
    match value {
        None | Some(Value::Null) => Ok(default),
        Some(v) if int_at_least(v, 1) && v.as_i64().is_some_and(|n| n > 0) => Ok(v.as_i64().unwrap()),
        Some(v) => Err(Error::Bad(format!("width and height must be positive integers: {v}"))),
    }
}

/// Return `value` as a world coordinate, or null when it is missing; fail with `Bad` when it is not a number.
fn coord(value: Option<&Value>) -> Result<Value> {
    match value {
        None | Some(Value::Null) => Ok(Value::Null),
        Some(v @ Value::Number(_)) => Ok(v.clone()),
        Some(v) => Err(Error::Bad(format!("x and y must be numbers: {v}"))),
    }
}

/// Return `value`, the viewport height of a version, or None when it is missing; fail with `Bad` when it is not a number of at
/// least 0.
fn tall(value: Option<&Value>) -> Result<Option<f64>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().filter(|n| *n >= 0.0).map(Some).ok_or_else(|| Error::Bad(format!("viewport_height must be a number of at least 0: {v}"))),
    }
}

/// Return the viewport height the `vh` lengths of an artboard `width` px wide are shown with, loose or of a flow: `own`, the one
/// it was given (0 keeps `vh` as it is), else 844 below 768 px wide and 900 for the others.
pub fn window_height(own: Option<f64>, width: i64) -> f64 {
    own.unwrap_or(if width < 768 { 844.0 } else { 900.0 })
}

/// Return the revision of a page of a flow whose files last changed `ns` nanoseconds after the epoch and whose `vh` lengths are
/// shown with a viewport `view_h` px tall: the time in milliseconds, plus the height and 1 unless it is 900, so another height
/// is another revision and no picture or page kept for the old one is shown.
pub fn revision(ns: u128, view_h: f64) -> u64 {
    at_height((ns / 1_000_000) as u64, view_h)
}

/// Return the revision `rev` of a page as the one it has with a viewport `view_h` px tall (see `revision`).
fn at_height(rev: u64, view_h: f64) -> u64 {
    rev.saturating_add(if view_h == 900.0 { 0 } else { (view_h.ceil() as u64).saturating_add(1) })
}

/// Return `value` as text of at most `limit` characters, "" when it is missing or null; numbers and booleans become their text.
fn text(value: Option<&Value>, limit: usize) -> String {
    let s = match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    };
    s.chars().take(limit).collect()
}

/// Return the value at `key` of `v` as text when it is present and not empty, otherwise `fallback`.
fn str_or(v: &Value, key: &str, fallback: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        None | Some(Value::Null) | Some(Value::String(_)) | Some(Value::Bool(false)) => fallback.to_string(),
        Some(other) => other.to_string(),
    }
}

/// Return the items of the list at `key` of `v`, or none when it is missing or not a list.
pub(crate) fn items<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

/// Return `v` when it is a hex CSS color ("#rgb" or "#rrggbb"), else null.
fn color(v: Option<&Value>) -> Value {
    match v.and_then(Value::as_str) {
        Some(c) if (c.len() == 4 || c.len() == 7) && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit()) => json!(c),
        _ => Value::Null,
    }
}

/// Return `v` of the field `key` of `owner` when it is one of `allowed`, or null when it is missing; fail with `Bad` naming the
/// values allowed otherwise.
fn choice(v: &Value, key: &str, owner: &str, allowed: &[&str]) -> Result<Value> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(Value::Null),
        Some(x) if x.as_str().is_some_and(|s| allowed.contains(&s)) => Ok(x.clone()),
        Some(x) => Err(Error::Bad(format!("{owner} {key} must be {}: {x}", allowed.join(" or ")))),
    }
}

/// Validate the `paths` of flow.json, the walks a person can play over the arrows `edges`, and return them as [{id, title, text,
/// edges}]: `title` up to 120 characters, `text` up to 200 and `edges` the ids of the arrows in the order they are followed. Fail
/// with `Bad` when an id is invalid or repeated, a path has no arrow, or an arrow does not exist or does not leave from where the
/// one before it arrives.
fn paths(data: &Value, edges: &[Value]) -> Result<Vec<Value>> {
    let mut seen = HashSet::new();
    items(data, "paths").iter().map(|p| {
        let id = check_id(p.get("id"), &mut seen, "path")?;
        let (ids, mut at) = (items(p, "edges"), Value::Null);
        if ids.is_empty() { return Err(Error::Bad(format!("path {id} has no edges"))); }
        for x in ids {
            let e = edges.iter().find(|e| e["id"] == *x).ok_or_else(|| Error::Bad(format!("path {id} names an edge that does not exist: {x}")))?;
            if !at.is_null() && e["from"] != at { return Err(Error::Bad(format!("path {id}: edge {x} does not leave from where the one before it arrives"))); }
            at = e["to"].clone();
        }
        Ok(json!({"id": id, "title": text(p.get("title"), 120), "text": text(p.get("text"), 200), "edges": ids}))
    }).collect()
}

/// Validate the `backend` section of flow.json and return it as {title, nodes, wires, steps}, or null when absent. `nodes` lists
/// {id, kind, title, line, rows, code, join, fork, in, gets, does, gives, source, change, x, y}: `kind` is one of KINDS ("service"
/// when missing), `line` the short text under the title, `rows` up to 40 [key, value] text pairs, `code` a short text shown in
/// monospace, `join` how the node waits for its incoming wires ("all" of them, "any" one of them, or null when unsaid) and
/// `fork` the same for the wires that leave it, `in` the node it is inside of, or null on the page, `gets`, `does` and `gives`
/// its summary, `source` the file it stands for, `change` whether it is "added", "changed" or "removed", and `x`/`y` the
/// position in card units or null. `wires` lists {id, from, to, step, label, color, fork, change}, `step` being the number (1 or
/// more) of the step the wire belongs to, or null, and `fork` taking the place of its source's. `steps` lists {title, text}.
/// Fail with `Bad` when the section is not an object, an id is invalid or repeated, a kind, join, fork or change is unknown, a
/// row is not a pair, a step is not a positive integer, a node is inside one that does not exist or inside itself, or a wire
/// names a node that does not exist or joins two that are not inside the same one.
fn backend(data: Option<&Value>) -> Result<Value> {
    const EACH: [&str; 2] = ["all", "any"];
    const CHANGE: [&str; 3] = ["added", "changed", "removed"];
    let b = match data {
        None | Some(Value::Null) => return Ok(Value::Null),
        Some(b @ Value::Object(_)) => b,
        Some(_) => return Err(Error::Bad("backend must be an object".into())),
    };
    let (mut nodes, mut seen) = (Vec::new(), HashSet::new());
    for n in items(b, "nodes") {
        let nid = check_id(n.get("id"), &mut seen, "backend node")?;
        let owner = format!("backend node {nid}");
        let kind = str_or(n, "kind", "service");
        if !KINDS.contains(&kind.as_str()) {
            return Err(Error::Bad(format!("{owner} kind must be one of {}: {kind:?}", KINDS.join(", "))));
        }
        let rows = match n.get("rows") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(r)) if r.iter().all(|x| x.as_array().is_some_and(|p| p.len() == 2)) => r.clone(),
            _ => return Err(Error::Bad(format!("{owner} rows must be [key, value] pairs"))),
        };
        let rows: Vec<Value> = rows.iter().take(40).map(|p| json!([text(p.get(0), 80), text(p.get(1), 200)])).collect();
        let title: String = str_or(n, "title", &nid).chars().take(120).collect();
        nodes.push(json!({"id": nid, "kind": kind, "icon": crate::shapes::one_of(n, "icon", &crate::shapes::ICONS).map_err(|e| Error::Bad(format!("{owner} {e}")))?, "title": title, "line": text(n.get("line"), 120), "rows": rows, "code": text(n.get("code"), 2000),
                          "join": choice(n, "join", &owner, &EACH)?, "fork": choice(n, "fork", &owner, &EACH)?, "in": n.get("in").cloned().unwrap_or(Value::Null),
                          "gets": text(n.get("gets"), 200), "does": text(n.get("does"), 200), "gives": text(n.get("gives"), 200),
                          "source": text(n.get("source"), 200), "change": choice(n, "change", &owner, &CHANGE)?, "x": coord(n.get("x"))?, "y": coord(n.get("y"))?}));
    }
    let inside: BTreeMap<String, Value> = nodes.iter().filter_map(|n| Some((n["id"].as_str()?.to_string(), n["in"].clone()))).collect();
    for (id, up) in &inside {
        let (mut at, mut left) = (up, inside.len());
        while !at.is_null() {
            at = at.as_str().and_then(|a| inside.get(a)).ok_or_else(|| Error::Bad(format!("backend node {id} is inside a node that does not exist: {at}")))?;
            left -= 1;
            if left == 0 && !at.is_null() { return Err(Error::Bad(format!("backend node {id} is inside itself"))); }
        }
    }
    let (mut wires, mut wseen) = (Vec::new(), HashSet::new());
    for w in items(b, "wires") {
        let wid = check_id(w.get("id"), &mut wseen, "backend wire")?;
        for end in ["from", "to"] {
            if !w.get(end).and_then(Value::as_str).is_some_and(|s| seen.contains(s)) {
                return Err(Error::Bad(format!("backend wire {wid} points to a node that does not exist: {}", show(w.get(end)))));
            }
        }
        if inside.get(w["from"].as_str().unwrap_or("")) != inside.get(w["to"].as_str().unwrap_or("")) {
            return Err(Error::Bad(format!("backend wire {wid} joins nodes that are not inside the same one")));
        }
        let step = match w.get("step") {
            None | Some(Value::Null) => Value::Null,
            Some(v) if v.as_i64().is_some_and(|n| n >= 1) && !v.is_f64() => v.clone(),
            Some(v) => return Err(Error::Bad(format!("backend wire {wid} step must be a positive integer: {v}"))),
        };
        let owner = format!("backend wire {wid}");
        wires.push(json!({"id": wid, "from": w["from"], "to": w["to"], "step": step, "label": text(w.get("label"), 120), "color": color(w.get("color")),
                          "fork": choice(w, "fork", &owner, &EACH)?, "change": choice(w, "change", &owner, &CHANGE)?}));
    }
    let steps: Vec<Value> = items(b, "steps").iter().filter(|s| s.is_object())
        .map(|s| json!({"title": text(s.get("title"), 120), "text": text(s.get("text"), 2000)})).collect();
    Ok(json!({"title": text(b.get("title"), 120), "nodes": nodes, "wires": wires, "steps": steps}))
}

/// Read and validate `folder`/flow.json (version 1) and return the flow: `data` holds {title, screens, decisions, edges, backend} and
/// `files` maps every screen and variant id to its resolved HTML path. `screens` lists every screen followed by its variants as
/// {id, label, note, path, width, height, view_h, x, y, group, state, decided, rev}: `view_h` is the `viewport_height` flow.json gives it, or null (see `window_height`); `note` is the caption flow.json gives it (up to 200 characters; a variant without one takes its screen's); `path` is the file's path inside the folder with / separators; `x`
/// and `y` the position set in flow.json, or null to let the canvas lay it out; a variant has `group` set to its screen id and
/// takes the screen's size and viewport height unless it sets its own; in a screen with variants the version named by `chosen` (the screen itself
/// when absent) is "chosen" and the others "archived", and a screen without variants is "active", unless the version has a
/// `state` of its own (see `set_state`); `decided` tells whether flow.json itself gives it that state or names it as `chosen`; `rev` changes when what the screen draws does: in a flow kept in the app it is made of
/// the content the screen draws (see `crate::looks::looks`), and in a folder it is the `revision` of the newest modification
/// time of the screen's file and of the folder's other files. `decisions` lists the points where
/// the flow splits as {id, label, from, from_selector, x, y}: a question (`label`, up to 120 characters) asked after screen
/// `from`, which the canvas draws as a diamond; its id shares the namespace of the screens. `edges` lists {id, from, to, label,
/// logic, from_selector, how, back, fork} between screens, decisions and back-end nodes of the page, a node as "b:<id>" (a screen or decision with the same id comes first): first, for each decision, the edge "d:<decision>" from its screen
/// (leaving `from_selector`, when set) to it, then the edges of flow.json. `backend` is the optional back-end view checked by `backend`, or null, and `paths` the walks checked by `paths`. Fail with `Bad` naming the
/// problem when the file is missing or is not JSON, an id is invalid or repeated, a file lies outside the folder, is missing or
/// is larger than 20 MB, `chosen` names no version of its screen, the screens pass a page limit of [`crate::check_page`] (their
/// versions, the sum of width x height, the sum of their file sizes), or a decision or an edge names a screen or decision that
/// does not exist.
pub fn load(folder: &Path) -> Result<Flow> {
    let root = canon(folder);
    let raw = shelf::text(&root.join("flow.json")).map_err(|e| Error::Bad(format!("cannot read flow.json: {e}")))?;
    let data: Value = serde_json::from_str(&raw).map_err(|e| Error::Bad(format!("flow.json is not valid JSON: {e}")))?;
    let mut flow = parse(&root, &data, &*held(&root))?;
    let Some(screens) = flow.data["screens"].as_array_mut() else { return Ok(flow) };
    if let Some(looks) = crate::looks::looks(&root, &screens.iter().filter_map(|s| s["path"].as_str().map(String::from)).collect()) {
        for s in screens.iter_mut() {
            let view_h = window_height(s["view_h"].as_f64(), s["width"].as_i64().unwrap_or(1440));
            if let Some(rev) = s["path"].as_str().and_then(|p| looks.get(p)) { s["rev"] = json!(at_height(*rev, view_h)); }
        }
    }
    Ok(flow)
}

/// Return the flow that `data`, the parsed flow.json of the folder whose canonical path is `root`, describes, as `load` does, with every `rev` made
/// from the modification times and the sizes of the files taken from `stat`. Fail with `Bad` or `Limit` in the cases `load` names.
fn parse(root: &Path, data: &Value, stat: Stats) -> Result<Flow> {
    if !data.is_object() || !data.get("version").is_some_and(|v| v.as_i64() == Some(1) && !v.is_f64()) {
        return Err(Error::Bad("flow.json version must be 1".into()));
    }
    let mut seen = HashSet::new();
    let (mut screens, mut files, mut heads) = (Vec::new(), BTreeMap::new(), HashSet::new());
    let assets = if shelf::place(root).is_some() { 0 } else { assets_mtime(root) };
    for s in items(data, "screens") {
        let sid = check_id(s.get("id"), &mut seen, "screen")?;
        heads.insert(sid.clone());
        let (width, height) = (size(s.get("width"), 1440)?, size(s.get("height"), 900)?);
        let view = tall(s.get("viewport_height"))?;
        let variants = items(s, "variants");
        let chosen = str_or(s, "chosen", &sid);
        let mut versions = vec![(sid.clone(), s, Value::Null)];
        for v in variants {
            versions.push((check_id(v.get("id"), &mut seen, "variant")?, v, json!(sid)));
        }
        if !versions.iter().any(|(id, _, _)| *id == chosen) {
            return Err(Error::Bad(format!("chosen {chosen:?} is not a version of screen {sid}")));
        }
        let layout = &s["layout"];
        if !layout.is_null() && !matches!(layout.as_str(), Some("stack" | "side")) {
            return Err(Error::Bad(format!("layout of screen {sid} must be stack or side")));
        }
        for (vid, v, group) in versions {
            let f = screen_file(root, v.get("file"), stat)?;
            let rel = f.strip_prefix(root).unwrap_or(&f).to_string_lossy().replace('\\', "/");
            let state = v["state"].as_str().filter(|x| STATES.contains(x))
                .unwrap_or(if variants.is_empty() { "active" } else if vid == chosen { "chosen" } else { "archived" });
            let (vw, view_h) = (size(v.get("width"), width)?, tall(v.get("viewport_height"))?.or(view));
            let rev = revision(stat(&f).map_or(0, |m| m.ns).max(assets), window_height(view_h, vw));
            let note = text(v.get("note").or_else(|| if group.is_null() { None } else { s.get("note") }), 200);
            screens.push(json!({"id": vid, "label": str_or(v, "label", &vid), "note": note, "path": rel, "width": vw,
                                "height": size(v.get("height"), height)?, "view_h": view_h, "x": coord(v.get("x"))?, "y": coord(v.get("y"))?, "group": group,
                                "state": state, "decided": v["state"].is_string() || s["chosen"] == vid.as_str(), "rev": rev, "captured": v["source"].is_object(), "history": items(v, "history").iter().filter(|h| h["page"].as_str().is_some_and(|p| p.starts_with("base/"))).cloned().collect::<Vec<_>>(),
                                "noted": v["brief"].as_str().is_some_and(|b| !b.is_empty()) || v["links"].as_array().is_some_and(|l| !l.is_empty())}));
            if !layout.is_null() && !variants.is_empty() && vid == sid {
                if let Some(head) = screens.last_mut() { head["layout"] = layout.clone(); }
            }
            files.insert(vid, f);
        }
    }
    let area = screens.iter().map(|s| s["width"].as_u64().unwrap_or(0).saturating_mul(s["height"].as_u64().unwrap_or(0))).fold(0, u64::saturating_add);
    let bytes = files.values().map(|f| stat(f).map_or(0, |m| m.len)).sum();
    crate::check_page(screens.len() as u64, area, bytes)?;
    let (mut decisions, mut edges) = (Vec::new(), Vec::new());
    for d in items(data, "decisions") {
        let did = check_id(d.get("id"), &mut seen, "decision")?;
        let from = d.get("from").and_then(Value::as_str).filter(|s| heads.contains(*s))
            .ok_or_else(|| Error::Bad(format!("decision {did} comes from a screen that does not exist: {}", show(d.get("from")))))?.to_string();
        let sel = str_or(d, "from_selector", "");
        edges.push(json!({"id": format!("d:{did}"), "from": from, "to": did, "label": "", "logic": "", "from_selector": sel}));
        decisions.push(json!({"id": did, "label": text(d.get("label"), 120), "from": from, "from_selector": sel,
                              "x": coord(d.get("x"))?, "y": coord(d.get("y"))?}));
        heads.insert(did);
    }
    let back = backend(data.get("backend"))?;
    let end = |v: Option<&Value>| -> Option<Value> {
        let s = v?.as_str()?;
        if heads.contains(s) { return Some(json!(s)); }
        items(&back, "nodes").iter().any(|n| n["id"] == s && n["in"].is_null()).then(|| json!(format!("b:{s}")))
    };
    let mut eseen = HashSet::new();
    for e in items(data, "edges") {
        let eid = check_id(e.get("id"), &mut eseen, "edge")?;
        let at = |key: &str| end(e.get(key)).ok_or_else(|| Error::Bad(format!("edge {eid} points to a screen that does not exist: {}", show(e.get(key)))));
        edges.push(json!({"id": eid, "from": at("from")?, "to": at("to")?, "label": str_or(e, "label", ""), "logic": str_or(e, "logic", ""),
                          "from_selector": str_or(e, "from_selector", ""), "color": color(e.get("color")),
                          "how": text(e.get("how"), 200), "back": e["back"] == true, "fork": choice(e, "fork", &format!("edge {eid}"), &["all", "any"])?}));
    }
    let paths = paths(data, &edges)?;
    let title = str_or(data, "title", &root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    Ok(Flow { data: json!({"title": title, "screens": screens, "decisions": decisions, "edges": edges, "paths": paths, "backend": back}), files })
}

/// Accept writing the flow.json `next` over `was` in the flow whose canonical folder is `root`, with the sizes of the files taken from `stat`. A
/// `next` that does not load (see `load`) is refused with the error of `load`, except when `was` does not load either and `next` has no more
/// versions than it, so a flow that is already broken can be mended in more than one step.
fn sound(root: &Path, was: &Value, next: &Value, stat: Stats) -> Result<()> {
    let Err(e) = parse(root, next, stat) else { return Ok(()) };
    let count = |d: &Value| -> usize { items(d, "screens").iter().map(|s| 1 + items(s, "variants").len()).sum() };
    if parse(root, was, &*held(root)).is_ok() || count(next) > count(was) { Err(e) } else { Ok(()) }
}

/// Accept the file `p` of the flow at `root` becoming `len` bytes long, its flow.json being `was` now and `next` afterwards (see `sound`).
fn takes(root: &Path, was: &Value, next: &Value, p: &Path, len: u64) -> Result<()> {
    let (p, now) = (canon(p), held(root));
    sound(root, was, next, &|f| if f == p { Some(shelf::Stat { len, ns: 0 }) } else { now(f) })
}

/// Accept the file `p` of the flow at `root` becoming `len` bytes long with its flow.json as it is; fail as `load` does when the flow loads now
/// and would not load then.
pub fn grows(root: &Path, p: &Path, len: u64) -> Result<()> {
    let (root, data) = (canon(root), read(root)?);
    takes(&root, &data, &data, p, len)
}

/// Apply `change` to the parsed `folder`/flow.json and write it back with every other field kept, through a temporary file
/// renamed over flow.json, holding a process-wide lock and an exclusive lock on `folder`/.flow.lock (opened without following
/// a symbolic link), so the server and any number of CLI processes editing the same flow never lose each other's changes; the
/// temporary file gets a new random name (see `fresh`). Where the file system cannot lock files (a `\\wsl.localhost` share
/// seen from Windows, see `unsupported`) the lock is the folder `folder`/.flow.lock.d instead (see `DirLock`). Fail with `Bad`
/// when flow.json is missing or is not JSON or .flow.lock is a symbolic link, with `Conflict` when .flow.lock.d stays taken
/// for 10 s, and pass on the error of `change` and of a flow.json that would not load (see `sound`), writing nothing. A flow kept in a database takes only the process-wide lock,
/// since the server is the one process that writes it.
pub(crate) fn edit(folder: &Path, change: impl FnOnce(&mut Value) -> Result<()>) -> Result<()> {
    let _g = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    if shelf::place(folder).is_some() { return rewrite(folder, change); }
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).truncate(false).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut opts, libc::O_NOFOLLOW);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(&mut opts, 0x0020_0000);
    let lock = opts.open(folder.join(".flow.lock")).map_err(|e| Error::Bad(format!("cannot lock {}: {e}", folder.display())))?;
    if is_link(&folder.join(".flow.lock")) {
        return Err(Error::Bad(format!("{} has a .flow.lock that is a symbolic link", folder.display())));
    }
    match lock.lock() {
        Ok(()) => rewrite(folder, change),
        Err(e) if unsupported(&e) => {
            let _held = DirLock::take(folder, DirLock::STALE)?;
            rewrite(folder, change)
        }
        Err(e) => Err(e.into()),
    }
}

/// Apply `change` to the parsed `folder`/flow.json and write it back through a temporary file renamed over flow.json, with no
/// lock of its own (see `edit`). Fail with `Bad` when flow.json is missing or is not JSON, and pass on the error of `change`
/// and of a flow.json that would not load (see `sound`), writing nothing.
fn rewrite(folder: &Path, change: impl FnOnce(&mut Value) -> Result<()>) -> Result<()> {
    let was = read(folder)?;
    let mut data = was.clone();
    change(&mut data)?;
    let root = canon(folder);
    sound(&root, &was, &data, &*held(&root))?;
    if shelf::place(folder).is_some() { return shelf::write(&folder.join("flow.json"), pretty(&data).as_bytes()); }
    let tmp = fresh(&folder.join(".flow.json"), "tmp")?;
    std::fs::write(&tmp, pretty(&data))?;
    std::fs::rename(&tmp, folder.join("flow.json"))?;
    Ok(())
}

/// Hold the process-wide lock of `edit` until the returned guard is dropped, so what is read from a flow kept in a database is
/// still there when it is written back.
pub fn lock() -> std::sync::MutexGuard<'static, ()> {
    WRITE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Return the value two edits of `base` make together: `mine` where only it changed, `theirs` where only it changed, and `mine`
/// where both changed the same thing. Objects are joined key by key and lists whose items all have a text `id` item by item,
/// keeping the order of `theirs` and adding the new items of `mine` after them; None stands for a missing value.
fn joined(base: Option<&Value>, mine: Option<&Value>, theirs: Option<&Value>) -> Option<Value> {
    if mine == base || mine == theirs { return theirs.cloned(); }
    if theirs == base { return mine.cloned(); }
    let named = |v: &Value| -> Option<Vec<String>> { v.as_array()?.iter().map(|x| x["id"].as_str().map(String::from)).collect() };
    let item = |v: Option<&Value>, id: &str| -> Option<Value> { v?.as_array()?.iter().find(|x| x["id"] == id).cloned() };
    match (mine, theirs) {
        (Some(Value::Object(m)), Some(Value::Object(t))) => {
            let b = base.and_then(Value::as_object);
            let mut out = serde_json::Map::new();
            for k in t.keys().chain(m.keys().filter(|k| !t.contains_key(*k))) {
                if let Some(v) = joined(b.and_then(|b| b.get(k)), m.get(k), t.get(k)) { out.insert(k.clone(), v); }
            }
            Some(Value::Object(out))
        }
        (Some(m), Some(t)) => match (named(m), named(t)) {
            (Some(mi), Some(ti)) => {
                let ids = ti.iter().chain(mi.iter().filter(|i| !ti.contains(i)));
                Some(Value::Array(ids.filter_map(|i| joined(item(base, i).as_ref(), item(mine, i).as_ref(), item(theirs, i).as_ref())).collect()))
            }
            _ => mine.cloned(),
        },
        _ => mine.cloned(),
    }
}

/// Write the files `changes` of the flow at `root` (see `shelf::write_all`) made on a copy of it: `base` holds the SHA-256 the
/// copy had of each of those files (null or missing for a new one) and `flow` the flow.json of the copy before the changes. A
/// file that changed at `root` since the copy was taken is refused, except flow.json, which is joined with it (see `joined`),
/// and a file that already holds the same bytes. A flow.json brings no decision (see `undecided`). Fail with `Bad` when a path is refused (see `check_rel`, and `check_new` for a file the flow does not have), `Conflict` naming
/// the files refused, a `Limit` of kind "file_bytes" when the flow would pass `crate::MAX_FILE_BYTES`, `Bad` when flow.json would be gone or would not be
/// JSON, and with the error of `load` when the flow would not load (see `sound`), writing nothing.
pub fn apply(root: &Path, base: &Value, flow: &Value, mut changes: Vec<shelf::Change>) -> Result<()> {
    let _g = lock();
    let mut stale = Vec::new();
    for (rel, body) in changes.iter_mut() {
        check_rel(rel)?;
        let now = shelf::read(&root.join(rel.as_str())).ok();
        let was = now.as_deref().map(shelf::sha);
        if was.as_deref() == base[rel.as_str()].as_str() || was == body.as_deref().map(shelf::sha) { continue; }
        let read = |b: &Option<Vec<u8>>| b.as_deref().and_then(|b| serde_json::from_slice::<Value>(b).ok());
        match (rel == "flow.json").then(|| (read(body), read(&now))) {
            Some((Some(mine), Some(theirs))) => *body = joined(Some(flow), Some(&mine), Some(&theirs)).map(|v| pretty(&v).into_bytes()),
            _ => stale.push(rel.clone()),
        }
    }
    for (rel, body) in &changes { if body.is_some() && shelf::stat(&root.join(rel)).is_none() { check_new(rel)?; } }
    if let Some((_, body)) = changes.iter_mut().find(|c| c.0 == "flow.json") {
        let mut had = BTreeMap::new();
        if let Some(mut now) = shelf::read(&root.join("flow.json")).ok().and_then(|b| parsed(&b)).filter(Value::is_object) {
            each_version(&mut now, |v| if let (Some(i), Some(s)) = (v["id"].as_str(), v["state"].as_str()) { had.insert(i.to_string(), s.to_string()); });
        }
        *body = body.take().map(|b| undecided(b, |id| had.get(id).cloned()));
    }
    if !stale.is_empty() { return Err(Error::Conflict(format!("changed on the canvas since the copy was taken: {}; run the command again", stale.join(", ")))); }
    let new: u64 = changes.iter().filter_map(|c| c.1.as_ref()).map(|b| b.len() as u64).sum();
    let held: u64 = shelf::list(root)?.iter().map(|(_, s)| s.len).sum();
    if new.saturating_add(held) > crate::MAX_FILE_BYTES { return Err(Error::Limit { kind: "file_bytes", max: crate::MAX_FILE_BYTES, value: new.saturating_add(held) }); }
    let was = read(root).unwrap_or(Value::Null);
    let next = match changes.iter().find(|c| c.0 == "flow.json") {
        Some((_, b)) => b.as_deref().and_then(parsed).ok_or_else(|| Error::Bad("flow.json is not valid JSON".into()))?,
        None => was.clone(),
    };
    let sizes: std::collections::HashMap<PathBuf, Option<shelf::Stat>> = changes.iter().map(|(rel, b)| (canon(&root.join(rel)), b.as_ref().map(|b| shelf::Stat { len: b.len() as u64, ns: 0 }))).collect();
    let (whole, now) = (canon(root), self::held(&canon(root)));
    sound(&whole, &was, &next, &|p| sizes.get(p).copied().unwrap_or_else(|| now(p)))?;
    shelf::write_all(root, &changes)
}

/// Return an id for a new version labelled `label` of the flow in `folder`: the label in lowercase letters, digits and dashes,
/// with "-2", "-3" and so on after it while a screen, variant or decision of the flow or `seen`, which gets the id, has it.
pub fn free_id(folder: &Path, label: &str, seen: &mut HashSet<String>) -> Result<String> {
    let data = read(&canon(folder))?;
    let base: String = short_id(&crate::cli::slug(label));
    let id = (1..).map(|n| if n == 1 { base.clone() } else { format!("{base}-{n}") }).find(|id| !taken(&data, id) && !seen.contains(id)).unwrap_or(base.clone());
    seen.insert(id.clone());
    Ok(id)
}

/// Write `html` as version `id` of the flow at `root`, giving it `label` (its own kept when empty) and the parts of `size` (width, height) and the viewport
/// height `view_h` (see `window_height`) that are not None, or as a new screen when `id` is None, labelled `label` with an id made from it (see `free_id`) and 1440 x 900 unless
/// `size` says otherwise, and return the id. Every other field of the version is kept, its source and its base among them, and the page it had
/// goes to its history (see `log`) unless `html` is the same. Fail with `NotFound` when the flow has no version `id`, and with the error of `load`, changing nothing, when the flow would not load with it (see `sound`).
pub fn publish(root: &Path, id: Option<&str>, label: &str, size: (Option<i64>, Option<i64>), view_h: Option<f64>, html: &str) -> Result<String> {
    let new = match id { Some(i) => i.to_string(), None => free_id(root, label, &mut HashSet::new())? };
    edit(root, |data| {
        let was = data.clone();
        let file = if id.is_some() {
            let v = version(data, &new)?;
            if !label.is_empty() { v["label"] = json!(label); }
            if let Some(w) = size.0 { v["width"] = json!(w); }
            if let Some(h) = size.1 { v["height"] = json!(h); }
            if let Some(h) = view_h { v["viewport_height"] = json!(h); }
            let file = resolve(root, v["file"].as_str().unwrap_or(""))?;
            takes(&canon(root), &was, data, &file, html.len() as u64)?;
            if shelf::read(&file)? != html.as_bytes() {
                let page = keep_page(root, &file)?;
                log(root, data, &new, &page, None)?;
                sweep(root, data, &kept_pages(data));
            }
            file
        } else {
            if taken(data, &new) { return Err(Error::Conflict(format!("id '{new}' is taken"))); }
            let rel = format!("screens/{new}.html");
            let mut entry = json!({"id": new, "label": label, "file": rel, "width": size.0.unwrap_or(1440), "height": size.1.unwrap_or(900)});
            if let Some(h) = view_h { entry["viewport_height"] = json!(h); }
            push(data, "screens", entry);
            takes(&canon(root), &was, data, &root.join(&rel), html.len() as u64)?;
            if shelf::place(root).is_some() { root.join(rel) } else { target(root, &rel)? }
        };
        shelf::write(&file, html.as_bytes())
    })?;
    Ok(new)
}

/// Freeze version `id` of the flow in `folder` again and return the answer of `refresh` with its `id`: from `src` (see `source`),
/// kept as its new source without the text of its fill steps (see `untyped`), when given, else from the source it has, with `view_h` as its new viewport height when given and `typed` the fill steps
/// with that text (see `retyped`). Fail with `Bad` when the page could not be frozen and as
/// `refresh` does.
pub fn recapture(folder: &Path, id: &str, src: Option<&Value>, view_h: Option<f64>, state: Option<&str>, typed: &[Value]) -> Result<Value> {
    if src.is_some() || view_h.is_some() {
        edit(&canon(folder), |data| {
            let v = version(data, id)?;
            if let Some(s) = src { v["source"] = untyped(s); }
            if let Some(h) = view_h { v["viewport_height"] = json!(h); }
            Ok(())
        })?;
    }
    let mut out = refresh(folder, Some(id), state, typed)?;
    if let Some(e) = out["failed"][0]["error"].as_str() { return Err(Error::Bad(e.into())); }
    out["id"] = json!(id);
    Ok(out)
}

/// Return the text of flow.json of a new flow titled `title`: version 1, no screens and no edges.
pub fn blank(title: &str) -> String {
    pretty(&json!({"version": 1, "title": title, "screens": [], "edges": []}))
}

/// Return the text of flow.json for `data`: indented JSON with a line break at the end.
fn pretty(data: &Value) -> String {
    serde_json::to_string_pretty(data).unwrap_or_default() + "\n"
}

/// Return whether `e` says the file system cannot lock files: `Unsupported`, ERROR_INVALID_FUNCTION on Windows (what a
/// `\\wsl.localhost` share answers), or ENOLCK, ENOTSUP or EOPNOTSUPP on Unix.
fn unsupported(e: &std::io::Error) -> bool {
    #[cfg(windows)]
    let codes = [1];
    #[cfg(unix)]
    let codes = [libc::ENOLCK, libc::ENOTSUP, libc::EOPNOTSUPP];
    #[cfg(not(any(windows, unix)))]
    let codes: [i32; 0] = [];
    e.kind() == std::io::ErrorKind::Unsupported || e.raw_os_error().is_some_and(|c| codes.contains(&c))
}

/// The cross-process lock of a flow folder whose file system cannot lock files: the folder `.flow.lock.d` inside it, created
/// atomically by the one holder and removed when this value is dropped, whatever the holder's work ended with.
struct DirLock(PathBuf);

impl DirLock {
    /// How old (by modification time) a `.flow.lock.d` must be to count as left behind by a process that died holding it.
    const STALE: std::time::Duration = std::time::Duration::from_secs(30);

    /// Take the lock of `folder` by creating `folder`/.flow.lock.d, trying again every 50 ms while another holder has it and
    /// removing one older than `stale` first. On Windows a denied access counts as taken too, since a lock folder that is
    /// being deleted answers that until it is gone. After 10 s fail with the denied access when that is the last answer and
    /// with `Conflict` naming the folder otherwise; fail at once with any other error of creating it.
    fn take(folder: &Path, stale: std::time::Duration) -> Result<DirLock> {
        let dir = folder.join(".flow.lock.d");
        let t0 = std::time::Instant::now();
        loop {
            let denied = match std::fs::create_dir(&dir) {
                Ok(()) => return Ok(DirLock(dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
                Err(e) if cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied => Some(e),
                Err(e) => return Err(e.into()),
            };
            let age = std::fs::metadata(&dir).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            if age.is_some_and(|a| a > stale) {
                let _ = std::fs::remove_dir(&dir);
                continue;
            }
            if t0.elapsed() >= std::time::Duration::from_secs(10) {
                if let Some(e) = denied { return Err(e.into()); }
                return Err(Error::Conflict(format!("{} is locked by another command ({} has stayed for 10 s); run it again", folder.display(), dir.display())));
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

impl Drop for DirLock {
    /// Remove the `.flow.lock.d` folder, giving the lock up.
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.0);
    }
}

/// Create a new empty file next to `path`, named like it with a random part and the extension `ext` added
/// (`<name>.<random>.<ext>`), failing when that name already exists (a symbolic link included), and return its path.
pub(crate) fn fresh(path: &Path, ext: &str) -> Result<PathBuf> {
    let p = path.with_extension(format!("{:016x}.{ext}", rand::random::<u64>()));
    std::fs::OpenOptions::new().write(true).create_new(true).open(&p)?;
    Ok(p)
}

/// Return the parsed `folder`/flow.json; fail with `Bad` when it is missing (saying to run flow-init) or is not JSON.
pub(crate) fn read(folder: &Path) -> Result<Value> {
    let raw = shelf::text(&folder.join("flow.json")).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Error::Bad(format!("no flow.json in {}; run flow-init first", folder.display())),
        _ => Error::Bad(format!("cannot read flow.json: {e}")),
    })?;
    serde_json::from_str(&raw).map_err(|e| Error::Bad(format!("flow.json is not valid JSON: {e}")))
}

/// Find version `version_id` (a screen or one of its variants) in the flow `data` and return (screen index, variant index or
/// None for the screen itself); fail with `NotFound` when there is no such version.
fn find(data: &Value, version_id: &str) -> Result<(usize, Option<usize>)> {
    for (si, s) in items(data, "screens").iter().enumerate() {
        if s.get("id").and_then(Value::as_str) == Some(version_id) {
            return Ok((si, None));
        }
        if let Some(vi) = items(s, "variants").iter().position(|v| v.get("id").and_then(Value::as_str) == Some(version_id)) {
            return Ok((si, Some(vi)));
        }
    }
    Err(Error::NotFound(version_id.into()))
}

/// Return version `id` (see `find`) of the flow `data`, to change it.
fn version<'a>(data: &'a mut Value, id: &str) -> Result<&'a mut Value> {
    Ok(match find(data, id)? { (si, Some(i)) => &mut data["screens"][si]["variants"][i], (si, None) => &mut data["screens"][si] })
}

/// Return the HTML and the label of version `id` of the flow in `folder`, whose flow.json is `data` (see `read`), without checking the
/// rest of the flow as `load` does; fail with `NotFound` when there is no such version or its file cannot be served (see `resolve`).
pub(crate) fn page(folder: &Path, data: &Value, id: &str) -> Result<(String, String)> {
    let v = match find(data, id)? { (si, Some(i)) => &data["screens"][si]["variants"][i], (si, None) => &data["screens"][si] };
    Ok((shelf::text(&resolve(folder, v["file"].as_str().unwrap_or(""))?)?, v["label"].as_str().unwrap_or(id).to_string()))
}

/// Remove `x` and `y` from the object `v` when it is one.
fn strip(v: &mut Value) {
    if let Some(o) = v.as_object_mut() { o.remove("x"); o.remove("y"); }
}

/// Set the `title` of `folder`/flow.json to `title`, keeping every other field, with the atomic write of `edit`; fail with `Bad`
/// when flow.json cannot be read as JSON.
pub fn retitle(folder: &Path, title: &str) -> Result<()> {
    edit(folder, |data| { data["title"] = json!(title); Ok(()) })
}

/// Remove `x` and `y` from every screen, variant, decision and back-end node in `folder`/flow.json, so the canvas lays them all out
/// again, keeping every other field, with the atomic write of `edit`; fail with `Bad` when flow.json cannot be read as JSON.
pub fn unplace(folder: &Path) -> Result<()> {
    edit(folder, |data| {
        if let Some(screens) = data.get_mut("screens").and_then(Value::as_array_mut) {
            for s in screens.iter_mut() {
                strip(s);
                if let Some(vs) = s.get_mut("variants").and_then(Value::as_array_mut) { vs.iter_mut().for_each(strip); }
            }
        }
        if let Some(nodes) = data.get_mut("backend").and_then(|b| b.get_mut("nodes")).and_then(Value::as_array_mut) {
            nodes.iter_mut().for_each(strip);
        }
        if let Some(ds) = data.get_mut("decisions").and_then(Value::as_array_mut) { ds.iter_mut().for_each(strip); }
        Ok(())
    })
}

/// Set the `x` and `y` of the screen, variant or decision `version_id` in `folder`/flow.json, keeping every other field, with
/// the atomic write of `edit`; fail with `NotFound` when flow.json has no such version or decision and `Bad` when it cannot be
/// read as JSON.
pub fn place(folder: &Path, version_id: &str, x: &Value, y: &Value) -> Result<()> {
    edit(folder, |data| {
        if let Some(d) = data.get_mut("decisions").and_then(Value::as_array_mut)
            .and_then(|ds| ds.iter_mut().find(|d| d.get("id").and_then(Value::as_str) == Some(version_id))) {
            d["x"] = x.clone();
            d["y"] = y.clone();
            return Ok(());
        }
        let (si, vi) = find(data, version_id)?;
        let v = match vi { Some(i) => &mut data["screens"][si]["variants"][i], None => &mut data["screens"][si] };
        v["x"] = x.clone();
        v["y"] = y.clone();
        Ok(())
    })
}

/// Set the `x` and `y` of the back-end node `node_id` in `folder`/flow.json, keeping every other field, with the atomic write of
/// `edit`; fail with `NotFound` when flow.json has no such node and `Bad` when it cannot be read as JSON.
pub fn place_node(folder: &Path, node_id: &str, x: &Value, y: &Value) -> Result<()> {
    edit(folder, |data| {
        let n = data.get_mut("backend").and_then(|b| b.get_mut("nodes")).and_then(Value::as_array_mut)
            .and_then(|ns| ns.iter_mut().find(|n| n.get("id").and_then(Value::as_str) == Some(node_id)))
            .ok_or_else(|| Error::NotFound(node_id.into()))?;
        n["x"] = x.clone();
        n["y"] = y.clone();
        Ok(())
    })
}

/// Set the `width` of the screen or variant `version_id` in `folder`/flow.json, keeping every other field, with the atomic write
/// of `edit`; fail with `NotFound` when flow.json has no such version and `Bad` when it cannot be read as JSON.
pub fn resize(folder: &Path, version_id: &str, width: i64) -> Result<()> {
    edit(folder, |data| {
        let (si, vi) = find(data, version_id)?;
        let v = match vi { Some(i) => &mut data["screens"][si]["variants"][i], None => &mut data["screens"][si] };
        v["width"] = json!(width);
        Ok(())
    })
}

/// Set the `label` of the screen or variant `version_id` in `folder`/flow.json to `label`, keeping every other field, with the
/// atomic write of `edit`; fail with `NotFound` when flow.json has no such version and `Bad` when it cannot be read as JSON.
pub fn relabel(folder: &Path, version_id: &str, label: &str) -> Result<()> {
    edit(folder, |data| {
        let (si, vi) = find(data, version_id)?;
        let v = match vi { Some(i) => &mut data["screens"][si]["variants"][i], None => &mut data["screens"][si] };
        v["label"] = json!(label);
        Ok(())
    })
}

/// Return the brief of the screen or variant `version_id` in `folder`/flow.json as {brief: its `brief` text or "", links: its
/// `links` list or []}; fail with `NotFound` when flow.json has no such version and `Bad` when it cannot be read as JSON.
pub fn annotation(folder: &Path, version_id: &str) -> Result<Value> {
    let data = read(folder)?;
    let (si, vi) = find(&data, version_id)?;
    let v = match vi { Some(i) => &data["screens"][si]["variants"][i], None => &data["screens"][si] };
    Ok(json!({"brief": v["brief"].as_str().unwrap_or(""), "links": v.get("links").filter(|l| l.is_array()).cloned().unwrap_or(json!([]))}))
}

/// Apply `change` to the brief of the screen or variant `version_id` in `folder`/flow.json, {brief, links} as `annotation`
/// returns it, and store the result as that version's `brief` and `links`, dropping each that is empty, keeping every other
/// field, with the atomic write of `edit`; fail with `NotFound` when flow.json has no such version, `Bad` when it cannot be read
/// as JSON, and with the error of `change`, writing nothing then.
pub fn annotate(folder: &Path, version_id: &str, change: impl FnOnce(&mut Value) -> Result<()>) -> Result<()> {
    edit(folder, |data| {
        let (si, vi) = find(data, version_id)?;
        let v = match vi { Some(i) => &mut data["screens"][si]["variants"][i], None => &mut data["screens"][si] };
        let mut a = json!({"brief": v["brief"].as_str().unwrap_or(""), "links": v.get("links").filter(|l| l.is_array()).cloned().unwrap_or(json!([]))});
        change(&mut a)?;
        let Some(o) = v.as_object_mut() else { return Err(Error::Bad(format!("version '{version_id}' is not an object"))) };
        for k in ["brief", "links"] {
            let empty = a[k].as_str().is_some_and(str::is_empty) || a[k].as_array().is_some_and(Vec::is_empty);
            if empty { o.remove(k); } else { o.insert(k.into(), a[k].clone()); }
        }
        Ok(())
    })
}

/// Make `version_id` the chosen version of its screen in `folder`/flow.json by setting the screen's `chosen`, keeping every
/// other field, with the atomic write of `edit`; fail with `NotFound` when flow.json has no such version or its screen has no
/// variants, and `Bad` when it cannot be read as JSON.
pub fn choose(folder: &Path, version_id: &str) -> Result<()> {
    edit(folder, |data| {
        let (si, _) = find(data, version_id)?;
        if items(&data["screens"][si], "variants").is_empty() {
            return Err(Error::NotFound(version_id.into()));
        }
        data["screens"][si]["chosen"] = json!(version_id);
        if let Some(v) = version(data, version_id)?.as_object_mut() { v.remove("state"); }
        Ok(())
    })
}

/// Show the versions of the screen holding `version_id` in the flow at `folder` stacked ("stack") or side by side ("side"), kept
/// as the screen's `layout` in flow.json. Fail with `Bad` for another layout and `NotFound` when the flow has no such version or
/// its screen has no variants.
pub fn set_layout(folder: &Path, version_id: &str, layout: &str) -> Result<()> {
    if !matches!(layout, "stack" | "side") { return Err(Error::Bad("layout must be stack or side".into())); }
    edit(folder, |data| {
        let (si, _) = find(data, version_id)?;
        if items(&data["screens"][si], "variants").is_empty() {
            return Err(Error::NotFound(version_id.into()));
        }
        data["screens"][si]["layout"] = json!(layout);
        Ok(())
    })
}

/// Give version `id` of the flow at `folder` the display state `state`, kept as its `state` in flow.json: one of STATES, or
/// "active" to go back to the state its screen gives it (see `load`). In a screen with variants "chosen" chooses it (see
/// `choose`). Fail with `Bad` for another state and `NotFound` when the flow has no such version.
pub fn set_state(folder: &Path, id: &str, state: &str) -> Result<()> {
    if state != "active" && !STATES.contains(&state) { return Err(Error::Bad(format!("an artboard of a flow cannot be {state}"))); }
    if state == "chosen" {
        let data = read(folder)?;
        if !items(&data["screens"][find(&data, id)?.0], "variants").is_empty() { return choose(folder, id); }
    }
    edit(folder, |data| {
        let v = version(data, id)?;
        if state != "active" { v["state"] = json!(state); } else if let Some(o) = v.as_object_mut() { o.remove("state"); }
        Ok(())
    })
}

/// Approve the versions `ids` of the flow at `folder` in one write of flow.json, each getting its own `state` "approved" (see
/// `set_state`). Fail with `NotFound` when the flow lacks one of them, changing none.
pub fn approve(folder: &Path, ids: &[String]) -> Result<()> {
    edit(folder, |data| {
        for id in ids { version(data, id)?["state"] = json!("approved"); }
        Ok(())
    })
}

/// Take version `id` out of the flow at `folder` and return the ids that left it: a variant alone, or a screen with its variants
/// and the decisions asked after it; the arrows that touch any of them leave too, and, for a flow kept in the app, the HTML files
/// no other version shows. Fail with `NotFound` when the flow has no such version. A flow that does not load can lose a version too.
pub fn remove(folder: &Path, id: &str) -> Result<Vec<String>> {
    let root = canon(folder);
    let shown = |mut data: Value| -> BTreeMap<String, PathBuf> {
        let mut out = BTreeMap::new();
        each_version(&mut data, |v| if let (Some(id), Some(f)) = (v["id"].as_str(), v["file"].as_str()) { out.insert(id.to_string(), canon(&root.join(f))); });
        out
    };
    let was = shown(read(folder)?);
    let mut gone = vec![id.to_string()];
    edit(folder, |data| {
        let ids = |l: &[Value]| -> Vec<String> { l.iter().filter_map(|v| v["id"].as_str().map(String::from)).collect() };
        match find(data, id)? {
            (si, Some(vi)) => {
                let s = &mut data["screens"][si];
                if let Some(l) = s["variants"].as_array_mut() { l.remove(vi); }
                if s["chosen"] == id { if let Some(o) = s.as_object_mut() { o.remove("chosen"); } }
            }
            (si, None) => {
                gone.extend(ids(items(&data["screens"][si], "variants")));
                gone.extend(ids(&items(data, "decisions").iter().filter(|d| d["from"] == id).cloned().collect::<Vec<_>>()));
                if let Some(l) = data["screens"].as_array_mut() { l.remove(si); }
                let touches = |v: &Value| v.as_str().is_some_and(|x| gone.iter().any(|g| g == x));
                if let Some(l) = data.get_mut("decisions").and_then(Value::as_array_mut) { l.retain(|d| !touches(&d["id"])); }
                if let Some(l) = data.get_mut("edges").and_then(Value::as_array_mut) { l.retain(|e| !touches(&e["from"]) && !touches(&e["to"])); }
            }
        }
        Ok(())
    })?;
    if shelf::place(folder).is_some() {
        let left = shown(read(folder)?);
        let files = gone.iter().filter_map(|g| was.get(g)).filter(|p| !left.values().any(|q| q == *p));
        let drop: Vec<shelf::Change> = files.filter_map(|p| Some((p.strip_prefix(&root).ok()?.to_string_lossy().replace('\\', "/"), None))).collect();
        shelf::write_all(folder, &drop)?;
        let data = read(folder)?;
        sweep(folder, &data, &kept_pages(&data));
    }
    Ok(gone)
}

/// Return the id of the version whose page is the file `rel` of the flow in `folder`; None when no version shows it or the flow is invalid.
pub fn version_at(folder: &Path, rel: &str) -> Option<String> {
    let at = canon(&canon(folder).join(rel));
    load(folder).ok()?.files.into_iter().find(|(_, p)| *p == at).map(|(id, _)| id)
}

/// Return whether the file `rel` of the flow in `folder` can be one of its screens: flow.json names a file with its name, in any
/// folder and case, or cannot be read.
pub(crate) fn may_show(folder: &Path, rel: &str) -> bool {
    let last = |p: &str| p.rsplit(['/', '\\']).next().unwrap_or(p).to_lowercase();
    read(folder).map_or(true, |data| items(&data, "screens").iter().flat_map(|s| std::iter::once(s).chain(items(s, "variants")))
        .any(|v| v["file"].as_str().is_some_and(|f| last(f) == last(rel))))
}

/// Return (newest modification time in ns, file count) over the files under `folder` without the working files of `scratch`,
/// so any change to the flow, its screens or their shared assets shows as a different value and the lock or a staged file
/// does not; (0, 0) when the folder cannot be read.
pub fn signature(folder: &Path) -> (u128, usize) {
    match content(folder) {
        Ok(files) => (files.iter().map(|(_, ns)| *ns).max().unwrap_or(0), files.len()),
        Err(_) => (0, 0),
    }
}

/// Return the http(s) addresses that the page or stylesheet `text` still loads from the network, in order of appearance:
/// stylesheet and icon links, the sources of images, media and inputs, CSS `url()` and `@import`.
pub fn remote(text: &str) -> Vec<String> {
    static REL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)\brel\s*=\s*["']?[^"'>]*\b(stylesheet|icon)\b"#).unwrap());
    static HREF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)\bhref\s*=\s*["']?(https?://[^"'\s>]+)"#).unwrap());
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<link\b[^>]*>").unwrap());
    static MEDIA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<(?:img|source|video|image|input)\b[^>]*?\s(?:src|poster|href)\s*=\s*["']?(https?://[^"'\s>]+)|url\(\s*["']?(https?://[^"')\s]+)|@import\s+["'](https?://[^"'\s]+)"#).unwrap());
    let mut out: Vec<String> = LINK.find_iter(text).map(|t| t.as_str()).filter(|t| REL.is_match(t))
        .flat_map(|t| HREF.captures_iter(t).map(|c| c[1].to_string()).collect::<Vec<_>>()).collect();
    out.extend(MEDIA.captures_iter(text).filter_map(|c| c.get(1).or(c.get(2)).or(c.get(3)).map(|m| m.as_str().to_string())));
    out
}

/// Return whether `value` can be the id of a screen (see ID).
pub(crate) fn is_id(value: &str) -> bool {
    ID.is_match(value)
}

/// Fail with `Bad` unless `value` is a valid id of `what` (see ID).
fn valid(value: &str, what: &str) -> Result<()> {
    if is_id(value) { Ok(()) } else { Err(Error::Bad(format!("{what} id must match {}: '{value}'", ID.as_str()))) }
}

/// Return whether `id` names a screen, a variant or a decision of the flow `data`.
fn taken(data: &Value, id: &str) -> bool {
    items(data, "screens").iter().flat_map(|s| std::iter::once(s).chain(items(s, "variants"))).chain(items(data, "decisions"))
        .any(|v| v.get("id").and_then(Value::as_str) == Some(id))
}

/// Return the ids of the items of the list at `key` of `v`.
fn ids<'a>(v: &'a Value, key: &str) -> HashSet<&'a str> {
    items(v, key).iter().filter_map(|x| x.get("id").and_then(Value::as_str)).collect()
}

/// Return the first 30 characters of `id`, without a hyphen at the end, so an id made of two still fits the limit.
fn short_id(id: &str) -> String {
    id.chars().take(30).collect::<String>().trim_end_matches('-').to_string()
}

/// Return `id` after checking it is a valid id of `what` that is not in `seen`, or, when `id` is None, "<from>-<to>", each cut by `short_id`, followed
/// by -2, -3… until it is not in `seen`; fail with `Bad` for an invalid or taken `id`.
fn link_id(id: Option<&str>, seen: &HashSet<&str>, from: &str, to: &str, what: &str) -> Result<String> {
    if let Some(i) = id {
        valid(i, what)?;
        return if seen.contains(i) { Err(Error::Bad(format!("{what} id '{i}' is taken"))) } else { Ok(i.to_string()) };
    }
    let base = format!("{}-{}", short_id(from), short_id(to));
    let (mut out, mut n) = (base.clone(), 2);
    while seen.contains(out.as_str()) {
        out = format!("{base}-{n}");
        n += 1;
    }
    Ok(out)
}

/// Append `item` to the list at `key` of the object `v`, creating the list when it is missing.
fn push(v: &mut Value, key: &str, item: Value) {
    match v.get_mut(key).and_then(Value::as_array_mut) {
        Some(a) => a.push(item),
        None => v[key] = json!([item]),
    }
}

/// Return the `backend` section of the flow `data`, creating it and its `nodes`, `wires` and `steps` lists when missing.
fn back(data: &mut Value) -> &mut Value {
    if !data.get("backend").is_some_and(Value::is_object) { data["backend"] = json!({}); }
    let b = &mut data["backend"];
    for k in ["nodes", "wires", "steps"] {
        if !b.get(k).is_some_and(Value::is_array) { b[k] = json!([]); }
    }
    b
}

/// Create the new empty file next to `dest` where a new HTML for it is written before it replaces `dest`
/// (`<name>.<random>.tmp.html`, see `fresh`) and return its path.
pub(crate) fn staged(dest: &Path) -> Result<PathBuf> {
    fresh(dest, "tmp.html")
}

/// Return whether `p` is a symbolic link itself.
pub(crate) fn is_link(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

/// Return the path where the file `rel` of the flow whose canonical folder is `root` is written, creating its folder: fail with
/// `Bad` when that path is a symbolic link or its folder resolves outside `root`.
fn target(root: &Path, rel: &str) -> Result<PathBuf> {
    let dest = root.join(rel);
    if is_link(&dest) { return Err(Error::Bad(format!("{rel} is a symbolic link"))); }
    let parent = dest.parent().unwrap_or(root);
    std::fs::create_dir_all(parent)?;
    if !canon(parent).starts_with(root) { return Err(Error::Bad(format!("{rel} is outside the flow folder"))); }
    Ok(dest)
}

/// Return whether `u` is an http or https address.
fn web(u: &str) -> bool {
    let l = u.to_ascii_lowercase();
    l.starts_with("http://") || l.starts_with("https://")
}

/// Return why the page of `src` (see `source`) is not frozen: its `url` or one of its `before` addresses is not http or https;
/// None when it may be frozen.
fn refused(src: &Value) -> Option<String> {
    let url = src["url"].as_str().unwrap_or("");
    if !web(url) { return Some(format!("only http and https pages are frozen: {url}")); }
    items(src, "before").iter().map(|b| b.as_str().unwrap_or("")).find(|b| !web(b))
        .map(|b| format!("only http and https pages are visited before freezing: {b}"))
}

/// Create `folder` (and its parents) with a flow.json holding version 1, `title`, no screens and no edges, and return
/// {flow: the folder's absolute path, title}; fail with `Bad` when the folder already has a flow.json.
pub fn init(folder: &Path, title: &str) -> Result<Value> {
    std::fs::create_dir_all(folder)?;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(folder.join("flow.json")).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => Error::Bad(format!("{} already has a flow.json", folder.display())),
        _ => e.into(),
    })?;
    std::io::Write::write_all(&mut f, blank(title).as_bytes())?;
    Ok(json!({"flow": canon(folder).to_string_lossy(), "title": title}))
}

/// Return how a version frozen from `url` at `width` px is taken again by `refresh`: {url, width} and each of `before`,
/// `steps` (AnySnap's {"click"}, {"wait"}, {"fill"} and {"select"} steps, in order) and `state` that is given.
pub fn source(url: &str, width: i64, before: &[String], steps: &[Value], state: Option<&str>) -> Value {
    let mut s = json!({"url": url, "width": width});
    if !before.is_empty() { s["before"] = json!(before); }
    if !steps.is_empty() { s["steps"] = json!(steps); }
    if let Some(v) = state.filter(|v| !v.is_empty()) { s["state"] = json!(v); }
    s
}

/// Return the AnySnap steps of `v` (a page of a `--pages` list, a flow `source` or an artboard's recipe), in order: its
/// `steps` list when it has one, else a {"click"} step for each of its older `click` (a list or one text) followed by a
/// {"wait"} step for its older `wait` (one text or a list). Entries that are not {"click": text}, {"wait": text},
/// {"fill": {selector, value}} or {"select": {selector, value}} (a selector with text, a value with text or empty) are left out,
/// except a {"fill": {selector}} as `untyped` keeps it, whose text is still to give (see `retyped` and `untold`).
pub fn steps_of(v: &Value) -> Vec<Value> {
    let texts = |k: &str| -> Vec<Value> {
        match &v[k] {
            Value::String(t) if !t.is_empty() => vec![json!({k: t})],
            Value::Array(a) => a.iter().filter_map(|x| x.as_str()).filter(|t| !t.is_empty()).map(|t| json!({k: t})).collect(),
            _ => Vec::new(),
        }
    };
    match v["steps"].as_array() {
        Some(a) => a.iter().filter(|s| s.as_object().is_some_and(|o| o.len() == 1 && (
            ["click", "wait"].iter().any(|k| o.get(*k).is_some_and(|t| t.as_str().is_some_and(|t| !t.is_empty())))
            || ["fill", "select"].iter().any(|k| o.get(*k).is_some_and(|t| t["selector"].as_str().is_some_and(|t| !t.is_empty()) && (t["value"].is_string() || *k == "fill" && t["value"].is_null())))))).cloned().collect(),
        None => [texts("click"), texts("wait")].concat(),
    }
}

/// Return why the AnySnap steps `steps` cannot run: they have a fill step without the text to type, named by its selector. None when they can.
pub fn untold(steps: &[Value]) -> Option<String> {
    let miss: Vec<&str> = steps.iter().filter(|s| s["fill"].is_object() && !s["fill"]["value"].is_string()).filter_map(|s| s["fill"]["selector"].as_str()).collect();
    (!miss.is_empty()).then(|| format!("this page was frozen with text typed in a form, and that text is not kept: give it again with {}", miss.iter().map(|s| format!("--fill \"{s}=<text>\"")).collect::<Vec<_>>().join(" ")))
}

/// Return the AnySnap steps of `src`, a `source` or a recipe that was kept (see `steps_of`), with the text of each fill step taken from the fill steps of
/// `typed` with the same selector, in order, the last one serving the steps that are left; a text kept in `src` is never used. Fail with what `untold` says
/// when a step gets none.
pub fn retyped(src: &Value, typed: &[Value]) -> std::result::Result<Vec<Value>, String> {
    let mut used: BTreeMap<String, usize> = BTreeMap::new();
    let mut steps = steps_of(src);
    for s in steps.iter_mut().filter(|s| s["fill"].is_object()) {
        let sel = s["fill"]["selector"].as_str().unwrap_or("").to_string();
        let given: Vec<&Value> = typed.iter().map(|t| &t["fill"]).filter(|f| f["selector"] == sel.as_str() && f["value"].is_string()).collect();
        let n = used.entry(sel.clone()).or_insert(0);
        let text = given.get(*n).or(given.last()).map_or(Value::Null, |f| f["value"].clone());
        *n += 1;
        s["fill"] = json!({"selector": sel, "value": text});
    }
    untold(&steps).map_or(Ok(steps), Err)
}

/// Return whether the steps `given` only give again the texts of `src`: each is a fill step whose selector a fill step of `src` has. True for no steps.
pub fn only_retypes(src: &Value, given: &[Value]) -> bool {
    let own = steps_of(src);
    given.iter().all(|g| g["fill"].is_object() && own.iter().any(|s| s["fill"].is_object() && s["fill"]["selector"] == g["fill"]["selector"]))
}

/// Freeze each (source, out, viewport height or None) of `jobs` (see `source` and `window_height`) whose addresses are http or https (see `refused`) with one AnySnap run
/// (see `crate::cli::snapshot_batch`), each stylesheet of the page head going to its own file in the folder shared/ of the flow
/// whose canonical folder is `root` and each font and image the page loads to its own file in shared/assets/, linked by
/// relative path, and return in order the warnings of a page frozen into its out file (see `crate::cli::snap_warnings`, read
/// from the page and the stylesheets AnySnap wrote for it) or why the page was refused or failed, whose out file is removed. Fail with `Bad`, freezing nothing, when shared/ or shared/assets/ is a symbolic link or resolves
/// outside `root`. `each` is called with the index in `jobs` and the answer of each page as soon as AnySnap reports it.
fn freeze(root: &Path, jobs: &[(&Value, PathBuf, (Option<f64>, i64))], each: &mut dyn FnMut(usize, &std::result::Result<Vec<String>, String>)) -> Result<Vec<std::result::Result<Vec<String>, String>>> {
    let shared = root.join("shared");
    for (d, name) in [(shared.clone(), "shared"), (shared.join("assets"), "shared/assets")] {
        if is_link(&d) { return Err(Error::Bad(format!("{name} is a symbolic link"))); }
        std::fs::create_dir_all(&d)?;
        if !canon(&d).starts_with(root) { return Err(Error::Bad("shared/ is outside the flow folder".into())); }
    }
    let mut out: Vec<std::result::Result<Vec<String>, String>> = jobs.iter().map(|(s, ..)| refused(s).or_else(|| untold(&steps_of(s))).map_or(Ok(Vec::new()), Err)).collect();
    let run: Vec<usize> = (0..jobs.len()).filter(|i| out[*i].is_ok()).collect();
    if !run.is_empty() {
        let specs: Vec<Value> = run.iter().map(|&i| { let (s, o, _) = &jobs[i]; json!({"url": s["url"], "out": o.to_string_lossy(), "width": s["width"].as_i64().unwrap_or(1440),
            "maxAssetKb": 2048, "cssDir": shared.to_string_lossy(), "assetDir": shared.join("assets").to_string_lossy(), "state": s["state"],
            "before": s.get("before").cloned().unwrap_or(json!([])), "steps": steps_of(s)}) }).collect();
        crate::cli::snapshot_batch(&specs, &mut |n, r| {
            let i = run[n];
            out[i] = if !r["error"].is_null() {
                Err(r["message"].as_str().or(r["error"].as_str()).unwrap_or("the page could not be frozen").to_string())
            } else {
                let mut text = std::fs::read_to_string(&jobs[i].1).unwrap_or_default();
                for c in r["css"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                    text += &format!("<style>{}</style>", std::fs::read_to_string(c).unwrap_or_default());
                }
                Ok(crate::cli::snap_warnings(r, &text, jobs[i].0["url"].as_str().unwrap_or(""), jobs[i].2.0, Some((jobs[i].0["width"].as_i64().unwrap_or(1440), jobs[i].2.1))))
            };
            each(i, &out[i]);
        });
    }
    for (o, (_, p, _)) in out.iter().zip(jobs) {
        if o.is_err() { let _ = std::fs::remove_file(p); }
    }
    Ok(out)
}

pub enum Import<'a> {
    Page(&'a [String]),
    Failed(&'a str, &'a str),
    Captured,
}

pub enum Html<'a> {
    File(&'a Path),
    Url(Value),
}

/// Add a version to the flow in `folder` and return its flow.json entry {id, label, file, width, height, source}, with the
/// `warnings` of the frozen page (see `freeze`) for `Html::Url` and `images`, the result of `crate::images::extract_images` run on
/// the whole flow afterwards (or {error}), and `commit`, the commit link a frozen version got (see `link_commit`): screen `id`
/// labelled `label` of `size` (width, height) when `screen` is None, else a variant of screen `screen`, without a size (it takes
/// its screen's), with the viewport height `view_h` when given (see `window_height`). `html` is `Html::File` with a file to copy, or `Html::Url` with the `source` of a page to freeze (http or
/// https only). Its HTML goes to screens/<id>.html or variants/<id>.html: it is copied or frozen into a new staged file (see
/// `staged`; stylesheets into shared/) that is renamed over it under the lock of `edit`; only a frozen version has `source`, for
/// `refresh`, without the text of its fill steps (see `untyped`). Fail with `Bad`, leaving flow.json as it was, for an unknown `screen`, an invalid id, an id taken by a screen,
/// variant or decision, a missing file, a page that is refused or could not be frozen, or a destination that is a symbolic
/// link or lies outside the folder (see `target`).
pub fn add_version(folder: &Path, screen: Option<&str>, id: &str, label: &str, size: (i64, i64), view_h: Option<f64>, html: Html) -> Result<Value> {
    let root = canon(folder);
    let what = if screen.is_some() { "variant" } else { "screen" };
    let fits = |data: &Value| -> Result<()> {
        if let Some(s) = screen.filter(|s| !ids(data, "screens").contains(s)) { return Err(Error::Bad(format!("no screen '{s}'"))); }
        valid(id, what)?;
        if taken(data, id) { Err(Error::Bad(format!("id '{id}' is taken"))) } else { Ok(()) }
    };
    fits(&read(&root)?)?;
    let rel = format!("{what}s/{id}.html");
    let mut entry = json!({"id": id, "label": label, "file": rel});
    if screen.is_none() { entry["width"] = json!(size.0); entry["height"] = json!(size.1); }
    if let Some(h) = view_h { entry["viewport_height"] = json!(h); }
    if let Html::File(f) = &html { if !f.is_file() { return Err(Error::Bad(format!("file not found: {}", f.display()))); } }
    let dest = target(&root, &rel)?;
    let tmp = staged(&dest)?;
    let mut warned = None;
    let filled = match &html {
        Html::File(f) => std::fs::copy(f, &tmp).map(|_| ()).map_err(Error::from),
        Html::Url(src) => match freeze(&root, &[(src, tmp.clone(), (view_h, size.1))], &mut |_, _| {}) {
            Ok(r) => match r.into_iter().next().unwrap_or(Ok(Vec::new())) { Err(e) => Err(Error::Bad(e)), Ok(w) => { entry["source"] = untyped(src); warned = Some(w); Ok(()) } },
            Err(e) => Err(e),
        },
    };
    let done = filled.and_then(|_| edit(&root, |data| {
        fits(data)?;
        if is_link(&dest) { return Err(Error::Bad(format!("{rel} is a symbolic link"))); }
        let was = data.clone();
        match screen {
            None => push(data, "screens", entry.clone()),
            Some(s) => {
                let sc = data.get_mut("screens").and_then(Value::as_array_mut)
                    .and_then(|l| l.iter_mut().find(|x| x.get("id").and_then(Value::as_str) == Some(s)))
                    .ok_or_else(|| Error::Bad(format!("no screen '{s}'")))?;
                push(sc, "variants", entry.clone());
            }
        }
        takes(&root, &was, data, &dest, std::fs::metadata(&tmp)?.len())?;
        std::fs::rename(&tmp, &dest)?;
        Ok(())
    }));
    if done.is_err() { let _ = std::fs::remove_file(&tmp); }
    if let Some(w) = warned { entry["warnings"] = json!(w); }
    done?;
    entry["images"] = shared_images(&root);
    if matches!(html, Html::Url(_)) {
        report_base(&root, &[json!(id)], &mut entry);
        if let Some(l) = link_commit(&root, &cwd(), &[json!(id)]) { entry["commit"] = l; }
    }
    Ok(entry)
}

/// Give each page of `pages` ({width?, height?}, 1440 x 900 without them) its `x` and `y` on a flow in `folder` that has no screen yet:
/// rows of three, in order, each row as tall as its tallest page. Leaves the list as it is when the flow has a screen, flow.json cannot be read or `pages` is not a
/// list of objects; a page that comes with an `x` keeps its place.
pub fn arrange(folder: &Path, pages: &mut Value) {
    const GAP: (i64, i64) = (144, 360);
    let Some(list) = pages.as_array_mut().filter(|l| l.iter().all(Value::is_object)) else { return };
    if !read(&canon(folder)).is_ok_and(|d| items(&d, "screens").is_empty()) { return; }
    let size = |p: &Value, k: &str, or: i64| p[k].as_i64().filter(|n| *n > 0).unwrap_or(or);
    let mut y = 0;
    for row in list.chunks_mut(3) {
        let (mut x, tall) = (0, row.iter().map(|p| size(p, "height", 900)).max().unwrap_or(0));
        for p in row {
            let w = size(p, "width", 1440);
            if p["x"].is_null() { p["x"] = json!(x); p["y"] = json!(y); }
            x += w + GAP.0;
        }
        y += tall + GAP.1;
    }
}

/// Freeze every page of `pages` ({id, label, url, width?, height?, x?, y?, steps?}, or the older wait? and click? (see `steps_of`); http or https only) with one AnySnap run,
/// after loading the saved session `state` and visiting each `before` URL, and add each page that froze as a screen of the flow in `folder`, in
/// the order of `pages`: its HTML in screens/<id>.html, the head stylesheets in shared/ and its fonts and images in shared/assets/, 1440 x 900 unless the page gives its
/// size, at `x` and `y` when it has both (see `arrange`), its `source` kept for `refresh`, without the text of its fill steps (see `untyped`), and the page as it was frozen kept as its base (see `keep_page`). Each page is added as soon as
/// AnySnap reports it, before the later pages of the list that are already there, and `told` hears of each step: `Page` with the paths of the screen file and the base of an added page, `Failed` with the id of a
/// screen whose page could not be added and why, and `Captured` once every page was reported. Once every page was
/// reported, move the images repeated across the screens into shared/assets/ (see
/// `crate::images::extract_images`) and the blocks repeated across them into parts (see `extract_parts`).
/// Return {imported: [screen entries, each with the `warnings` of its page (see `freeze`)], failed: [{id, error}], images: the
/// result of `extract_images` or {error}, extracted: the
/// result of `extract_parts` or {error}, base: {error} when the base of a page could not be kept, commit: the commit link the screens got, when they got one (see `link_commit`)}; a page that failed is left out, and the ones
/// before it stay. Fail with `Bad`, freezing nothing, when flow.json is missing, `pages` is not a list of objects with text id,
/// label and url, an id is invalid, repeated or taken by a screen, variant or decision, or a destination or shared/ is a
/// symbolic link or lies outside the folder.
pub fn import(folder: &Path, pages: &Value, before: &[String], state: Option<&str>, told: &mut dyn FnMut(Import)) -> Result<Value> {
    let root = canon(folder);
    let data = read(&root)?;
    let list = pages.as_array().filter(|a| a.iter().all(|p| p["id"].is_string() && p["label"].is_string() && p["url"].is_string()))
        .ok_or_else(|| Error::Bad("--pages must be a JSON list of {id, label, url, width?, height?, steps?}".into()))?;
    let mut seen = HashSet::new();
    for id in list.iter().filter_map(|p| p["id"].as_str()) {
        valid(id, "screen")?;
        if taken(&data, id) || !seen.insert(id) { return Err(Error::Bad(format!("id '{id}' is taken"))); }
    }
    let entries: Vec<Value> = list.iter().map(|p| {
        let w = p["width"].as_i64().filter(|n| *n > 0).unwrap_or(1440);
        let mut e = json!({"id": p["id"], "label": p["label"], "file": format!("screens/{}.html", p["id"].as_str().unwrap_or("")), "width": w,
               "height": p["height"].as_i64().filter(|n| *n > 0).unwrap_or(window_height(None, w) as i64),
               "source": source(p["url"].as_str().unwrap_or(""), w, before, &steps_of(p), state)});
        if p["x"].is_number() && p["y"].is_number() { e["x"] = p["x"].clone(); e["y"] = p["y"].clone(); }
        e
    }).collect();
    let dests: Vec<PathBuf> = entries.iter().map(|e| target(&root, e["file"].as_str().unwrap_or(""))).collect::<Result<_>>()?;
    let mut jobs: Vec<(&Value, PathBuf, (Option<f64>, i64))> = Vec::new();
    for (e, d) in entries.iter().zip(&dests) {
        match staged(d) {
            Ok(t) => jobs.push((&e["source"], t, (None, e["height"].as_i64().unwrap_or(900)))),
            Err(x) => { for (_, t, _) in &jobs { let _ = std::fs::remove_file(t); } return Err(x); }
        }
    }
    let (mut lost, mut unkept) = (BTreeMap::new(), None);
    let frozen = freeze(&root, &jobs, &mut |i, got| {
        let id = entries[i]["id"].as_str().unwrap_or("");
        if let Err(x) = got { return told(Import::Failed(id, x)); }
        let (e, tmp, dest, file) = (&entries[i], &jobs[i].1, &dests[i], entries[i]["file"].as_str().unwrap_or(""));
        let mut paths = vec![file.to_string()];
        let landed = edit(&root, |data| {
            if taken(data, id) { return Err(Error::Bad(format!("id '{id}' is taken"))); }
            if is_link(dest) { return Err(Error::Bad(format!("{file} is a symbolic link"))); }
            let mut entry = untyped(e);
            let mut next = data.clone();
            push(&mut next, "screens", entry.clone());
            takes(&root, data, &next, dest, std::fs::metadata(tmp)?.len())?;
            std::fs::rename(tmp, dest)?;
            match keep_page(&root, dest) {
                Ok(rel) => { entry["base"] = json!(rel); paths.push(rel); }
                Err(x) => unkept = Some(x.to_string()),
            }
            push(data, "screens", entry);
            if let Some(l) = data["screens"].as_array_mut() {
                if let Some(at) = l.iter().position(|s| entries[i + 1..].iter().any(|e| e["id"] == s["id"])) { l[at..].rotate_right(1); }
            }
            Ok(())
        });
        match landed {
            Ok(()) => told(Import::Page(&paths)),
            Err(x) => { let _ = std::fs::remove_file(tmp); told(Import::Failed(id, &x.to_string())); lost.insert(i, x.to_string()); }
        }
    });
    let frozen = match frozen {
        Ok(r) => r,
        Err(x) => { for (_, t, _) in &jobs { let _ = std::fs::remove_file(t); } return Err(x); }
    };
    let (mut imported, mut failed) = (Vec::new(), Vec::new());
    for (i, (e, got)) in entries.iter().zip(frozen).enumerate() {
        match (got, lost.remove(&i)) {
            (Ok(w), None) => { let mut shown = untyped(e); shown["warnings"] = json!(w); imported.push(shown); }
            (Err(m), _) | (_, Some(m)) => failed.push(json!({"id": e["id"], "error": m})),
        }
    }
    told(Import::Captured);
    let (images, parts) = (shared_images(&root), extracted(&root));
    let ids: Vec<Value> = imported.iter().map(|e| e["id"].clone()).collect();
    let mut out = json!({"imported": imported, "failed": failed, "images": images, "extracted": parts});
    if let Some(e) = unkept { out["base"] = json!({"error": e}); }
    if let Some(l) = link_commit(&root, &cwd(), &ids) { out["commit"] = l; }
    Ok(out)
}

/// Return (path in the flow folder, text) of the stylesheet `href` of a page whose addresses start from the folder `dir` of the
/// flow whose canonical folder is `root`; None when it is not a readable file inside the folder.
fn stylesheet(root: &Path, dir: &Path, href: &str) -> Option<(String, String)> {
    let p = canon(&dir.join(href.split(['?', '#']).next().unwrap_or(href)));
    let rel = p.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/");
    Some((rel, shelf::text(&p).ok()?))
}

/// Return the page of version file `file` of the flow whose canonical folder is `root` as the canvas shows it: its HTML with its
/// parts placed (see `assemble`), its stylesheets and the range of each part in it.
fn page_of(root: &Path, file: &Path) -> Result<crate::changes::Page> {
    let src = shelf::text(file)?;
    let html = assemble(root, &src).0;
    let mut parts = Vec::new();
    for c in PART.captures_iter(&src) {
        let Some(m) = c.get(0) else { continue };
        let at = assemble(root, &src[..m.start()]).0.len()..assemble(root, &src[..m.end()]).0.len();
        if let Ok(body) = read_part(root, &c[1]) { spans(root, &body, &html, at.clone(), MAX_NEST, &mut parts); }
        parts.push((at, c[1].to_string()));
    }
    Ok(crate::changes::Page { sheets: crate::changes::sheets(&html, &|h| stylesheet(root, file.parent()?, h)), html, parts })
}

/// Return the files that keep version file `file` of the flow whose canonical folder is `root` as the canvas shows it now, as (path in
/// the flow, text), the page last: the page, with its parts placed, is base/<first 16 hex digits of its SHA-256>.html and each stylesheet it
/// links base/<the same of the stylesheet>.css, which the page links instead, by an address that holds in screens/ too.
fn as_kept(root: &Path, file: &Path) -> Result<Vec<(String, String)>> {
    let hash = |t: &str| shelf::sha(t.as_bytes())[..16].to_string();
    let page = page_of(root, file)?;
    let html = crate::changes::relink(&page.html, &|h| stylesheet(root, file.parent()?, h).map(|(_, css)| format!("../base/{}.css", hash(&css))));
    let mut out: Vec<(String, String)> = page.sheets.into_iter().filter(|s| s.file.is_some()).map(|s| (format!("base/{}.css", hash(&s.css)), s.css)).collect();
    out.push((format!("base/{}.html", hash(&html)), html));
    Ok(out)
}

/// Write version file `file` of the flow whose canonical folder is `root`, as the canvas shows it now, to base/ (see `as_kept`) and return
/// the path of the page in the flow. A file with that name is reused, so equal pages and stylesheets are kept once. Fail with `Bad` when
/// base/ is a symbolic link or lies outside the folder.
fn keep_page(root: &Path, file: &Path) -> Result<String> {
    let mut page = String::new();
    for (rel, body) in as_kept(root, file)? {
        let dest = if shelf::place(root).is_some() { root.join(&rel) } else { target(root, &rel)? };
        if shelf::stat(&dest).is_none() { shelf::write(&dest, body.as_bytes())?; }
        page = rel;
    }
    Ok(page)
}

/// Return the pages of base/ that the versions of flow.json `data` name, as their base or in their history.
fn kept_pages(data: &Value) -> HashSet<String> {
    items(data, "screens").iter().flat_map(|s| std::iter::once(s).chain(items(s, "variants")))
        .flat_map(|v| std::iter::once(&v["base"]).chain(items(v, "history").iter().map(|h| &h["page"]))).filter_map(|p| p.as_str().map(String::from)).collect()
}

/// Delete the files `keep_page` wrote to base/ of the flow at `root`, whose flow.json is `data`, that nothing needs: the pages that are not
/// in `used` and, once one of them goes, the stylesheets that no page left there nor any screen names. A file that cannot be deleted stays.
fn sweep(root: &Path, data: &Value, used: &HashSet<String>) {
    let ours = |n: &str| n.split_once('.').is_some_and(|(h, x)| h.len() == 16 && h.chars().all(|c| c.is_ascii_hexdigit()) && (x == "html" || x == "css"));
    let held: Vec<String> = shelf::list(&root.join("base")).unwrap_or_default().into_iter()
        .filter_map(|(p, _)| Some(p.strip_prefix(root.join("base")).ok()?.to_string_lossy().into_owned())).filter(|n| ours(n)).collect();
    let (pages, sheets): (Vec<String>, Vec<String>) = held.into_iter().partition(|n| n.ends_with(".html"));
    let mut gone: Vec<String> = pages.into_iter().map(|n| format!("base/{n}")).filter(|rel| !used.contains(rel)).collect();
    if gone.is_empty() { return; }
    if !sheets.is_empty() {
        let shown = items(data, "screens").iter().flat_map(|s| std::iter::once(s).chain(items(s, "variants"))).filter_map(|v| v["file"].as_str());
        let texts: Vec<String> = used.iter().map(String::as_str).chain(shown).filter_map(|rel| shelf::text(&resolve(root, rel).ok()?).ok()).collect();
        gone.extend(sheets.iter().filter(|n| !texts.iter().any(|t| t.contains(*n))).map(|n| format!("base/{n}")));
    }
    for rel in gone { let _ = shelf::write_all(root, &[(rel, None)]); }
}

/// Keep versions `ids` of the flow whose canonical folder is `root` as they are now as their base, what `changes` compares them
/// with (see `keep_page`): the version's `base` in flow.json names the page. A file of base/ that no version named (see
/// `kept_pages`), before or after this call, is deleted. Fail with `Bad` when the flow is invalid (see `load`) and as `keep_page`
/// does.
fn keep_base(root: &Path, ids: &[Value]) -> Result<()> {
    if ids.is_empty() { return Ok(()); }
    edit(root, |data| {
        let fl = load(root)?;
        let mut used = kept_pages(data);
        for id in ids.iter().filter_map(Value::as_str) {
            let Some(file) = fl.files.get(id) else { continue };
            let rel = keep_page(root, file)?;
            version(data, id)?["base"] = json!(rel);
        }
        used.extend(kept_pages(data));
        sweep(root, data, &used);
        Ok(())
    })
}

/// Keep the page that each version `ids` of the flow whose canonical folder is `root` shows now, and return [{id, page, changes}]: `page` is
/// its file in base/ (see `keep_page`) and `changes` what was edited since it was frozen (see `changes`), empty for a version without a base.
fn keep_shown(root: &Path, ids: &[&str]) -> Result<Vec<Value>> {
    let fl = load(root)?;
    let mut out = Vec::new();
    for id in ids {
        let list = changes(root, id).ok().map(|c| c["changes"].clone()).filter(Value::is_array).unwrap_or(json!([]));
        out.push(json!({"id": id, "page": keep_page(root, &fl.files[*id])?, "changes": list}));
    }
    Ok(out)
}

/// Add `page`, a file of base/ (see `keep_page`), to the `history` of version `id` in the flow.json `data` of the flow at `root`, as {page, at:
/// the time now in ISO 8601, changes: how many, when given}, oldest first, unless it is the last one there. The history keeps as many as a
/// loose artboard does (`MAX_VERSIONS`), and those of the whole flow MAX_HISTORY_BYTES (see `trim`).
fn log(root: &Path, data: &mut Value, id: &str, page: &str, changes: Option<usize>) -> Result<()> {
    let v = version(data, id)?;
    if items(v, "history").last().is_some_and(|h| h["page"] == page) { return Ok(()); }
    let at = crate::cli::iso(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()));
    let mut entry = json!({"page": page, "at": at});
    if let Some(n) = changes { entry["changes"] = json!(n); }
    push(v, "history", entry);
    if let Some(l) = v["history"].as_array_mut() { l.drain(..l.len().saturating_sub(crate::store::MAX_VERSIONS as usize)); }
    let sizes = shelf::list(&root.join("base")).unwrap_or_default().into_iter()
        .filter_map(|(p, s)| Some((format!("base/{}", p.strip_prefix(root.join("base")).ok()?.to_string_lossy()), s.len))).collect();
    trim(data, id, &sizes, MAX_HISTORY_BYTES);
    Ok(())
}

/// Take out of the histories of the flow.json `data` the oldest pages, of any version, past `max` bytes in all, `sizes` giving the bytes of each
/// page. The last page of version `id` always stays.
fn trim(data: &mut Value, id: &str, sizes: &BTreeMap<String, u64>, max: u64) {
    let mut all: Vec<(String, bool, String)> = Vec::new();
    each_version(data, |v| {
        let l = items(v, "history");
        all.extend(l.iter().enumerate().map(|(i, h)| (str_or(h, "at", ""), v["id"] == id && i + 1 == l.len(), str_or(h, "page", ""))));
    });
    all.sort_by(|a, b| (b.1, &b.0).cmp(&(a.1, &a.0)));
    let mut held = 0;
    let gone: HashSet<(String, String)> = all.into_iter().filter_map(|(at, last, page)| {
        held += sizes.get(&page).copied().unwrap_or(0);
        (held > max && !last).then_some((at, page))
    }).collect();
    if gone.is_empty() { return; }
    each_version(data, |v| if let Some(l) = v.get_mut("history").and_then(Value::as_array_mut) {
        l.retain(|h| !gone.contains(&(str_or(h, "at", ""), str_or(h, "page", ""))));
    });
}

/// Add each page of `kept` (see `keep_shown`) to the history of its version of the flow at `root` (see `log`), unless the version still shows it.
fn remember(root: &Path, kept: &[Value]) -> Result<()> {
    if kept.is_empty() { return Ok(()); }
    edit(root, |data| {
        for k in kept {
            let (id, page) = (k["id"].as_str().unwrap_or(""), k["page"].as_str().unwrap_or(""));
            let file = resolve(root, version(data, id)?["file"].as_str().unwrap_or(""))?;
            if as_kept(root, &file)?.last().is_some_and(|(rel, _)| rel == page) { continue; }
            log(root, data, id, page, k["changes"].as_array().map(Vec::len))?;
        }
        Ok(())
    })
}

/// Return {screen, history} for version `id` of the flow at `folder`: the pages it had before a publish or a new capture replaced each one
/// (see `publish` and `refresh`), [{page, at, changes}] oldest first, `changes` only for one a capture replaced. Fail with `NotFound` when the flow has no such version.
pub fn history(folder: &Path, id: &str) -> Result<Value> {
    let mut data = read(&canon(folder))?;
    Ok(json!({"screen": id, "history": items(version(&mut data, id)?, "history")}))
}

/// Keep versions `ids` as their base (see `keep_base`), putting {error} in `base` of the answer `out` when it fails.
fn report_base(root: &Path, ids: &[Value], out: &mut Value) {
    if let Err(e) = keep_base(root, ids) { out["base"] = json!({"error": e.to_string()}); }
}

/// Return {screen, base, changes}: what changed in version `id` of the flow in `folder` since it was last frozen from the
/// running system, `base` being the file it is compared with (see `keep_base`; a variant without one is compared with the base
/// of its screen) and `changes` the list of `crate::changes::between`, empty when nothing changed. Fail with `NotFound` when the
/// flow has no version `id`, and with `Bad` when the flow is invalid (see `load`), the version has no base (it was added from a
/// file, or no base was kept when it was frozen) or its base file is missing.
pub fn changes(folder: &Path, id: &str) -> Result<Value> {
    let root = canon(folder);
    let fl = load(&root).map_err(|e| Error::Bad(format!("invalid flow: {e}")))?;
    let data = read(&root)?;
    let (si, vi) = find(&data, id)?;
    let screen = &data["screens"][si];
    let rel = vi.and_then(|i| screen["variants"][i]["base"].as_str()).or(screen["base"].as_str())
        .ok_or_else(|| Error::Bad(format!("'{id}' has no base to compare with: flow-add-screen --url, flow-import and flow-refresh keep one when they freeze a page (flow-refresh overwrites the edits of the screen)")))?;
    let html = shelf::text(&resolve(&root, rel).map_err(|_| Error::Bad(format!("the base of '{id}' is missing: {rel}")))?)?;
    let base = crate::changes::Page { sheets: crate::changes::sheets(&html, &|h| stylesheet(&root, &root.join("base"), h)), html, parts: Vec::new() };
    Ok(json!({"screen": id, "base": rel, "changes": crate::changes::between(&base, &page_of(&root, &fl.files[id])?)?}))
}

/// Return the result of `crate::images::extract_images` on the flow whose canonical folder is `root`, or {error} when it failed.
fn shared_images(root: &Path) -> Value {
    crate::images::extract_images(root).unwrap_or_else(|e| json!({"error": e.to_string()}))
}

/// Return the result of `extract_parts` on the flow whose canonical folder is `root`, or {error} when it failed.
fn extracted(root: &Path) -> Value {
    extract_parts(root).unwrap_or_else(|e| json!({"error": e.to_string()}))
}

/// Return the `source` `src` read from flow.json of the flow whose canonical folder is `root`, ready to freeze again: with
/// the texts of its fill steps taken from `typed` (see `retyped`), and `state` as its session file when given, else with its own session file made canonical when it lies inside `root`, else the
/// reason it is refused (flow.json is not trusted to name a file outside its folder).
fn session(root: &Path, src: &Value, state: Option<&str>, typed: &[Value]) -> std::result::Result<Value, String> {
    let mut s = src.clone();
    let steps = retyped(src, typed)?;
    if !steps.is_empty() { s["steps"] = json!(steps); }
    match (state, src["state"].as_str()) {
        (Some(c), _) => s["state"] = json!(c),
        (None, Some(own)) => {
            let p = canon(&root.join(own));
            if !p.starts_with(root) || !p.is_file() { return Err(format!("its session file is not in the flow folder ({own}): pass --state")); }
            s["state"] = json!(p.to_string_lossy());
        }
        _ => {}
    }
    Ok(s)
}

/// Freeze again, with one AnySnap run, every screen and variant of the flow in `folder` that has a `source` (only version
/// `only` when given), with the options it was first taken with (keeping each as its new base, see `keep_base`) and the session file `state` and the fill steps `typed` when given (see `session`), and
/// return {refreshed: [ids], kept: [{id, page, changes}], failed: [{id, error}], warnings: [{id, warnings}] for each refreshed page with warnings (see `freeze`),
/// where `kept` lists each refreshed version that was edited since it was last frozen: its edited page stays in its history (see
/// `history`), with what the edits were,
/// images, extracted} in the order of flow.json, after moving the images repeated across the screens into shared/assets/
/// (`images` is the result of `crate::images::extract_images`, or {error}) and the blocks repeated across
/// the screens into parts (`extracted` is the result of `extract_parts`, or {error}). A version is refused, and listed in `failed`,
/// when its url or a before address is not http or https or its session file lies outside the folder, or when `typed` lacks the text of one of its fill steps. Each page is frozen
/// into a new staged file that replaces the version's file only when it froze, so a version that fails keeps its old file.
/// Fail with `Bad` when the flow is invalid (see `load`), shared/ is a symbolic link or lies outside the folder, or `only`
/// names no version taken from a URL.
pub fn refresh(folder: &Path, only: Option<&str>, state: Option<&str>, typed: &[Value]) -> Result<Value> {
    let root = canon(folder);
    let data = read(&root)?;
    let fl = load(&root).map_err(|e| Error::Bad(format!("invalid flow: {e}")))?;
    let todo: Vec<(&str, std::result::Result<Value, String>, &PathBuf)> = items(&data, "screens").iter()
        .flat_map(|s| std::iter::once(s).chain(items(s, "variants")))
        .filter_map(|v| {
            let id = v.get("id").and_then(Value::as_str)?;
            let src = v.get("source").filter(|s| s.is_object() && only.is_none_or(|o| o == id))?;
            Some((id, session(&root, src, state, typed), fl.files.get(id)?))
        }).collect();
    if let Some(o) = only.filter(|_| todo.is_empty()) { return Err(Error::Bad(format!("no version '{o}' taken from a URL"))); }
    let mut jobs: Vec<(&Value, PathBuf, (Option<f64>, i64))> = Vec::new();
    let view = |id: &str| fl.data["screens"].as_array().into_iter().flatten().find(|s| s["id"] == id).map_or((None, 900), |s| (s["view_h"].as_f64(), s["height"].as_i64().unwrap_or(900)));
    for (id, s, dest) in &todo {
        if let Ok(s) = s {
            match staged(dest) {
                Ok(t) => jobs.push((s, t, view(id))),
                Err(x) => { for (_, t, _) in &jobs { let _ = std::fs::remove_file(t); } return Err(x); }
            }
        }
    }
    let drop_staged = |x: Error| { for (_, t, _) in &jobs { let _ = std::fs::remove_file(t); } x };
    let mut kept = keep_shown(&root, &todo.iter().filter(|t| t.1.is_ok()).map(|t| t.0).collect::<Vec<_>>()).map_err(drop_staged)?;
    let mut results = match freeze(&root, &jobs, &mut |_, _| {}) {
        Ok(r) => r.into_iter().zip(jobs.iter().map(|(_, t, _)| t.clone())),
        Err(x) => { for (_, t, _) in &jobs { let _ = std::fs::remove_file(t); } return Err(x); }
    };
    let (mut refreshed, mut failed, mut warned) = (Vec::new(), Vec::new(), Vec::new());
    for (id, s, dest) in &todo {
        let err = match s {
            Err(why) => Some(why.clone()),
            Ok(_) => {
                let (got, tmp) = results.next().unwrap_or((Err("not frozen".into()), PathBuf::new()));
                let (err, w) = match got { Ok(w) => (None, w), Err(e) => (Some(e), Vec::new()) };
                let err = err.or_else(|| std::fs::rename(&tmp, dest).err().map(|x| x.to_string()));
                if err.is_none() && !w.is_empty() { warned.push(json!({"id": id, "warnings": w})); }
                if err.is_some() { let _ = std::fs::remove_file(&tmp); }
                err
            }
        };
        match err {
            None => refreshed.push(json!(id)),
            Some(m) => failed.push(json!({"id": id, "error": m})),
        }
    }
    kept.retain(|k| refreshed.contains(&k["id"]));
    remember(&root, &kept)?;
    kept.retain(|k| k["changes"].as_array().is_some_and(|l| !l.is_empty()));
    if refreshed.is_empty() {
        let data = read(&root)?;
        sweep(&root, &data, &kept_pages(&data));
    }
    let linked = link_commit(&root, &cwd(), &refreshed);
    let images = shared_images(&root);
    let mut out = json!({"refreshed": &refreshed, "kept": kept, "failed": failed, "warnings": warned, "images": images, "extracted": extracted(&root)});
    report_base(&root, &refreshed, &mut out);
    if let Some(l) = linked { out["commit"] = l; }
    Ok(out)
}

/// Return the web address of `remote`, a git remote address, without its user name, password and trailing ".git" or "/":
/// None unless it is http or https.
fn web_remote(remote: &str) -> Option<String> {
    let r = remote.trim();
    let (scheme, rest) = r.split_once("://").filter(|(s, _)| s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https"))?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path).trim_end_matches('/');
    (!host.is_empty() && !path.is_empty()).then(|| format!("{}://{host}/{path}", scheme.to_ascii_lowercase()))
}

/// Return the link {url: "<remote>/commit/<sha>", label: "commit <first 7 of sha>"} of the commit checked out (HEAD) in the git
/// repository that holds the folder `root`, the remote being `origin` seen as a web address (see `web_remote`); None when
/// git is missing, `root` is in no repository, it has no commit or its `origin` is not http or https.
pub fn commit_link(root: &Path) -> Option<Value> {
    let git = |args: &[&str]| -> Option<String> {
        let out = std::process::Command::new("git").arg("-C").arg(root).args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
    };
    let sha = git(&["rev-parse", "HEAD"]).filter(|s| s.len() >= 7 && s.chars().all(|c| c.is_ascii_hexdigit()))?;
    let base = web_remote(&git(&["remote", "get-url", "origin"])?)?;
    Some(json!({"url": format!("{base}/commit/{sha}"), "label": format!("commit {}", &sha[..7])}))
}

/// Link each version `ids`, just frozen from its `source` in the flow whose canonical folder is `root`, to the commit it shows (see
/// `stamp`) and return that link: the commit of the repository that holds `root` or, when `root` is in none, as for a flow kept
/// in the app, the one of the folder `here`, where the capture runs, for the versions frozen from a page of this computer (see
/// `crate::cli::is_loopback`). None, linking nothing, when there is no such commit (see `commit_link`) or version.
fn link_commit(root: &Path, here: &Path, ids: &[Value]) -> Option<Value> {
    let held = root.ancestors().any(|d| d.join(".git").exists());
    let link = commit_link(if held { root } else { here })?;
    let mut data = read(root).ok()?;
    let local: Vec<Value> = ids.iter().filter(|id| held || version(&mut data, id.as_str().unwrap_or("")).is_ok_and(|v| v["source"]["url"].as_str().is_some_and(crate::cli::is_loopback))).cloned().collect();
    if local.is_empty() { return None; }
    stamp(root, &local, &link).ok().map(|_| link)
}

/// Return the folder the process runs in, "." when it cannot be told.
fn cwd() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Put the commit link `link` (see `commit_link`) among the links of each version `ids` of the flow in `root`, in place of the
/// commit link it had (a link whose label starts with "commit "), with the atomic write of `edit`.
fn stamp(root: &Path, ids: &[Value], link: &Value) -> Result<()> {
    edit(root, |data| {
        for id in ids.iter().filter_map(Value::as_str) {
            let Ok((si, vi)) = find(data, id) else { continue };
            let v = match vi { Some(i) => &mut data["screens"][si]["variants"][i], None => &mut data["screens"][si] };
            let mut links: Vec<Value> = v.get("links").and_then(Value::as_array).cloned().unwrap_or_default();
            links.retain(|l| !l["label"].as_str().is_some_and(|t| t.starts_with("commit ")));
            links.push(link.clone());
            v["links"] = Value::Array(links);
        }
        Ok(())
    })
}

/// Add an arrow from screen or decision `from` to screen or decision `to` to the flow in `folder` and return it: id `id`, or
/// "<from>-<to>" with -2, -3… when that is taken; `label` shown on hover and, when given, the condition `logic`, a fixed
/// `color` and the element `selector` of the source screen it leaves from (stored as `from_selector`). Fail with `Bad` when an
/// end is unknown or the id is invalid or taken.
#[allow(clippy::too_many_arguments)]
pub fn add_edge(folder: &Path, from: &str, to: &str, label: &str, logic: Option<&str>, selector: Option<&str>, id: Option<&str>, color: Option<&str>) -> Result<Value> {
    let mut out = Value::Null;
    edit(folder, |data| {
        let page: HashSet<&str> = items(&data["backend"], "nodes").iter().filter(|n| n["in"].is_null()).filter_map(|n| n["id"].as_str()).collect();
        let ends: HashSet<&str> = ids(data, "screens").union(&ids(data, "decisions")).chain(page.iter()).copied().collect();
        if let Some(e) = [from, to].into_iter().find(|e| !ends.contains(e)) { return Err(Error::Bad(format!("no screen, decision or back-end node of the page '{e}'"))); }
        let eid = link_id(id, &ids(data, "edges"), from, to, "edge")?;
        let mut e = json!({"id": eid, "from": from, "to": to, "label": label});
        if let Some(v) = logic.filter(|v| !v.is_empty()) { e["logic"] = json!(v); }
        if let Some(v) = color.filter(|v| !v.is_empty()) { e["color"] = json!(v); }
        if let Some(v) = selector.filter(|v| !v.is_empty()) { e["from_selector"] = json!(v); }
        push(data, "edges", e.clone());
        out = e;
        Ok(())
    })?;
    Ok(out)
}

/// Add a decision to the flow in `folder` and return it: a diamond where the flow splits, drawn after screen `from` (leaving
/// from the element `selector` when given) with the question `label` cut to 120 characters. Its id shares the namespace of the
/// screens; its branches are arrows added with `add_edge` from it. Fail with `Bad` when the screen is unknown or the id is
/// invalid or taken.
pub fn add_decision(folder: &Path, id: Option<&str>, label: &str, from: &str, selector: Option<&str>) -> Result<Value> {
    let made = if id.is_none() { free_id(folder, label, &mut HashSet::new())? } else { String::new() };
    let id = id.unwrap_or(&made);
    let mut out = Value::Null;
    edit(folder, |data| {
        if !ids(data, "screens").contains(from) { return Err(Error::Bad(format!("no screen '{from}'"))); }
        valid(id, "decision")?;
        if taken(data, id) { return Err(Error::Bad(format!("id '{id}' is taken"))); }
        let mut d = json!({"id": id, "label": label.chars().take(120).collect::<String>(), "from": from});
        if let Some(v) = selector.filter(|v| !v.is_empty()) { d["from_selector"] = json!(v); }
        push(data, "decisions", d.clone());
        out = d;
        Ok(())
    })?;
    Ok(out)
}

/// Add the back-end node `id` of `kind` (one of KINDS) titled `title` to the flow in `folder` and return it: each item of
/// `rows` is "key=value" and becomes a [key, value] pair, `code` is shown in monospace and `join` says how the node waits for
/// its incoming wires, "all" of them or "any" one. Fail with `Bad` for an unknown kind, a row without "=", or an invalid or
/// taken id.
pub fn add_node(folder: &Path, id: Option<&str>, kind: &str, title: &str, rows: &[String], code: Option<&str>, join: Option<&str>) -> Result<Value> {
    if !KINDS.contains(&kind) { return Err(Error::Bad(format!("kind must be one of {}: '{kind}'", KINDS.join(", ")))); }
    if rows.iter().any(|r| !r.contains('=')) { return Err(Error::Bad("each --row must be key=value".into())); }
    let mut out = Value::Null;
    edit(folder, |data| {
        let b = back(data);
        let made = short_id(&crate::cli::slug(title));
        let made = (1..).map(|n| if n == 1 { made.clone() } else { format!("{made}-{n}") }).find(|i| !ids(b, "nodes").contains(i.as_str())).unwrap_or_default();
        let id = id.unwrap_or(&made);
        valid(id, "node")?;
        if ids(b, "nodes").contains(id) { return Err(Error::Bad(format!("node id '{id}' is taken"))); }
        let pairs: Vec<Value> = rows.iter().map(|r| { let (k, v) = r.split_once('=').unwrap_or((r, "")); json!([k, v]) }).collect();
        let mut n = json!({"id": id, "kind": kind, "title": title, "rows": pairs});
        if let Some(v) = code.filter(|v| !v.is_empty()) { n["code"] = json!(v); }
        if let Some(v) = join.filter(|v| !v.is_empty()) { n["join"] = json!(v); }
        push(b, "nodes", n.clone());
        out = n;
        Ok(())
    })?;
    Ok(out)
}

/// Add a back-end wire from node `from` to node `to` to the flow in `folder` and return it: id `id`, or "<from>-<to>" with -2,
/// -3… when that is taken, `label` shown on it, `step` the number (from 1) of the step it belongs to and a fixed `color` when
/// given. Fail with `Bad` when a node is unknown, the step is below 1 or the id is invalid or taken.
pub fn add_wire(folder: &Path, from: &str, to: &str, label: &str, step: Option<i64>, id: Option<&str>, color: Option<&str>) -> Result<Value> {
    if step.is_some_and(|s| s < 1) { return Err(Error::Bad("--step must be 1 or more".into())); }
    let mut out = Value::Null;
    edit(folder, |data| {
        let b = back(data);
        let nodes = ids(b, "nodes");
        if let Some(n) = [from, to].into_iter().find(|n| !nodes.contains(n)) { return Err(Error::Bad(format!("no node '{n}'"))); }
        let wid = link_id(id, &ids(b, "wires"), from, to, "wire")?;
        let mut w = json!({"id": wid, "from": from, "to": to, "label": label});
        if let Some(s) = step { w["step"] = json!(s); }
        if let Some(v) = color.filter(|v| !v.is_empty()) { w["color"] = json!(v); }
        push(b, "wires", w.clone());
        out = w;
        Ok(())
    })?;
    Ok(out)
}

/// Append a step titled `title` explaining `text` to the back-end steps of the flow in `folder` and return it with its
/// `number` (from 1), the value the wires of that step carry in `step`.
pub fn add_step(folder: &Path, title: &str, text: &str) -> Result<Value> {
    let mut number = 0;
    edit(folder, |data| {
        let b = back(data);
        push(b, "steps", json!({"title": title, "text": text}));
        number = items(b, "steps").len();
        Ok(())
    })?;
    Ok(json!({"number": number, "title": title, "text": text}))
}

static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?s)<!--.*?-->|<[a-zA-Z/!?][^"'>]*(?:(?:"[^"]*"|'[^']*')[^"'>]*)*>"#).unwrap());
static BLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^<(/?)(header|nav|aside|footer|dialog)[\s/>]").unwrap());
static BLOCK_RAW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</?(?:header|nav|aside|footer|dialog)[\s/>]").unwrap());
pub const MAX_SETS: usize = 8;

/// Return (tag, byte range) of each outermost `<header>`, `<nav>`, `<aside>`, `<footer>` and `<dialog>` block of `html`, in
/// order, found by counting the openings and closings of those tags among the tags of `html` (quoted attribute values and
/// comments skipped). Fail with the reason when one of those tags appears inside an attribute, a comment or other text, a
/// closing tag does not close the last one opened, or a block is never closed.
fn blocks(html: &str) -> std::result::Result<Vec<(String, std::ops::Range<usize>)>, String> {
    let tags: Vec<(usize, usize, bool, String)> = TAG.find_iter(html)
        .filter_map(|m| BLOCK.captures(m.as_str()).map(|c| (m.start(), m.end(), c[1].is_empty(), c[2].to_ascii_lowercase()))).collect();
    if tags.len() != BLOCK_RAW.find_iter(html).count() {
        return Err("a <header>, <nav>, <aside>, <footer> or <dialog> appears inside an attribute, a comment or text".into());
    }
    let (mut open, mut out) = (Vec::new(), Vec::new());
    for (start, end, opening, name) in tags {
        if opening { open.push((name, start)); continue; }
        match open.pop() {
            Some((n, s)) if n == name => if open.is_empty() { out.push((name, s..end)) },
            _ => return Err(format!("</{name}> does not close the tag opened before it")),
        }
    }
    match open.last() {
        Some((n, _)) => Err(format!("<{n}> is never closed")),
        None => Ok(out),
    }
}

/// Return `block` cut into text and opening tags, alternating and starting and ending with text (possibly empty); closing tags
/// and comments stay in the text.
fn tokens(block: &str) -> Vec<&str> {
    let (mut out, mut at) = (Vec::new(), 0);
    for m in TAG.find_iter(block).filter(|m| !matches!(m.as_str().as_bytes()[1], b'/' | b'!' | b'?')) {
        out.push(&block[at..m.start()]);
        out.push(m.as_str());
        at = m.end();
    }
    out.push(&block[at..]);
    out
}

/// Return the names of the tags of `block` in order, closing ones with their `/`, joined by spaces: two blocks with the same shape
/// differ only in text, comments and attributes.
pub(crate) fn shape(block: &str) -> String {
    TAG.find_iter(block).filter(|m| !matches!(m.as_str().as_bytes()[1], b'!' | b'?'))
        .map(|m| m.as_str()[1..].split(|c: char| c.is_whitespace() || c == '>').next().unwrap_or("").to_ascii_lowercase()).collect::<Vec<_>>().join(" ")
}

/// Return the `<af-set>` swaps (from, to) that turn the part `base` into `other`, in the order `swap` applies them, when the two
/// differ in at most MAX_SETS opening tags and in nothing else (no swap when they are equal); None otherwise. With `words` they
/// may differ in their texts too, each counting like a tag, as long as they have the same shape (see `shape`). Each `from` is the
/// differing stretch of `base` widened over the tokens after it until it appears exactly once in the part as the earlier swaps
/// left it, and its `to` is the same stretch of `other`.
pub(crate) fn sets(base: &str, other: &str, words: bool) -> Option<Vec<(String, String)>> {
    let (b, o) = (tokens(base), tokens(other));
    if b.len() != o.len() || (if words { shape(base) != shape(other) } else { (0..b.len()).step_by(2).any(|i| b[i] != o[i]) }) {
        return None;
    }
    let diff: Vec<usize> = (0..b.len()).filter(|&i| b[i] != o[i]).collect();
    if diff.len() > MAX_SETS {
        return None;
    }
    let (mut out, mut done) = (Vec::new(), 0);
    for i in diff {
        if i < done { continue; }
        let now: String = o[..i].iter().chain(&b[i..]).copied().collect();
        let mut j = i + 1;
        while j < b.len() && now.matches(&b[i..j].concat()).count() != 1 { j += 1; }
        out.push((b[i..j].concat(), o[i..j].concat()));
        done = j;
    }
    Some(out)
}

/// Return the `<af-part>` that places the part `file` with the `swaps` (from, to) of `sets`.
pub(crate) fn placed(file: &str, swaps: &[(String, String)]) -> String {
    let sets: String = swaps.iter().map(|(f, t)| format!(r#"<af-set from="{}" to="{}"></af-set>"#, escape(f), escape(t))).collect();
    format!(r#"<af-part src="{file}">{sets}</af-part>"#)
}

type Block = (String, std::ops::Range<usize>);
type Screen = (String, PathBuf, String, Vec<Block>);
type Group = (String, String, Vec<(usize, std::ops::Range<usize>, Vec<(String, String)>)>);

/// Return (skipped, screens, groups) for the flow whose canonical folder is `root`: `skipped` holds {id, reason} for each
/// version whose blocks do not balance (see `blocks`); `screens` holds (id, file, HTML, blocks) of every other version, in the
/// order of flow.json; `groups` holds (tag, base block, members) for each block that two or more of those versions share, each
/// member being (index in `screens`, byte range, `<af-set>` swaps from the base, see `sets`). A block is compared with the first
/// block of the same tag seen before it. Fail with `Bad` when the flow is invalid (see `load`).
fn repeated(root: &Path) -> Result<(Vec<Value>, Vec<Screen>, Vec<Group>)> {
    let fl = load(root).map_err(|e| Error::Bad(format!("invalid flow: {e}")))?;
    let data = read(root)?;
    let mut skipped = Vec::new();
    let mut screens: Vec<Screen> = Vec::new();
    for v in items(&data, "screens").iter().flat_map(|s| std::iter::once(s).chain(items(s, "variants"))) {
        let Some((id, p)) = v["id"].as_str().and_then(|id| fl.files.get(id).map(|p| (id.to_string(), p.clone()))) else { continue };
        let html = std::fs::read_to_string(&p)?;
        match blocks(&html) {
            Ok(b) => screens.push((id, p, html, b)),
            Err(why) => skipped.push(json!({"id": id, "reason": why})),
        }
    }
    let mut groups: Vec<Group> = Vec::new();
    for (si, (_, _, html, bl)) in screens.iter().enumerate() {
        for (tag, r) in bl {
            let block = &html[r.clone()];
            match groups.iter().enumerate().find_map(|(gi, g)| if g.0 == *tag { sets(&g.1, block, false).map(|x| (gi, x)) } else { None }) {
                Some((gi, x)) => groups[gi].2.push((si, r.clone(), x)),
                None => groups.push((tag.clone(), block.to_string(), vec![(si, r.clone(), Vec::new())])),
            }
        }
    }
    groups.retain(|g| g.2.iter().map(|m| m.0).collect::<HashSet<_>>().len() >= 2);
    Ok((skipped, screens, groups))
}

/// Move the blocks repeated across the screens and variants of the flow in `folder` into parts, and return {parts: [{file,
/// new, screens}], screens: [ids changed], skipped: [{id, reason}]}. Each outermost `<header>`, `<nav>`, `<aside>`, `<footer>`
/// and `<dialog>` of each version (see `blocks`) is compared, in the order of flow.json, with the first block of the same tag
/// seen before it: a block equal to it, or differing in at most MAX_SETS opening tags (see `sets`), shares its part, and a
/// part goes to `parts/<tag>.html` (or `-2`, `-3`… when that name holds other content) only when two or more versions share
/// it. An existing part with the same content is reused and no existing file is ever overwritten. In each version the block
/// becomes `<af-part src="parts/…">` with one `<af-set>` per differing stretch, and the version is written (through a staged
/// file renamed over it) only when `assemble` gives back the same HTML, byte for byte, as before; otherwise, or when its tags
/// do not balance (see `blocks`), it is left as it was and listed in `skipped`. A new part no version ends up using is removed.
/// Fail with `Bad` when the flow is invalid (see `load`) or parts/ is a symbolic link or lies outside the folder.
pub fn extract_parts(folder: &Path) -> Result<Value> {
    let root = canon(folder);
    let (mut skipped, screens, groups) = repeated(&root)?;
    if groups.is_empty() {
        return Ok(json!({"parts": [], "screens": [], "skipped": skipped}));
    }
    let dir = root.join("parts");
    if is_link(&dir) { return Err(Error::Bad("parts/ is a symbolic link".into())); }
    std::fs::create_dir_all(&dir)?;
    if canon(&dir) != dir { return Err(Error::Bad("parts/ is outside the flow folder".into())); }
    let mut have: Vec<(String, String)> = std::fs::read_dir(&dir)?.filter_map(|e| e.ok()).map(|e| e.path())
        .filter(|p| !is_link(p) && p.is_file() && !scratch(p) && p.extension().is_some_and(|x| x == "html"))
        .filter_map(|p| Some((p.file_name()?.to_string_lossy().into_owned(), std::fs::read_to_string(&p).ok()?))).collect();
    have.sort();
    let mut parts: Vec<(String, bool)> = Vec::new();
    for (tag, base, _) in &groups {
        if let Some((name, _)) = have.iter().find(|(_, body)| body == base) {
            parts.push((format!("parts/{name}"), false));
            continue;
        }
        let name = (1..).map(|n| if n == 1 { format!("{tag}.html") } else { format!("{tag}-{n}.html") })
            .find(|n| !have.iter().any(|(h, _)| h == n) && std::fs::symlink_metadata(dir.join(n)).is_err()).unwrap_or_default();
        let dest = dir.join(&name);
        let tmp = staged(&dest)?;
        if let Err(e) = std::fs::write(&tmp, base).and_then(|_| std::fs::rename(&tmp, &dest)) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        have.push((name.clone(), base.clone()));
        parts.push((format!("parts/{name}"), true));
    }
    let mut users: Vec<Vec<String>> = vec![Vec::new(); groups.len()];
    let mut changed = Vec::new();
    for (si, (id, p, html, _)) in screens.iter().enumerate() {
        let mut cuts: Vec<(std::ops::Range<usize>, usize, &Vec<(String, String)>)> = groups.iter().enumerate()
            .flat_map(|(gi, g)| g.2.iter().filter(|m| m.0 == si).map(move |m| (m.1.clone(), gi, &m.2))).collect();
        if cuts.is_empty() { continue; }
        cuts.sort_by_key(|c| c.0.start);
        let (mut new, mut at) = (String::new(), 0);
        for (r, gi, x) in &cuts {
            new.push_str(&html[at..r.start]);
            new.push_str(&placed(&parts[*gi].0, x));
            at = r.end;
        }
        new.push_str(&html[at..]);
        if assemble(&root, &new) != assemble(&root, html) {
            skipped.push(json!({"id": id, "reason": "with its parts placed it would not give back the same HTML"}));
            continue;
        }
        let tmp = staged(p)?;
        if let Err(e) = std::fs::write(&tmp, &new).and_then(|_| if is_link(p) { Err(std::io::Error::other("symbolic link")) } else { std::fs::rename(&tmp, p) }) {
            let _ = std::fs::remove_file(&tmp);
            skipped.push(json!({"id": id, "reason": format!("cannot be written: {e}")}));
            continue;
        }
        cuts.iter().for_each(|c| if !users[c.1].contains(id) { users[c.1].push(id.clone()) });
        changed.push(id.clone());
    }
    let mut out = Vec::new();
    for ((file, new), used) in parts.into_iter().zip(users) {
        if used.is_empty() {
            if new { let _ = std::fs::remove_file(root.join(&file)); }
            continue;
        }
        out.push(json!({"file": file, "new": new, "screens": used}));
    }
    Ok(json!({"parts": out, "screens": changed, "skipped": skipped}))
}

/// Return one "cut-text: card <id>: …" for each node of `back`, a section as `backend` returns it, whose title or line is longer than
/// its card shows, with each cut text, its length and the length that fits. A node with no line shows its first row there.
fn cut_cards(back: &Value) -> Vec<String> {
    const FITS: [(&str, usize); 2] = [("title", 16), ("line", 20)];
    items(back, "nodes").iter().filter_map(|n| {
        let long: Vec<String> = FITS.iter().filter_map(|&(key, fits)| {
            let own = n[key].as_str().unwrap_or("");
            let row = || items(n, "rows").first().and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
            let (name, shown) = if key == "line" && own.is_empty() { ("first row", row()) } else { (key, own.to_string()) };
            let has = shown.chars().count();
            (has > fits).then(|| format!("{name} {shown:?} has {has} characters, about {fits} fit"))
        }).collect();
        (!long.is_empty()).then(|| format!("cut-text: card {}: {}", n["id"].as_str().unwrap_or(""), long.join("; ")))
    }).collect()
}

/// Return the `cut_cards` warnings of the back end in `text`, the content of a flow.json, or none when it does not hold a valid one.
pub fn cut_cards_in(text: &[u8]) -> Vec<String> {
    let data: Value = serde_json::from_slice(text).unwrap_or_default();
    backend(data.get("backend")).map(|b| cut_cards(&b)).unwrap_or_default()
}

/// Validate the flow in `folder` as the canvas loads it (see `load`) and return {ok: true, screens, edges, nodes, wires, steps,
/// warnings}: the count of screens and variants, the count of arrows (with the one into each decision), the counts of cards, wires
/// and steps of its back end, one "cut-text: card …" for each card that cuts its text (see `cut_cards`), and one "network: <files>: <url>" for each http(s)
/// address that a screen's HTML (with its parts placed, see `assemble`) or a stylesheet of the folder still loads (see
/// `remote`), which the screen misses when that server is off or the folder travels, and one "repeated: …" for each
/// `<header>`, `<nav>`, `<aside>`, `<footer>` or `<dialog>` block that two or more screens still repeat without a part (see
/// `repeated`), naming those screens, which `extract_parts` would move to parts/. Fail with `Bad` "invalid flow: <problem>"
/// otherwise, and with `Bad` "invalid flow: screen <id> (<file>): <error>" (joined by "; ") for every part a screen cannot place.
pub fn check(folder: &Path) -> Result<Value> {
    let fl = load(folder).map_err(|e| Error::Bad(format!("invalid flow: {e}")))?;
    let root = canon(folder);
    let rel_of = |p: &Path| p.strip_prefix(&root).unwrap_or(p).to_string_lossy().replace('\\', "/");
    let mut built = BTreeMap::new();
    let mut broken = Vec::new();
    for (id, p) in &fl.files {
        let (html, errors) = assemble(&root, &std::fs::read_to_string(p).unwrap_or_default());
        broken.extend(errors.iter().map(|e| format!("screen {id} ({}): {e}", rel_of(p))));
        built.insert(p.clone(), html);
    }
    if !broken.is_empty() {
        return Err(Error::Bad(format!("invalid flow: {}", broken.join("; "))));
    }
    let css = shelf::list(&root).unwrap_or_default().into_iter().map(|(p, _)| p).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("css")) && !p.starts_with(root.join("base")));
    let files: std::collections::BTreeSet<PathBuf> = fl.files.values().cloned().chain(css).collect();
    let mut loads: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for p in files {
        let rel = rel_of(&p);
        let text = built.get(&p).cloned().unwrap_or_else(|| std::fs::read_to_string(&p).unwrap_or_default());
        let mut urls = remote(&text);
        urls.sort();
        urls.dedup();
        for u in urls { loads.entry(u).or_default().push(rel.clone()); }
    }
    let mut warnings: Vec<String> = loads.into_iter().map(|(u, at)| format!("network: {}: {u}", at.join(", "))).collect();
    let mut bare = Vec::new();
    for e in fl.data["edges"].as_array().into_iter().flatten() {
        let (id, from, sel) = (e["id"].as_str().unwrap_or(""), e["from"].as_str().unwrap_or(""), e["from_selector"].as_str().unwrap_or(""));
        let Some(html) = fl.files.get(from).and_then(|p| built.get(p)) else { continue };
        if sel.is_empty() { if !id.starts_with("d:") && e["back"] != true { bare.push(id); } continue; }
        if crate::node::shown(html, sel) == Some(false) {
            warnings.push(format!("arrow: {id} leaves {sel:?}, which screen {from} does not show or has disabled: give from_selector the button the person clicks (flow-file --path flow.json)"));
        }
    }
    if !bare.is_empty() { warnings.push(format!("arrow: {} leave no button ({}): give each its from_selector in flow.json, or add it with flow-add-edge --selector", bare.len(), bare.join(", "))); }
    let (_, screens, groups) = repeated(&root)?;
    for (tag, _, members) in &groups {
        let mut ids: Vec<&str> = Vec::new();
        members.iter().map(|m| screens[m.0].0.as_str()).for_each(|id| if !ids.contains(&id) { ids.push(id) });
        warnings.push(format!("repeated: the <{tag}> of {} screens ({}) is the same block without a part; flow-extract-parts moves it to parts/", ids.len(), ids.join(", ")));
    }
    let back = &fl.data["backend"];
    warnings.extend(cut_cards(back));
    Ok(json!({"ok": true, "screens": items(&fl.data, "screens").len(), "edges": items(&fl.data, "edges").len(), "nodes": items(back, "nodes").len(),
              "wires": items(back, "wires").len(), "steps": items(back, "steps").len(), "warnings": warnings}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Adding a screen changes the signature only by the screen's file: the .flow.lock lock and the staged and temporary files
    /// of the flow verbs never count.
    #[test]
    fn a_remote_becomes_a_web_address_only_for_http_and_https() {
        assert_eq!(web_remote("https://x-token:s3cret@github.com/acme/middle.git"), Some("https://github.com/acme/middle".into()));
        assert_eq!(web_remote("HTTP://git.local/a/b/"), Some("http://git.local/a/b".into()));
        for bad in ["git@github.com:acme/middle.git", "ssh://git@github.com/acme/middle", "file:///repo", "https://github.com", ""] {
            assert_eq!(web_remote(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_back_end_has_levels_and_refuses_what_it_cannot_draw() {
        let nodes = json!([{"id": "api", "title": "Orders API", "fork": "any"}, {"id": "db"}, {"id": "save", "in": "api", "change": "added"}, {"id": "row", "in": "save"}, {"id": "ok", "in": "save", "kind": "done"}]);
        let good = backend(Some(&json!({"title": "T", "nodes": nodes, "wires": [{"id": "w", "from": "api", "to": "db", "fork": "all"}, {"id": "v", "from": "row", "to": "ok"}]}))).unwrap();
        assert_eq!((&good["nodes"][0]["fork"], &good["nodes"][0]["in"], &good["nodes"][3]["in"], &good["wires"][0]["fork"]), (&json!("any"), &Value::Null, &json!("save"), &json!("all")));
        for (n, w) in [(json!([{"id": "a", "in": "x"}]), json!([])), (json!([{"id": "a", "in": "a"}]), json!([])), (json!([{"id": "a", "in": "b"}, {"id": "b", "in": "a"}]), json!([])),
                       (json!([{"id": "a", "fork": "both"}]), json!([])), (json!([{"id": "a", "change": "new"}]), json!([])), (nodes.clone(), json!([{"id": "w", "from": "api", "to": "save"}]))] {
            assert!(backend(Some(&json!({"nodes": n, "wires": w}))).is_err(), "{n} {w}");
        }

        let root = std::env::temp_dir().join(format!("anyfeedback-levels-{:016x}", rand::random::<u64>()));
        let write = |to: &str| shelf::write_all(&root, &[("screens/a.html".into(), Some(b"<p>a</p>".to_vec())), ("flow.json".into(), Some(json!({"version": 1, "title": "T",
            "screens": [{"id": "a", "file": "screens/a.html"}], "edges": [{"id": "e", "from": "a", "to": to}], "backend": {"nodes": nodes}}).to_string().into_bytes()))]).unwrap();
        write("api");
        assert_eq!(load(&root).unwrap().data["edges"][0]["to"], json!("b:api"));
        write("save");
        assert!(load(&root).is_err());
        let walk = |walk: Value| shelf::write_all(&root, &[("flow.json".into(), Some(json!({"version": 1, "title": "T", "screens": [{"id": "a", "file": "screens/a.html"}], "backend": {"nodes": nodes},
            "edges": [{"id": "go", "from": "a", "to": "api", "how": "Clicks"}, {"id": "home", "from": "api", "to": "a", "back": true}], "paths": [{"id": "p", "title": "P", "edges": walk}]}).to_string().into_bytes()))]).unwrap();
        walk(json!(["go", "home", "go"]));
        let f = load(&root).unwrap().data;
        assert_eq!((&f["paths"][0]["edges"][1], &f["edges"][0]["how"], &f["edges"][1]["back"]), (&json!("home"), &json!("Clicks"), &json!(true)));
        for bad in [json!([]), json!(["go", "go"]), json!(["none"])] { walk(bad.clone()); assert!(load(&root).is_err(), "{bad}"); }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn check_counts_the_back_end_and_names_each_card_that_cuts_its_text() {
        let root = std::env::temp_dir().join(format!("anyfeedback-cards-{:016x}", rand::random::<u64>()));
        let flow = json!({"version": 1, "title": "T", "screens": [], "backend": {
            "nodes": [{"id": "fits", "title": "x".repeat(16), "line": "ç".repeat(20)}, {"id": "long", "title": "x".repeat(17), "line": "ç".repeat(21)},
                      {"id": "row", "title": "R", "rows": [["port", "y".repeat(20)]]}, {"id": "hidden", "title": "H", "line": "ok", "rows": [["port", "y".repeat(20)]]}],
            "wires": [{"id": "w", "from": "fits", "to": "long"}], "steps": [{"title": "One"}, {"title": "Two"}]}}).to_string();
        shelf::write_all(&root, &[("flow.json".into(), Some(flow.clone().into_bytes()))]).unwrap();
        let got = check(&root).unwrap();
        assert_eq!((&got["screens"], &got["nodes"], &got["wires"], &got["steps"]), (&json!(0), &json!(4), &json!(1), &json!(2)));
        let told = [format!("cut-text: card long: title {:?} has 17 characters, about 16 fit; line {:?} has 21 characters, about 20 fit", "x".repeat(17), "ç".repeat(21)),
                    format!("cut-text: card row: first row {:?} has 25 characters, about 20 fit", format!("port {}", "y".repeat(20)))];
        assert_eq!(got["warnings"], json!(told));
        assert_eq!(cut_cards_in(flow.as_bytes()), told);
        assert!(cut_cards_in(b"not json").is_empty() && cut_cards_in(br#"{"version": 1}"#).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_first_pages_of_a_flow_come_in_rows_of_three_and_later_ones_keep_no_place() {
        let root = std::env::temp_dir().join(format!("anyfeedback-arrange-{:016x}", rand::random::<u64>()));
        let flow = |screens: Value| shelf::write_all(&root, &[("flow.json".into(), Some(json!({"version": 1, "title": "T", "screens": screens}).to_string().into_bytes()))]).unwrap();
        let pages = json!([{"width": 1000, "height": 2000}, {}, {}, {}]);
        flow(json!([]));
        let mut first = pages.clone();
        arrange(&root, &mut first);
        let at: Vec<(i64, i64)> = first.as_array().unwrap().iter().map(|p| (p["x"].as_i64().unwrap(), p["y"].as_i64().unwrap())).collect();
        assert_eq!(at, [(0, 0), (1144, 0), (2728, 0), (0, 2360)]);
        flow(json!([{"id": "a", "file": "screens/a.html"}]));
        let mut later = pages.clone();
        arrange(&root, &mut later);
        assert_eq!(later, pages);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_edited_page_stays_in_the_history_when_a_new_capture_replaces_it() {
        let root = std::env::temp_dir().join(format!("anyfeedback-history-{:016x}", rand::random::<u64>()));
        shelf::write_all(&root, &[("flow.json".into(), Some(json!({"version": 1, "title": "T", "screens": [{"id": "a", "file": "screens/a.html"}, {"id": "b", "file": "screens/b.html"}]}).to_string().into_bytes())),
            ("shared/app.css".into(), Some(b"h1{color:red}".to_vec())), ("screens/b.html".into(), Some(b"<h1>b</h1>".to_vec())),
            ("screens/a.html".into(), Some(b"<link rel=\"stylesheet\" href=\"../shared/app.css\"><h1>one</h1>".to_vec()))]).unwrap();
        let root = canon(&root);
        keep_base(&root, &[json!("a"), json!("b")]).unwrap();
        let text = std::fs::read_to_string(root.join("screens/a.html")).unwrap();
        std::fs::write(root.join("screens/a.html"), text.replace("one", "edited")).unwrap();
        let kept = keep_shown(&root, &["a", "b"]).unwrap();
        assert_eq!((kept[1]["changes"].clone(), kept[0]["id"].clone(), kept[0]["changes"][0]["to"].clone()), (json!([]), json!("a"), json!("edited")));
        std::fs::write(root.join("screens/a.html"), text.replace("one", "captured")).unwrap();
        std::fs::write(root.join("shared/app.css"), "h1{color:blue}").unwrap();
        remember(&root, &kept).unwrap();
        for _ in 0..2 { keep_base(&root, &[json!("a")]).unwrap(); }
        let got = history(&root, "a").unwrap()["history"].clone();
        assert_eq!((got.as_array().unwrap().len(), got[0]["changes"].clone()), (1, json!(1)));
        let page = std::fs::read_to_string(root.join(got[0]["page"].as_str().unwrap())).unwrap();
        let css = page.split("href=\"").nth(1).unwrap().split('"').next().unwrap();
        assert!(page.contains("edited") && std::fs::read_to_string(root.join("base").join(css)).unwrap().contains("red"), "{page}");
        assert_eq!(history(&root, "b").unwrap()["history"], json!([]));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Return the pages the history of screen a of the flow at `root` keeps, oldest first.
    fn past(root: &Path) -> Vec<String> {
        history(root, "a").unwrap()["history"].as_array().unwrap().iter().map(|h| shelf::text(&root.join(h["page"].as_str().unwrap())).unwrap()).collect()
    }

    #[test]
    fn a_publish_keeps_the_page_it_replaces_up_to_the_cap_and_never_an_equal_one() {
        let root = std::env::temp_dir().join(format!("anyfeedback-publish-{:016x}", rand::random::<u64>()));
        shelf::write_all(&root, &[("flow.json".into(), Some(json!({"version": 1, "title": "T", "screens": [{"id": "a", "file": "screens/a.html"}]}).to_string().into_bytes())),
            ("shared/app.css".into(), Some(b"h1{color:red}".to_vec())), ("screens/a.html".into(), Some(b"<link rel=\"stylesheet\" href=\"../shared/app.css\"><h1>0</h1>".to_vec()))]).unwrap();
        let root = canon(&root);
        let put = |html: &str| publish(&root, Some("a"), "", (None, None), None, html).unwrap();
        for html in ["<h1>1</h1>", "<h1>1</h1>"] { put(html); }
        let first = past(&root);
        assert!(first.len() == 1 && first[0].contains("<h1>0</h1>"), "{first:?}");
        shelf::write(&root.join("shared/app.css"), b"h1{color:blue}").unwrap();
        put(&first[0]);
        assert!(page_of(&root, &root.join("screens/a.html")).unwrap().sheets[0].css.contains("red"));
        for n in 2..30 { put(&format!("<h1>{n}</h1>")); }
        let all = past(&root);
        assert_eq!((all.len(), all[0].as_str(), all[19].as_str()), (crate::store::MAX_VERSIONS as usize, "<h1>9</h1>", "<h1>28</h1>"));
        assert_eq!(shelf::list(&root.join("base")).unwrap().len(), 20);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn no_write_leaves_a_flow_that_does_not_load_and_a_broken_one_can_be_mended() {
        let root = std::env::temp_dir().join(format!("anyfeedback-sound-{:016x}", rand::random::<u64>()));
        let set = |screens: Value| shelf::write_all(&root, &[("flow.json".into(), Some(json!({"version": 1, "title": "T", "screens": screens, "edges": []}).to_string().into_bytes()))]).unwrap();
        for f in ["screens/a.html", "screens/b.html"] { shelf::write_all(&root, &[(f.into(), Some(b"<p>old</p>".to_vec()))]).unwrap(); }
        set(json!([{"id": "a", "file": "screens/a.html"}, {"id": "b", "file": "screens/b.html"}]));
        let root = canon(&root);
        let now = || (shelf::read(&root.join("flow.json")).unwrap(), shelf::read(&root.join("screens/a.html")).unwrap(), shelf::list(&root).unwrap().into_iter().map(|f| f.0).filter(|p| !p.ends_with(".flow.lock")).collect::<Vec<_>>());
        edit(&root, |_| Ok(())).unwrap();
        let was = now();
        let put = |id: Option<&str>, w: Option<i64>, h: Option<i64>, view: Option<f64>| publish(&root, id, "New", (w, h), view, "<p>new</p>");
        let area = crate::MAX_PAGE_AREA as i64;
        for id in [None, Some("a")] {
            for (w, h, view) in [(Some(-5), None, None), (None, Some(-1), None), (None, None, Some(-1.0)), (Some(area), Some(1), None)] { assert!(put(id, w, h, view).is_err()); }
        }
        assert!(resize(&root, "a", 0).is_err() && resize(&root, "a", area).is_err() && place(&root, "a", &json!("x"), &json!(1)).is_err());
        let sha = json!({"flow.json": shelf::sha(&was.0)});
        let nowhere = br#"{"version": 1, "screens": [{"id": "a", "file": "screens/a.html"}], "edges": [{"id": "e", "from": "a", "to": "z"}]}"#.to_vec();
        for body in [None, Some(nowhere), Some(b"{".to_vec()), Some(br#"{"version": 1, "screens": [{"id": "a", "file": "screens/none.html"}]}"#.to_vec())] {
            assert!(apply(&root, &sha, &json!({}), vec![("flow.json".into(), body)]).is_err());
        }
        assert_eq!(now(), was);

        set(json!([{"id": "a", "file": "screens/a.html"}, {"id": "b", "file": "screens/b.html", "height": -1}, {"id": "c", "file": "screens/b.html", "width": -5}]));
        assert!(put(None, None, None, None).is_err());
        put(Some("b"), None, Some(900), None).unwrap();
        assert!(load(&root).is_err());
        assert_eq!(remove(&root, "c").unwrap(), ["c"]);
        assert_eq!(load(&root).unwrap().files.len(), 2);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_oldest_pages_leave_first_when_the_histories_of_a_flow_weigh_too_much() {
        let h = |n: u32| json!({"page": format!("base/{n}.html"), "at": format!("2026-01-0{n}T00:00:00Z")});
        let mut data = json!({"screens": [{"id": "a", "history": [h(1), h(4)]}, {"id": "b", "history": [h(2), h(3)]}]});
        let sizes: BTreeMap<String, u64> = (1..5).map(|n| (format!("base/{n}.html"), 10)).collect();
        trim(&mut data, "a", &sizes, 25);
        assert_eq!((&data["screens"][0]["history"], &data["screens"][1]["history"]), (&json!([h(4)]), &json!([h(3)])));
        trim(&mut data, "a", &sizes, 5);
        assert_eq!((&data["screens"][0]["history"], &data["screens"][1]["history"]), (&json!([h(4)]), &json!([])));
    }

    #[test]
    fn two_edits_of_flow_json_join_and_a_page_changed_twice_is_refused() {
        let screen = |id: &str, x: i64| json!({"id": id, "file": format!("screens/{id}.html"), "x": x});
        let base = json!({"version": 1, "title": "T", "screens": [screen("a", 0), screen("b", 0)]});
        let mine = json!({"version": 1, "title": "T", "screens": [screen("a", 0), screen("b", 0), screen("c", 5)], "edges": [{"id": "a-c"}]});
        let theirs = json!({"version": 1, "title": "New", "screens": [screen("a", 9), screen("b", 0)]});
        assert_eq!(joined(Some(&base), Some(&mine), Some(&theirs)).unwrap(),
                   json!({"version": 1, "title": "New", "screens": [screen("a", 9), screen("b", 0), screen("c", 5)], "edges": [{"id": "a-c"}]}));
        let root = std::env::temp_dir().join(format!("anyfeedback-apply-{:016x}", rand::random::<u64>()));
        init(&root, "T").unwrap();
        std::fs::create_dir_all(root.join("screens")).unwrap();
        std::fs::write(root.join("screens/a.html"), "theirs").unwrap();
        let change = |rel: &str, body: &str| vec![(rel.to_string(), Some(body.as_bytes().to_vec()))];
        let seen = json!({"screens/a.html": shelf::sha(b"old")});
        assert!(matches!(apply(&root, &seen, &base, change("screens/a.html", "mine")), Err(Error::Conflict(m)) if m.contains("screens/a.html")));
        apply(&root, &json!({"screens/a.html": shelf::sha(b"theirs")}), &base, change("screens/a.html", "mine")).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("screens/a.html")).unwrap(), "mine");
        assert!(apply(&root, &json!({}), &base, change("../out.html", "x")).is_err());
    }

    #[test]
    fn a_capture_of_this_computer_links_the_commit_of_the_folder_it_runs_in() {
        let dir = std::env::temp_dir().join(format!("anyfeedback-linked-{:016x}", rand::random::<u64>()));
        let (root, repo) = (dir.join("flow"), dir.join("app"));
        shelf::write_all(&root, &[("flow.json".into(), Some(json!({"version": 1, "title": "T", "screens": [
            {"id": "local", "file": "screens/a.html", "source": {"url": "http://localhost:3000/orders"}},
            {"id": "far", "file": "screens/b.html", "source": {"url": "https://example.com/orders"}}]}).to_string().into_bytes()))]).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&repo).args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(args).output().unwrap().status.success());
        git(&["init", "-q"]);
        git(&["commit", "-q", "--allow-empty", "-m", "one"]);
        git(&["remote", "add", "origin", "https://github.com/acme/app.git"]);
        let ids = [json!("local"), json!("far")];
        let link = link_commit(&root, &repo, &ids).unwrap();
        assert!(link["url"].as_str().unwrap().starts_with("https://github.com/acme/app/commit/"), "{link}");
        let data = read(&root).unwrap();
        assert_eq!((data["screens"][0]["links"].clone(), data["screens"][1].get("links")), (json!([link]), None));
        assert!(link_commit(&root, &dir, &ids).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_commit_link_names_head_and_replaces_the_previous_one() {
        let root = std::env::temp_dir().join(format!("anyfeedback-commit-{}", rand::random::<u64>()));
        std::fs::create_dir_all(&root).unwrap();
        let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&root).args(args).output().unwrap().status.success(), "{args:?}");
        git(&["init", "-q"]);
        assert_eq!(commit_link(&root), None);
        std::fs::write(root.join("flow.json"), r#"{"version":1,"title":"T","screens":[{"id":"a","label":"A","file":"a.html","links":[{"url":"https://x.com","label":"x"}]}],"edges":[]}"#).unwrap();
        git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "one"]);
        assert_eq!(commit_link(&root), None);
        git(&["remote", "add", "origin", "https://u:p@github.com/acme/middle.git"]);
        let first = commit_link(&root).unwrap();
        assert!(first["url"].as_str().unwrap().starts_with("https://github.com/acme/middle/commit/"));
        stamp(&root, &[json!("a")], &first).unwrap();
        stamp(&root, &[json!("a"), json!("gone")], &json!({"url": "https://github.com/acme/middle/commit/b", "label": "commit b"})).unwrap();
        assert_eq!(read(&root).unwrap()["screens"][0]["links"], json!([{"url": "https://x.com", "label": "x"}, {"url": "https://github.com/acme/middle/commit/b", "label": "commit b"}]));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_new_file_cannot_take_a_name_a_command_line_reads_and_an_old_one_still_works() {
        for bad in ["a&b.html", "screens/a%b.html", "a^b/x.html", "a!.html", "../x"] { assert!(check_new(bad).is_err(), "{bad}"); }
        for ok in ["screens/a b.html", "shared/caf\u{e9}(1).css"] { check_new(ok).unwrap(); }
        let root = std::env::temp_dir().join(format!("anyfeedback-names-{:016x}", rand::random::<u64>()));
        init(&root, "Names").unwrap();
        std::fs::write(root.join("a&b.html"), "<p>1</p>").unwrap();
        let base = json!({"a&b.html": shelf::sha(b"<p>1</p>")});
        apply(&root, &base, &Value::Null, vec![("a&b.html".into(), Some(b"<p>2</p>".to_vec()))]).unwrap();
        assert_eq!(std::fs::read(resolve(&root, "a&b.html").unwrap()).unwrap(), b"<p>2</p>");
        assert!(apply(&root, &Value::Null, &Value::Null, vec![("c&d.html".into(), Some(b"x".to_vec()))]).is_err());
        assert!(!root.join("c&d.html").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_text_of_a_fill_step_is_not_kept_and_is_asked_for_again() {
        let fill = |s: &str, v: &str| json!({"fill": {"selector": s, "value": v}});
        let live = source("http://127.0.0.1/x", 800, &[], &[fill("#a", "one"), json!({"click": "Go"}), fill("#a", "two"), fill("#b", "three")], None);
        let kept = untyped(&live);
        assert!(["one", "two", "three"].iter().all(|t| !kept.to_string().contains(t)));
        assert_eq!(steps_of(&kept).len(), 4);
        for src in [&kept, &live] {
            let why = retyped(src, &[fill("#a", "x")]).unwrap_err();
            assert!(why.contains("#b") && !why.contains("#a") && !why.contains("three"), "{why}");
        }
        let again = [fill("#b", "three"), fill("#a", "one"), fill("#a", "two")];
        assert_eq!(json!(retyped(&kept, &again).unwrap()), live["steps"]);
        assert_eq!(retyped(&kept, &[fill("#a", "same"), fill("#b", "")]).unwrap()[2], fill("#a", "same"));
        assert!(only_retypes(&kept, &again) && only_retypes(&Value::Null, &[]));
        assert!(!only_retypes(&kept, &[json!({"click": "Go"})]) && !only_retypes(&kept, &[fill("#z", "1")]));
        assert!(untold(&steps_of(&json!({"steps": [{"select": {"selector": "#s", "value": "1"}}]}))).is_none());
    }

    #[test]
    fn a_saved_session_is_known_by_its_name_or_its_content_and_leaves_no_flow() {
        let state = r#"{"cookies": [{"name": "sid", "value": "made-up", "domain": "127.0.0.1"}], "origins": []}"#;
        let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain(state.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        for (rel, b) in [("s.json", state.as_bytes().to_vec()), ("auth/s.txt", state.as_bytes().to_vec()), ("wide.json", wide)] { assert!(private(&[], rel, || Some(b)), "{rel}"); }
        assert!(!private(&[], "menu.json", || Some(br#"{"cookies": [{"name": "Chocolate"}]}"#.to_vec())));
        assert!(private(&["C:/work/flow/auth/x.json".into()], "auth/x.json", || None) && !private(&["a/flow.json".into()], "flow.json", || None));
        let root = std::env::temp_dir().join(format!("anyfeedback-session-{:016x}", rand::random::<u64>()));
        init(&root, "Session").unwrap();
        std::fs::write(root.join("s.json"), state).unwrap();
        std::fs::write(root.join("notes.json"), "{}").unwrap();
        assert_eq!(files(&root).unwrap().into_iter().map(|f| f.0).collect::<Vec<_>>(), ["flow.json", "notes.json"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn signature_ignores_the_lock_and_the_staged_files() {
        let root = std::env::temp_dir().join(format!("anyfeedback-sig-{:016x}", rand::random::<u64>()));
        std::fs::create_dir_all(&root).unwrap();
        init(&root, "Sig").unwrap();
        let page = root.join("page.html");
        std::fs::write(&page, "<p>x</p>").unwrap();
        let before = signature(&root);
        std::fs::write(root.join("screens.1234.tmp.html"), "x").unwrap();
        std::fs::write(root.join(".flow.json.abcd.tmp"), "x").unwrap();
        assert_eq!(signature(&root).1, before.1);
        add_version(&root, None, "a", "A", (1440, 900), None, Html::File(&page)).unwrap();
        assert!(root.join(".flow.lock").is_file());
        assert_eq!(signature(&root).1, before.1 + 1);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Ten threads that each take the folder lock `.flow.lock.d` and add one screen to flow.json leave all ten screens, never
    /// losing one another's change, and the lock folder is gone after them; it never counts in the signature.
    #[test]
    fn the_folder_lock_keeps_every_parallel_edit() {
        let root = std::env::temp_dir().join(format!("anyfeedback-dirlock-{:016x}", rand::random::<u64>()));
        std::fs::create_dir_all(&root).unwrap();
        init(&root, "Lock").unwrap();
        let before = signature(&root);
        std::thread::scope(|s| {
            for i in 0..10 {
                let root = &root;
                s.spawn(move || {
                    let _held = DirLock::take(root, DirLock::STALE).unwrap();
                    assert_eq!(signature(root).1, before.1);
                    rewrite(root, |d| {
                        let screens = d["screens"].as_array_mut().unwrap();
                        let n = screens.len();
                        std::thread::sleep(std::time::Duration::from_millis(5));
                        screens.insert(n, json!({"id": format!("s{i}"), "file": "flow.json"}));
                        Ok(())
                    }).unwrap();
                });
            }
        });
        let data: Value = serde_json::from_str(&std::fs::read_to_string(root.join("flow.json")).unwrap()).unwrap();
        assert_eq!(data["screens"].as_array().unwrap().len(), 10);
        assert!(!root.join(".flow.lock.d").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A `.flow.lock.d` older than the stale age is taken over before `take` gives up, and the lock is given up even when the edit fails.
    #[test]
    fn a_stale_folder_lock_is_taken_over() {
        let root = std::env::temp_dir().join(format!("anyfeedback-stale-{:016x}", rand::random::<u64>()));
        std::fs::create_dir_all(root.join(".flow.lock.d")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        let t0 = std::time::Instant::now();
        let held = DirLock::take(&root, std::time::Duration::from_millis(10)).unwrap();
        assert!(t0.elapsed() < std::time::Duration::from_secs(10));
        assert!(rewrite(&root, |_| Ok(())).is_err());
        drop(held);
        assert!(!root.join(".flow.lock.d").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Return a new folder holding a `.flow.lock.d` that is being deleted, and the open handle that keeps it so until dropped.
    #[cfg(windows)]
    fn being_deleted() -> (PathBuf, std::fs::File) {
        use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
        use windows_sys::Win32::Storage::FileSystem::{FileDispositionInfo, SetFileInformationByHandle, DELETE, FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS};
        let root = std::env::temp_dir().join(format!("anyfeedback-pending-{:016x}", rand::random::<u64>()));
        let dir = root.join(".flow.lock.d");
        std::fs::create_dir_all(&dir).unwrap();
        let held = std::fs::OpenOptions::new().access_mode(DELETE).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(&dir).unwrap();
        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        let done = unsafe { SetFileInformationByHandle(held.as_raw_handle(), FileDispositionInfo, std::ptr::from_ref(&info).cast(), std::mem::size_of_val(&info) as u32) };
        assert_ne!(done, 0, "{}", std::io::Error::last_os_error());
        assert_eq!(std::fs::create_dir(&dir).unwrap_err().raw_os_error(), Some(5));
        (root, held)
    }

    /// The lock waits while the lock folder of the last holder is being deleted, and is taken once it is gone.
    #[cfg(windows)]
    #[test]
    fn a_folder_lock_being_deleted_is_waited_for() {
        let (root, held) = being_deleted();
        let taking = std::thread::spawn({ let root = root.clone(); move || DirLock::take(&root, DirLock::STALE).map(drop) });
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!taking.is_finished());
        drop(held);
        taking.join().unwrap().unwrap();
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// An access still denied after the wait is the error returned, not a conflict with another command.
    #[cfg(windows)]
    #[test]
    fn a_folder_lock_still_denied_after_the_wait_says_so() {
        let (root, held) = being_deleted();
        assert!(matches!(DirLock::take(&root, DirLock::STALE).map(drop), Err(Error::Internal(_))));
        drop(held);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Return a new flow folder holding `parts/<name>` with `body` for each (name, body) of `parts`.
    fn with_parts(parts: &[(&str, &str)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("anyfeedback-parts-{:016x}", rand::random::<u64>()));
        std::fs::create_dir_all(root.join("parts")).unwrap();
        std::fs::write(root.join("flow.json"), "{}").unwrap();
        for (name, body) in parts { std::fs::write(root.join("parts").join(name), body).unwrap(); }
        root
    }

    /// A part is placed byte for byte where its marker was, with no element around it, and a screen without a marker is
    /// returned as it came.
    #[test]
    fn a_part_is_placed_as_if_pasted() {
        let header = "<header class=\"top\">\n  <a href=\"/\">Início</a> <nav>Menu</nav>\n</header>\r\n";
        let root = with_parts(&[("header.html", header)]);
        let page = |mid: &str| format!("<!doctype html><html><body>\n{mid}<main>x</main>\n</body></html>");
        let (html, errors) = assemble(&root, &page(r#"<af-part src="parts/header.html"></af-part>"#));
        assert!(errors.is_empty());
        assert_eq!(html.as_bytes(), page(header).as_bytes());
        let plain = page("<p>no parts</p>");
        assert_eq!(assemble(&root, &plain), (plain.clone(), vec![]));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Each `<af-set>` swaps its unescaped `from` for its `to` in the part; a `from` that is absent or repeated fails.
    #[test]
    fn af_set_swaps_one_exact_match() {
        let root = with_parts(&[("h.html", "<h1 class=\"t\">Title</h1><p>a & b</p><i>x</i><i>x</i>")]);
        let one = r#"<af-part src="parts/h.html">
            <af-set from="&lt;h1 class=&quot;t&quot;&gt;Title" to="&lt;h1 class=&quot;t&quot;&gt;Orders"></af-set>
            <af-set from="a &amp; b" to="c"></af-set>
        </af-part>"#;
        assert_eq!(assemble(&root, one), ("<h1 class=\"t\">Orders</h1><p>c</p><i>x</i><i>x</i>".to_string(), vec![]));
        for from in ["Nope", "<i>x</i>"] {
            let (html, errors) = assemble(&root, &format!(r#"<af-part src="parts/h.html"><af-set from="{}" to="y"></af-set></af-part>"#, escape(from)));
            assert_eq!(errors.len(), 1, "{from}");
            assert!(errors[0].contains("must appear exactly once") && html.contains("data-af-part-error"), "{errors:?}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A part outside parts/, a missing part, a part holding a marker and a marker without its end each become a banner and
    /// an error, while the rest of the screen is kept.
    #[test]
    fn bad_parts_become_banners() {
        let root = with_parts(&[("ok.html", "<b>ok</b>")]);
        let abs = canon(&root.join("parts/ok.html")).to_string_lossy().into_owned();
        for src in ["../flow.json", "parts/../flow.json", "flow.json", abs.as_str(), "/etc/passwd", "C:/x.html", "parts/none.html"] {
            let (html, errors) = assemble(&root, &format!(r#"<p>before</p><af-part src="{src}"></af-part><af-part src="parts/ok.html"></af-part>"#));
            assert_eq!(errors.len(), 1, "{src}: {errors:?}");
            assert!(html.starts_with("<p>before</p><div data-af-part-error") && html.ends_with("<b>ok</b>"), "{src}: {html}");
        }
        let (html, errors) = assemble(&root, r#"<af-part src="parts/ok.html"><p>end</p>"#);
        assert!(errors[0].contains("no </af-part>") && html.ends_with("<p>end</p>"), "{errors:?}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_part_inside_a_part_takes_the_swaps_of_each_use() {
        let button = r#"<button class="btn">Save</button>"#;
        let bar = r#"<div class="bar"><i>Cancel</i><af-part src="parts/button.html"><af-set from="Save" to="Send"></af-set></af-part></div>"#;
        let modal = r#"<dialog><h1>Title</h1><af-part src="parts/bar.html"></af-part><af-part src="parts/button.html"></af-part></dialog>"#;
        let root = with_parts(&[("button.html", button), ("bar.html", bar), ("modal.html", modal)]);
        let page = r#"<af-part src="parts/modal.html"><af-set from="Title" to="New order"></af-set><af-set from="Send" to="Place"></af-set></af-part><af-part src="parts/modal.html"></af-part>"#;
        let one = |title: &str, send: &str| format!(r#"<dialog><h1>{title}</h1><div class="bar"><i>Cancel</i><button class="btn">{send}</button></div><button class="btn">Save</button></dialog>"#);
        assert_eq!(assemble(&root, page), (one("New order", "Place") + &one("Title", "Send"), Vec::new()));
        std::fs::write(root.join("s.html"), r#"<h2>x</h2><af-part src="parts/modal.html"></af-part>"#).unwrap();
        let got = page_of(&canon(&root), &canon(&root).join("s.html")).unwrap();
        let of = |text: &str| { let n = got.html.find(text).unwrap(); got.parts.iter().find(|(r, _)| r.contains(&n)).map(|(_, p)| p.as_str()) };
        assert_eq!((of("Title"), of("Cancel"), of("Send"), of("Save"), of("<h2>")),
                   (Some("parts/modal.html"), Some("parts/bar.html"), Some("parts/button.html"), Some("parts/button.html"), None));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn parts_that_hold_each_other_in_a_circle_say_which_ones() {
        let to = |p: &str| format!(r#"<p>{p}</p><af-part src="parts/{p}.html"></af-part>"#);
        let (a, b, me) = (to("b"), to("a"), to("me"));
        let root = with_parts(&[("a.html", &a), ("b.html", &b), ("me.html", &me)]);
        let (html, errors) = assemble(&root, r#"<af-part src="parts/a.html"></af-part><h1>rest</h1>"#);
        assert_eq!(errors, ["parts hold each other in a circle: parts/a.html → parts/b.html → parts/a.html"]);
        assert!(html.contains("data-af-part-error") && html.ends_with("<h1>rest</h1>"), "{html}");
        assert_eq!(assemble(&root, r#"<af-part src="parts/me.html"></af-part>"#).1, ["parts hold each other in a circle: parts/me.html → parts/me.html"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A parts/ folder that is a symbolic link to a folder outside the flow is refused, with the banner on the screen.
    #[cfg(unix)]
    #[test]
    fn a_parts_folder_linked_outside_is_refused() {
        let outside = with_parts(&[("secret.html", "<b>secret</b>")]);
        let root = std::env::temp_dir().join(format!("anyfeedback-parts-{:016x}", rand::random::<u64>()));
        std::fs::create_dir_all(&root).unwrap();
        std::os::unix::fs::symlink(outside.join("parts"), root.join("parts")).unwrap();
        let (html, errors) = assemble(&root, r#"<af-part src="parts/secret.html"></af-part>"#);
        assert!(errors.len() == 1 && errors[0].contains("not a link"), "{errors:?}");
        assert!(html.starts_with("<div data-af-part-error") && !html.contains("secret</b>"), "{html}");
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&outside).unwrap();
    }

    /// A screen whose parts would make it pass MAX_HTML stops at the limit with one banner and one error.
    #[test]
    fn an_assembled_screen_stops_at_the_size_limit() {
        let big = "x".repeat(10 * 1024);
        let root = with_parts(&[("big.html", big.as_str())]);
        let (html, errors) = assemble(&root, &r#"<af-part src="parts/big.html"></af-part>"#.repeat(10_000));
        assert_eq!(errors.len(), 1, "{:?}", &errors[..errors.len().min(3)]);
        assert!(errors[0].contains("passes 20 MB") && html.contains("data-af-part-error"));
        assert!(html.len() as u64 <= MAX_HTML + 2048, "{}", html.len());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_base_is_kept_once_per_hash_and_only_real_edits_are_listed() {
        let root = std::env::temp_dir().join(format!("anyfeedback-base-{:016x}", rand::random::<u64>()));
        init(&root, "Base").unwrap();
        std::fs::create_dir_all(root.join("shared")).unwrap();
        std::fs::write(root.join("shared/app.css"), "h1{color:red}").unwrap();
        let img = format!("data:image/png;base64,{}", base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [7u8; 3000]));
        let src = root.join("page.src");
        let html = |t: &str| format!("<html><head><link rel=\"stylesheet\" href=\"../shared/app.css\"></head><body><header><b>Menu</b></header><h1>{t}</h1><img src=\"{img}\"></body></html>");
        let add = |id: &str, t: &str| { std::fs::write(&src, html(t)).unwrap(); add_version(&root, None, id, "S", (1440, 900), None, Html::File(&src)).unwrap(); };
        let list = |id: &str| changes(&root, id).unwrap()["changes"].clone();
        let bases = || std::fs::read_dir(root.join("base")).unwrap().count();
        add("a", "One");
        assert!(changes(&root, "a").unwrap_err().to_string().contains("no base"));
        keep_base(&canon(&root), &[json!("a")]).unwrap();
        add("b", "One");
        keep_base(&canon(&root), &[json!("b")]).unwrap();
        extract_parts(&root).unwrap();
        let now = std::fs::read_to_string(root.join("screens/a.html")).unwrap();
        assert!(now.contains("<af-part") && now.contains("shared/assets/"), "{now}");
        assert_eq!((list("a"), list("b")), (json!([]), json!([])));
        let rev = || load(&root).unwrap().data["screens"][0]["rev"].clone();
        let before = rev();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::remove_dir_all(root.join("base")).unwrap();
        keep_base(&canon(&root), &[json!("a"), json!("b")]).unwrap();
        assert_eq!(rev(), before);
        std::fs::write(root.join("parts/header.html"), "<header><b>Menu 2</b></header>").unwrap();
        std::fs::write(root.join("shared/app.css"), "h1{color:blue}").unwrap();
        assert_eq!(list("a"), json!([
            {"change": "text", "selector": "body > header:nth-of-type(1) > b:nth-of-type(1)", "tag": "b", "part": "parts/header.html", "from": "Menu", "to": "Menu 2"},
            {"change": "css", "selector": "h1", "file": "shared/app.css", "from": "color:red", "to": "color:blue"}]));
        assert_eq!(list("a"), list("b"));
        for _ in 0..3 {
            std::fs::write(root.join("shared/app.css"), format!("h1{{color:{}}}", rand::random::<u32>())).unwrap();
            keep_base(&canon(&root), &[json!("a"), json!("b")]).unwrap();
            assert_eq!(list("a"), json!([]));
        }
        assert!(bases() <= 4, "{}", bases());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A menu whose items share one tag gets the active item swapped by widened `<af-set>`s, and every screen assembles back to
    /// its HTML byte for byte; a block found in one screen only stays in it.
    #[test]
    fn extracting_a_menu_of_repeated_items_gives_back_every_screen() {
        let root = std::env::temp_dir().join(format!("anyfeedback-extract-{:016x}", rand::random::<u64>()));
        init(&root, "Extract").unwrap();
        let li = |me: usize| (0..3).map(|i| format!("<li class=\"i{}\"><a href=\"/{i}\">{i}</a></li>", if i == me { " on" } else { "" })).collect::<String>();
        let pages: Vec<String> = (0..3).map(|me| format!("<body>\r\n<nav><ul>{}</ul></nav>{}<main>{me}</main></body>", li(me), if me == 1 { "<footer>only</footer>" } else { "" })).collect();
        for (i, html) in pages.iter().enumerate() {
            let f = root.join(format!("{i}.src"));
            std::fs::write(&f, html).unwrap();
            add_version(&root, None, &format!("s{i}"), "S", (1440, 900), None, Html::File(&f)).unwrap();
        }
        let out = extract_parts(&root).unwrap();
        assert_eq!(out["screens"], json!(["s0", "s1", "s2"]), "{out}");
        assert_eq!(out["parts"].as_array().unwrap().len(), 1, "{out}");
        for (i, html) in pages.iter().enumerate() {
            let now = std::fs::read_to_string(root.join(format!("screens/s{i}.html"))).unwrap();
            assert!(now.contains("<af-part src=\"parts/nav.html\">"), "{now}");
            assert_eq!(assemble(&root, &now), (html.clone(), vec![]));
        }
        assert!(std::fs::read_to_string(root.join("screens/s1.html")).unwrap().contains("<footer>only</footer>"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
