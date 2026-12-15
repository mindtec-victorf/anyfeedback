use crate::{Error, Result};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::UNIX_EPOCH;

pub const MAX_HTML: u64 = 20 * 1024 * 1024;
pub const KINDS: [&str; 7] = ["request", "server", "service", "queue", "worker", "db", "external"];
static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9-]{0,62}$").unwrap());
static ABS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([a-zA-Z]:)?[\\/]|^[a-zA-Z]:").unwrap());
static WRITE: Mutex<()> = Mutex::new(());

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

/// Return the absolute, symlink-free form of `p` when it exists, or `p` made absolute against the current folder otherwise.
pub fn canon(p: &Path) -> PathBuf {
    match std::fs::canonicalize(p) {
        Ok(c) => plain(c),
        Err(_) => std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()),
    }
}

/// Return a JSON rendering of `v` for error messages, "None" when it is missing.
fn show(v: Option<&Value>) -> String {
    v.map(|x| x.to_string()).unwrap_or_else(|| "None".into())
}

/// Return the resolved path of the HTML file `rel` inside the flow folder `root`; fail with `Bad` when `rel` is not a relative
/// path, points outside `root`, does not exist or is larger than MAX_HTML.
fn screen_file(root: &Path, rel: Option<&Value>) -> Result<PathBuf> {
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
    let meta = std::fs::metadata(&p).ok().filter(|m| m.is_file()).ok_or_else(|| Error::Bad(format!("screen file missing: {r}")))?;
    if meta.len() > MAX_HTML {
        return Err(Error::Bad(format!("screen file larger than 20 MB: {r}")));
    }
    Ok(p)
}

/// Return the resolved path of the file `rel` (relative to `folder`, with / separators) when it is a file inside `folder` of at
/// most MAX_HTML bytes; fail with `NotFound` otherwise, including for paths that climb out of `folder`.
pub fn resolve(folder: &Path, rel: &str) -> Result<PathBuf> {
    let root = canon(folder);
    let p = canon(&root.join(rel));
    let ok = p.starts_with(&root) && p != root && std::fs::metadata(&p).map(|m| m.is_file() && m.len() <= MAX_HTML).unwrap_or(false);
    if ok { Ok(p) } else { Err(Error::NotFound(rel.into())) }
}

/// Return the modification time of `p` in nanoseconds since the epoch, or 0 when it cannot be read.
fn mtime_ns(p: &Path) -> u128 {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0)
}

/// Return every file under `root`, walking sub-folders; fail with the first folder that cannot be read.
fn walk(root: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d)? {
            let e = e?;
            let t = e.file_type()?;
            if t.is_dir() { todo.push(e.path()); } else if t.is_file() { out.push(e.path()); }
        }
    }
    Ok(out)
}

/// Return the newest modification time in ns of the files under `root` that are neither HTML nor flow.json (stylesheets, images
/// and fonts shared by the screens), or 0 when there are none.
fn assets_mtime(root: &Path) -> u128 {
    walk(root).unwrap_or_default().iter().filter(|p| {
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        ext != "html" && ext != "htm" && !name.starts_with(".flow.json") && !name.starts_with("flow.json")
    }).map(|p| mtime_ns(p)).max().unwrap_or(0)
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
fn items<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

/// Return `v` when it is a hex CSS color ("#rgb" or "#rrggbb"), else null.
fn color(v: Option<&Value>) -> Value {
    match v.and_then(Value::as_str) {
        Some(c) if (c.len() == 4 || c.len() == 7) && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit()) => json!(c),
        _ => Value::Null,
    }
}

