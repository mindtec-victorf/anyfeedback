use crate::{Error, Result};
use serde_json::{json, Map, Value};

/// Most shapes a canvas holds.
pub const MAX_SHAPES: usize = 500;
const MAX_ITEMS: usize = 50;
const KINDS: [&str; 7] = ["section", "text", "list", "check", "question", "note", "arrow"];
const COLORS: [&str; 4] = ["blue", "violet", "amber", "green"];
/// Icons an answer of a question or a back-end node may show, each a name of `PATHS` in assets/ui.js.
pub const ICONS: [&str; 30] = ["box", "card", "clip", "clock", "cloud", "com", "doc", "eye", "folder", "gear", "grid", "inbox", "lap", "left", "link",
    "mon", "ok", "page", "pen", "people", "pho", "right", "rocket", "save", "search", "send", "shield", "stack", "up", "warn"];

/// Return `id` when it is a name a shape or an item may have: 1 to 64 letters, digits, "-" or "_".
fn slug(id: &str) -> Option<&str> {
    ((1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).then_some(id)
}

/// Return the trimmed text `k` of `v`, "" when missing; fail with `Bad` when it is longer than `max` characters.
fn text_of(v: &Value, k: &str, max: usize) -> Result<String> {
    let t = v[k].as_str().unwrap_or("").trim();
    if t.chars().count() > max { return Err(Error::Bad(format!("{k} holds at most {max} characters"))); }
    Ok(t.into())
}

/// Return `v[k]` when it is one of `allowed`, None when missing; fail with `Bad` for any other value.
pub fn one_of<'a>(v: &'a Value, k: &str, allowed: &[&str]) -> Result<Option<&'a str>> {
    if v[k].is_null() { return Ok(None); }
    v[k].as_str().filter(|x| allowed.contains(x)).map(Some).ok_or_else(|| Error::Bad(format!("{k} must be one of {}", allowed.join(", "))))
}

/// Return the items `v` of a list or check, each {id, text} and, with `ticks`, `done`. An item may be only its text; one without an
/// id takes the first free one of i1, i2 and so on. Fail with `Bad` unless there are 1 to 50 items, each with a text of at most 500
/// characters and an id of its own.
fn items_of(v: &Value, ticks: bool) -> Result<Value> {
    let list = v.as_array().filter(|l| (1..=MAX_ITEMS).contains(&l.len())).ok_or_else(|| Error::Bad(format!("items holds 1 to {MAX_ITEMS} items")))?;
    let mut ids: Vec<String> = list.iter().filter_map(|i| i["id"].as_str().map(str::to_string)).collect();
    if ids.iter().enumerate().any(|(n, i)| slug(i).is_none() || ids[..n].contains(i)) { return Err(Error::Bad("each item needs an id of its own, of letters, digits, - or _".into())); }
    let mut out = Vec::new();
    for i in list {
        let text = text_of(&if i.is_string() { json!({"text": i}) } else { i.clone() }, "text", 500)?;
        if text.is_empty() { return Err(Error::Bad("an item needs a text".into())); }
        let id = i["id"].as_str().map(str::to_string).unwrap_or_else(|| {
            let id = (1..).map(|n| format!("i{n}")).find(|n| !ids.contains(n)).unwrap_or_default();
            ids.push(id.clone());
            id
        });
        let mut o = json!({"id": id, "text": text});
        if ticks { o["done"] = json!(i["done"] == true); }
        out.push(o);
    }
    Ok(Value::Array(out))
}

/// Return the end `k` of arrow `v`: {shape} or {artboard, selector?}; fail with `Bad` for anything else.
fn end_of(v: &Value, k: &str) -> Result<Value> {
    let e = &v[k];
    let short = |n: &str| e[n].as_str().filter(|x| !x.is_empty() && x.len() <= 1000);
    match (short("shape"), short("artboard"), short("selector")) {
        (Some(s), None, None) => Ok(json!({"shape": s})),
        (None, Some(a), None) => Ok(json!({"artboard": a})),
        (None, Some(a), Some(s)) => Ok(json!({"artboard": a, "selector": s})),
        _ => Err(Error::Bad(format!("{k} must be {{shape}} or {{artboard, selector}}"))),
    }
}

/// Return the shape described by `v` with id `id`, holding only the fields of its kind, its numbers rounded and its texts trimmed:
/// {id, kind, by?} and, except for an arrow, {x, y, w, h, text}; `color` (blue, violet, amber or green) for a section, `size`
/// (title or body) for a text, `items` for a list or check (see `items_of`), `ask` (the id of its comment) for a question, `detail`
/// for a note, and {from, to, label} for an arrow (see `end_of`). Only a section needs h, which is 40 for the others when missing.
/// Fail with `Bad` for an unknown kind, x or y that is not a number, w or h outside 1 to 100000 or a text of more than 4000
/// characters.
pub fn shape_of(v: &Value, id: String) -> Result<Value> {
    let kind = one_of(v, "kind", &KINDS)?.ok_or_else(|| Error::Bad(format!("kind must be one of {}", KINDS.join(", "))))?;
    let mut out = json!({"id": id, "kind": kind});
    if let Some(by) = one_of(v, "by", &["agent", "person"])? { out["by"] = json!(by); }
    if kind == "arrow" {
        out["from"] = end_of(v, "from")?;
        out["to"] = end_of(v, "to")?;
        out["label"] = json!(text_of(v, "label", 200)?);
        return Ok(out);
    }
    let n = |k: &str| v[k].as_f64().filter(|x| x.is_finite()).ok_or_else(|| Error::Bad(format!("{k} must be a number")));
    let h = if kind != "section" && v["h"].is_null() { 40.0 } else { n("h")? };
    let (x, y, w) = (n("x")?, n("y")?, n("w")?);
    if !(1.0..=100000.0).contains(&w) || !(1.0..=100000.0).contains(&h) { return Err(Error::Bad("w and h go from 1 to 100000".into())); }
    for (k, z) in [("x", x), ("y", y), ("w", w), ("h", h)] { out[k] = json!(z.round()); }
    out["text"] = json!(text_of(v, "text", 4000)?);
    match kind {
        "section" => if let Some(c) = one_of(v, "color", &COLORS)? { out["color"] = json!(c); },
        "text" => if let Some(s) = one_of(v, "size", &["title", "body"])? { out["size"] = json!(s); },
        "list" | "check" => out["items"] = items_of(&v["items"], kind == "check")?,
        "question" => if v["ask"].is_i64() { out["ask"] = v["ask"].clone(); },
        _ => { let d = text_of(v, "detail", 500)?; if !d.is_empty() { out["detail"] = json!(d); } }
    }
    Ok(out)
}

/// Return the shape `old` with the fields sent in `new` in place of its own; its id, `by` and `ask` stay, and an item sent without
/// `done` keeps the tick of the item with its id, or with its text when it has no id. Fail with `Bad` when `new` changes the kind or
/// the result is not a valid shape.
pub fn merged(old: &Value, new: &Value) -> Result<Value> {
    if !new["kind"].is_null() && new["kind"] != old["kind"] { return Err(Error::Bad(format!("shape {} is a {}, not a {}", old["id"], old["kind"], new["kind"]))); }
    let mut out = old.as_object().cloned().unwrap_or_default();
    for (k, v) in new.as_object().into_iter().flatten().filter(|(k, _)| !["id", "by", "ask"].contains(&k.as_str())) { out.insert(k.clone(), v.clone()); }
    for i in out.get_mut("items").and_then(Value::as_array_mut).into_iter().flatten() {
        let text = i.as_str().or(i["text"].as_str()).unwrap_or("").trim().to_string();
        let was = old["items"].as_array().into_iter().flatten().find(|o| if i["id"].is_null() { o["text"] == text.as_str() } else { o["id"] == i["id"] });
        let Some(was) = was else { continue };
        if i.is_string() || i["id"].is_null() { *i = json!({"id": was["id"], "text": text, "done": i["done"]}); }
        if i["done"].is_null() { i["done"] = was["done"].clone(); }
    }
    shape_of(&Value::Object(out), old["id"].as_str().unwrap_or("").into())
}