/// Validate the `backend` section of flow.json and return it as {nodes, wires, steps}, or null when absent. `nodes` lists
/// {id, kind, title, rows, code, join, x, y}: `kind` is one of KINDS ("service" when missing), `rows` up to 40 [key, value] text
/// pairs, `code` a short text shown in monospace, `join` how the node waits for its incoming wires ("all" of them, "any" one
/// of them, or null when unsaid) and `x`/`y` the position or null. `wires` lists {id, from, to, step, label},
/// `step` being the number (1 or more) of the step the wire belongs to, or null. `steps` lists {title, text}. Fail with `Bad`
/// when the section is not an object, an id is invalid or repeated, a kind is unknown, a join is not "all" or "any", a row is not a pair, a step is not a
/// positive integer or a wire names a node that does not exist.
fn backend(data: Option<&Value>) -> Result<Value> {
    let b = match data {
        None | Some(Value::Null) => return Ok(Value::Null),
        Some(b @ Value::Object(_)) => b,
        Some(_) => return Err(Error::Bad("backend must be an object".into())),
    };
    let (mut nodes, mut seen) = (Vec::new(), HashSet::new());
    for n in items(b, "nodes") {
        let nid = check_id(n.get("id"), &mut seen, "backend node")?;
        let kind = str_or(n, "kind", "service");
        if !KINDS.contains(&kind.as_str()) {
            return Err(Error::Bad(format!("backend node {nid} kind must be one of {}: {kind:?}", KINDS.join(", "))));
        }
        let rows = match n.get("rows") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(r)) if r.iter().all(|x| x.as_array().is_some_and(|p| p.len() == 2)) => r.clone(),
            _ => return Err(Error::Bad(format!("backend node {nid} rows must be [key, value] pairs"))),
        };
        let rows: Vec<Value> = rows.iter().take(40).map(|p| json!([text(p.get(0), 80), text(p.get(1), 200)])).collect();
        let join = match n.get("join") {
            None | Some(Value::Null) => Value::Null,
            Some(j) if j == "all" || j == "any" => j.clone(),
            Some(j) => return Err(Error::Bad(format!("backend node {nid} join must be all or any: {j}"))),
        };
        let title: String = str_or(n, "title", &nid).chars().take(120).collect();
        nodes.push(json!({"id": nid, "kind": kind, "title": title, "rows": rows, "code": text(n.get("code"), 2000), "join": join,
                          "x": coord(n.get("x"))?, "y": coord(n.get("y"))?}));
    }
    let (mut wires, mut wseen) = (Vec::new(), HashSet::new());
    for w in items(b, "wires") {
        let wid = check_id(w.get("id"), &mut wseen, "backend wire")?;
        for end in ["from", "to"] {
            if !w.get(end).and_then(Value::as_str).is_some_and(|s| seen.contains(s)) {
                return Err(Error::Bad(format!("backend wire {wid} points to a node that does not exist: {}", show(w.get(end)))));
            }
        }
        let step = match w.get("step") {
            None | Some(Value::Null) => Value::Null,
            Some(v) if v.as_i64().is_some_and(|n| n >= 1) && !v.is_f64() => v.clone(),
            Some(v) => return Err(Error::Bad(format!("backend wire {wid} step must be a positive integer: {v}"))),
        };
        wires.push(json!({"id": wid, "from": w["from"], "to": w["to"], "step": step, "label": text(w.get("label"), 120), "color": color(w.get("color"))}));
    }
    let steps: Vec<Value> = items(b, "steps").iter().filter(|s| s.is_object())
        .map(|s| json!({"title": text(s.get("title"), 120), "text": text(s.get("text"), 2000)})).collect();
    Ok(json!({"nodes": nodes, "wires": wires, "steps": steps}))
}