/// Tell whether `a` and `b` say the same: numbers once rounded, texts once trimmed, anything else when equal.
fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64(), a.as_str(), b.as_str()) {
        (Some(x), Some(y), _, _) => x.round() == y.round(),
        (_, _, Some(x), Some(y)) => x.trim() == y.trim(),
        _ => a == b,
    }
}

/// Return what the agent had written in the fields a person changed: `was` of the shape `old`, with the value `old` has in each field
/// that `new` changes and `was` does not hold yet.
pub fn remember(old: &Value, new: &Value) -> Value {
    let mut was = old["was"].as_object().cloned().unwrap_or_default();
    for (k, v) in new.as_object().into_iter().flatten().filter(|(k, _)| !["id", "kind", "by", "ask", "was"].contains(&k.as_str())) {
        if old[k] != *v && !was.contains_key(k) { was.insert(k.clone(), old[k].clone()); }
    }
    Value::Object(was)
}

/// Return the `was` (see `remember`) that `v`, a shape read from a file, brings for the valid shape `x`: its fields as `shape_of` keeps
/// them, or None when it has none or they do not make a valid shape.
pub fn was_of(x: &Value, v: &Value) -> Option<Value> {
    let sent = v["was"].as_object().filter(|w| !w.is_empty())?;
    let whole = merged(x, &v["was"]).ok()?;
    Some(Value::Object(sent.keys().filter(|k| !whole[k.as_str()].is_null()).map(|k| (k.clone(), whole[k.as_str()].clone())).collect()))
}

/// Return the fields of `new`, written by the agent, that apply to the shape `old`, and the `was` it keeps (see `remember`). A field sent
/// with the value the agent had written before a person changed it is left out, so writing the same again undoes nothing; any other value
/// applies. In `items` this goes item by item, for the text and for the tick, matched by id, or by text when sent without one; an item
/// the person removed stays out unless its text is another.
pub fn respecting(old: &Value, new: &Value) -> (Value, Value) {
    let (mut put, mut was) = (new.clone(), old["was"].as_object().cloned().unwrap_or_default());
    for (k, v) in new.as_object().into_iter().flatten().filter(|(k, _)| *k != "items") {
        match was.get(k) {
            Some(w) if same(v, w) => { put.as_object_mut().map(|o| o.remove(k)); }
            Some(_) => { was.remove(k); }
            None => {}
        }
    }
    if let (Some(before), Some(list)) = (was.get("items").and_then(Value::as_array).cloned(), new["items"].as_array()) {
        let (mut sent, mut keep) = (Vec::new(), Vec::new());
        for i in list {
            let text = i.as_str().or(i["text"].as_str()).unwrap_or("").trim();
            let Some(w) = before.iter().find(|w| if i["id"].is_null() { w["text"] == text } else { w["id"] == i["id"] }) else {
                sent.push(i.clone());
                continue;
            };
            let done = if i["done"].is_null() { &w["done"] } else { &i["done"] };
            keep.push(json!({"id": w["id"], "text": text, "done": done}));
            let Some(now) = old["items"].as_array().into_iter().flatten().find(|n| n["id"] == w["id"]) else {
                if w["text"] != text { sent.push(json!({"id": w["id"], "text": text, "done": done})); }
                continue;
            };
            sent.push(json!({"id": w["id"], "text": if w["text"] == text { now["text"].clone() } else { json!(text) }, "done": if *done == w["done"] { &now["done"] } else { done }}));
        }
        put["items"] = Value::Array(sent);
        was.insert("items".into(), Value::Array(keep));
    }
    (put, Value::Object(was))
}

/// Return the id a new shape takes: the one it was sent with, or `fresh` when it has none; fail with `Bad` for an id that is not 1
/// to 64 letters, digits, "-" or "_".
pub fn id_of(v: &Value, fresh: impl Fn() -> String) -> Result<String> {
    match v["id"].as_str() {
        None => Ok(fresh()),
        Some(i) => slug(i).map(str::to_string).ok_or_else(|| Error::Bad("a shape id holds 1 to 64 letters, digits, - or _".into())),
    }
}

/// Take out of `list` the arrows with an end on a shape that is not there or is itself an arrow.
pub fn prune(list: &mut Vec<Value>) {
    let ids: Vec<Value> = list.iter().filter(|s| s["kind"] != "arrow").map(|s| s["id"].clone()).collect();
    list.retain(|s| s["kind"] != "arrow" || ["from", "to"].iter().all(|k| s[k]["shape"].is_null() || ids.contains(&s[k]["shape"])));
}

/// Return the text that tells the agent how check `s` stands: each item after ☑ when ticked or ☐ when not, on one line.
pub fn ticks(s: &Value) -> String {
    s["items"].as_array().into_iter().flatten().map(|i| format!("{} {}", if i["done"] == true { "☑" } else { "☐" }, i["text"].as_str().unwrap_or(""))).collect::<Vec<_>>().join(" · ")
}

/// Return the shapes of the JSON `text` of a canvas or a file: a list of shapes, or an object with that list under `shapes`.
pub fn read(text: &str) -> Result<Vec<Value>> {
    let v: Value = serde_json::from_str(text).map_err(|e| Error::Bad(format!("not JSON: {e}")))?;
    let list = if v.is_array() { v } else { v["shapes"].clone() };
    list.as_array().filter(|l| l.iter().all(Value::is_object)).cloned().ok_or_else(|| Error::Bad("expected a list of shapes".into()))
}

/// Return the fields of a question that go to its comment, {options, icons, suggest?}. An option is its text or {text, icon}; `icons` has
/// the icon of each option, "" for none, and is null when no option has one. Fail with `Bad` unless `v` has 2 to 6 options of at most 200
/// characters, each icon is one of ICONS and `suggest`, when sent, is the 1-based number of one of them.
pub fn options(v: &Value) -> Result<Map<String, Value>> {
    let (mut opts, mut icons) = (Vec::new(), Vec::new());
    for o in v["options"].as_array().into_iter().flatten() {
        let Some(text) = o.as_str().or(o["text"].as_str()).map(str::trim).filter(|t| !t.is_empty() && t.chars().count() <= 200) else { continue };
        opts.push(text);
        icons.push(one_of(o, "icon", &ICONS)?.unwrap_or(""));
    }
    if !(2..=6).contains(&opts.len()) { return Err(Error::Bad("a question needs 2 to 6 options of at most 200 characters".into())); }
    let mut out = Map::new();
    if !v["suggest"].is_null() {
        let n = v["suggest"].as_u64().filter(|n| (1..=opts.len() as u64).contains(n)).ok_or_else(|| Error::Bad(format!("suggest must name one of the {} options", opts.len())))?;
        out.insert("suggest".into(), json!(n));
    }
    out.insert("options".into(), json!(opts));
    out.insert("icons".into(), if icons.iter().any(|i| !i.is_empty()) { json!(icons) } else { Value::Null });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_drawn_by_the_interface_and_an_unknown_one_is_refused() {
        let ui = include_str!("../skills/anyfeedback/assets/ui.js");
        for i in ICONS { assert!(ui.contains(&format!(" {i}: \"")), "{i}"); }
        let ask = |icon: &str| options(&json!({"options": ["On top", {"text": "On the right", "icon": icon}]}));
        assert_eq!(ask("right").unwrap()["icons"], json!(["", "right"]));
        assert!(ask("nope").unwrap_err().to_string().contains("icon must be one of"));
    }

    #[test]
    fn a_shape_read_from_a_file_keeps_what_the_person_changed_and_drops_a_bad_record() {
        let file = |was: Value| json!({"id": "c", "kind": "check", "x": 1, "y": 2, "w": 90, "items": [{"id": "i1", "text": "Ship", "done": true}], "was": was});
        let read = |v: &Value| shape_of(v, "c".into()).unwrap();
        let v = file(json!({"items": [{"id": "i1", "text": "Ship", "done": false}], "nope": 1}));
        let mut x = read(&v);
        x["was"] = was_of(&x, &v).unwrap();
        assert_eq!(x["was"].as_object().unwrap().len(), 1);
        let (put, _) = respecting(&x, &json!({"id": "c", "items": ["Ship"]}));
        assert_eq!(merged(&x, &put).unwrap()["items"][0]["done"], json!(true));
        let bad = file(json!({"w": -5}));
        assert!(was_of(&read(&bad), &bad).is_none());
    }
}