/// Read and validate `folder`/flow.json (version 1) and return the flow: `data` holds {title, screens, decisions, edges, backend} and
/// `files` maps every screen and variant id to its resolved HTML path. `screens` lists every screen followed by its variants as
/// {id, label, note, path, width, height, x, y, group, state, rev}: `note` is the caption flow.json gives it (up to 200 characters; a variant without one takes its screen's); `path` is the file's path inside the folder with / separators; `x`
/// and `y` the position set in flow.json, or null to let the canvas lay it out; a variant has `group` set to its screen id and
/// takes the screen's size unless it sets its own; in a screen with variants the version named by `chosen` (the screen itself
/// when absent) is "chosen" and the others "archived", and a screen without variants is "active"; `rev` is the newest
/// modification time in milliseconds of the screen's file and of the folder's other files. `decisions` lists the points where
/// the flow splits as {id, label, from, from_selector, x, y}: a question (`label`, up to 120 characters) asked after screen
/// `from`, which the canvas draws as a diamond; its id shares the namespace of the screens. `edges` lists {id, from, to, label,
/// logic, from_selector} between screens and decisions: first, for each decision, the edge "d:<decision>" from its screen
/// (leaving `from_selector`, when set) to it, then the edges of flow.json. `backend` is the optional back-end view checked by `backend`, or null. Fail with `Bad` naming the
/// problem when the file is missing or is not JSON, an id is invalid or repeated, a file lies outside the folder, is missing or
/// is larger than 20 MB, `chosen` names no version of its screen, the screens pass a page limit of [`crate::check_page`] (their
/// versions, the sum of width x height, the sum of their file sizes), or a decision or an edge names a screen or decision that
/// does not exist.
pub fn load(folder: &Path) -> Result<Flow> {
    let root = canon(folder);
    let raw = std::fs::read_to_string(root.join("flow.json")).map_err(|e| Error::Bad(format!("cannot read flow.json: {e}")))?;
    let data: Value = serde_json::from_str(&raw).map_err(|e| Error::Bad(format!("flow.json is not valid JSON: {e}")))?;
    if !data.is_object() || !data.get("version").is_some_and(|v| v.as_i64() == Some(1) && !v.is_f64()) {
        return Err(Error::Bad("flow.json version must be 1".into()));
    }
    let mut seen = HashSet::new();
    let (mut screens, mut files, mut heads) = (Vec::new(), BTreeMap::new(), HashSet::new());
    let assets = assets_mtime(&root);
    for s in items(&data, "screens") {
        let sid = check_id(s.get("id"), &mut seen, "screen")?;
        heads.insert(sid.clone());
        let (width, height) = (size(s.get("width"), 1440)?, size(s.get("height"), 900)?);
        let variants = items(s, "variants");
        let chosen = str_or(s, "chosen", &sid);
        let mut versions = vec![(sid.clone(), s, Value::Null)];
        for v in variants {
            versions.push((check_id(v.get("id"), &mut seen, "variant")?, v, json!(sid)));
        }
        if !versions.iter().any(|(id, _, _)| *id == chosen) {
            return Err(Error::Bad(format!("chosen {chosen:?} is not a version of screen {sid}")));
        }
        for (vid, v, group) in versions {
            let f = screen_file(&root, v.get("file"))?;
            let rel = f.strip_prefix(&root).unwrap_or(&f).to_string_lossy().replace('\\', "/");
            let state = if variants.is_empty() { "active" } else if vid == chosen { "chosen" } else { "archived" };
            let rev = (mtime_ns(&f).max(assets) / 1_000_000) as u64;
            let note = text(v.get("note").or_else(|| if group.is_null() { None } else { s.get("note") }), 200);
            screens.push(json!({"id": vid, "label": str_or(v, "label", &vid), "note": note, "path": rel, "width": size(v.get("width"), width)?,
                                "height": size(v.get("height"), height)?, "x": coord(v.get("x"))?, "y": coord(v.get("y"))?, "group": group,
                                "state": state, "rev": rev}));
            files.insert(vid, f);
        }
    }
    let area = screens.iter().map(|s| s["width"].as_u64().unwrap_or(0).saturating_mul(s["height"].as_u64().unwrap_or(0))).fold(0, u64::saturating_add);
    let bytes = files.values().map(|f| std::fs::metadata(f).map(|m| m.len()).unwrap_or(0)).sum();
    crate::check_page(screens.len() as u64, area, bytes)?;
    let (mut decisions, mut edges) = (Vec::new(), Vec::new());
    for d in items(&data, "decisions") {
        let did = check_id(d.get("id"), &mut seen, "decision")?;
        let from = d.get("from").and_then(Value::as_str).filter(|s| heads.contains(*s))
            .ok_or_else(|| Error::Bad(format!("decision {did} comes from a screen that does not exist: {}", show(d.get("from")))))?.to_string();
        let sel = str_or(d, "from_selector", "");
        edges.push(json!({"id": format!("d:{did}"), "from": from, "to": did, "label": "", "logic": "", "from_selector": sel}));
        decisions.push(json!({"id": did, "label": text(d.get("label"), 120), "from": from, "from_selector": sel,
                              "x": coord(d.get("x"))?, "y": coord(d.get("y"))?}));
        heads.insert(did);
    }
    let mut eseen = HashSet::new();
    for e in items(&data, "edges") {
        let eid = check_id(e.get("id"), &mut eseen, "edge")?;
        for end in ["from", "to"] {
            if !e.get(end).and_then(Value::as_str).is_some_and(|s| heads.contains(s)) {
                return Err(Error::Bad(format!("edge {eid} points to a screen that does not exist: {}", show(e.get(end)))));
            }
        }
        edges.push(json!({"id": eid, "from": e["from"], "to": e["to"], "label": str_or(e, "label", ""), "logic": str_or(e, "logic", ""),
                          "from_selector": str_or(e, "from_selector", ""), "color": color(e.get("color"))}));
    }
    let title = str_or(&data, "title", &root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    let back = backend(data.get("backend"))?;
    Ok(Flow { data: json!({"title": title, "screens": screens, "decisions": decisions, "edges": edges, "backend": back}), files })
}

/// Apply `change` to the parsed `folder`/flow.json and write it back with every other field kept, through a temporary file
/// renamed over flow.json under a process-wide lock; fail with `Bad` when flow.json cannot be read as JSON, and pass on the
/// error of `change`, writing nothing.
fn edit(folder: &Path, change: impl FnOnce(&mut Value) -> Result<()>) -> Result<()> {
    let path = folder.join("flow.json");
    let _g = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let raw = std::fs::read_to_string(&path).map_err(|e| Error::Bad(format!("cannot read flow.json: {e}")))?;
    let mut data: Value = serde_json::from_str(&raw).map_err(|e| Error::Bad(format!("cannot read flow.json: {e}")))?;
    change(&mut data)?;
    let tmp = folder.join(format!(".flow.json.{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string_pretty(&data).unwrap_or_default() + "\n")?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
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
        Ok(())
    })
}

/// Return (newest modification time in ns, file count) over every file under `folder`, so any change to the flow, its screens
/// or their shared assets shows as a different value; (0, 0) when the folder cannot be read.
pub fn signature(folder: &Path) -> (u128, usize) {
    match walk(folder) {
        Ok(files) => (files.iter().map(|p| mtime_ns(p)).max().unwrap_or(0), files.len()),
        Err(_) => (0, 0),
    }
}
