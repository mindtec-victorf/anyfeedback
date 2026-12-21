use crate::{flow, node, shelf, Error, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;
use std::path::Path;

const MIN_USES: usize = 3;
const MIN_BYTES: usize = 40;
const MAX_BYTES: usize = 20_000;
const MAX_SUGGESTED: usize = 10;

type Version = (String, String, String);
type Part = (String, String);
type Place = (usize, Range<usize>);

/// Return (id, path in the flow, HTML) of every screen and variant of the flow at `root`, in the order of flow.json; fail with
/// `Bad` when the flow is invalid (see `flow::load`).
fn versions(root: &Path) -> Result<Vec<Version>> {
    let fl = flow::load(root).map_err(|e| Error::Bad(format!("invalid flow: {e}")))?;
    fl.data["screens"].as_array().into_iter().flatten().filter_map(|s| {
        let id = s["id"].as_str()?;
        Some((id, s["path"].as_str()?, fl.files.get(id)?))
    }).map(|(id, rel, p)| Ok((id.to_string(), rel.to_string(), shelf::text(p)?))).collect()
}

/// Return (path in the flow, HTML) of every part of the flow at `root`, sorted by path.
fn parts(root: &Path) -> Result<Vec<Part>> {
    flow::files(root)?.into_iter().filter(|(rel, _)| rel.starts_with("parts/") && rel.ends_with(".html"))
        .map(|(rel, p)| Ok((rel, shelf::text(&p)?))).collect()
}

/// Return the path of the part `name`: itself when it starts with "parts/", else parts/`name`.html.
fn path_of(name: &str) -> String {
    if name.starts_with("parts/") { name.to_string() } else { format!("parts/{}.html", name.trim_end_matches(".html")) }
}

/// Return whether `html` places the part `file` itself.
fn places(html: &str, file: &str) -> bool {
    flow::PART.captures_iter(html).any(|c| &c[1] == file)
}

/// Return (ids of the versions of `vs` that show the part `file`, directly or through other parts, parts of `ps` that hold it the
/// same way).
fn users(file: &str, vs: &[Version], ps: &[Part]) -> (Vec<String>, Vec<String>) {
    let mut held = vec![file.to_string()];
    let mut at = 0;
    while at < held.len() {
        for (p, html) in ps { if !held.contains(p) && places(html, &held[at]) { held.push(p.clone()); } }
        at += 1;
    }
    let shown = vs.iter().filter(|(_, _, html)| held.iter().any(|p| places(html, p))).map(|v| v.0.clone()).collect();
    held.remove(0);
    (shown, held)
}

/// Return the value of the attribute class of `n`, empty when it has none.
fn class(n: &node::Node) -> &str {
    n.attrs.iter().find(|(k, _)| k == "class").map_or("", |(_, v)| v)
}

/// Return the parts of the flow at `root` and the smaller components it repeats, changing nothing: {parts: [{file, bytes,
/// screens: the versions that show it, parts: the parts that hold it}], suggestions: [{artboard, selector, name, uses, screens,
/// bytes}]}. A suggestion is an element of 40 bytes to 20 KB used three times or more across two or more versions, with the
/// same class, the same tags inside and at most `flow::MAX_SETS` differing texts or tags, and `extract` takes its artboard,
/// selector and name; `<main>` and one that only appears inside a larger suggestion are left out, and the ten that repeat the most bytes are
/// listed first. Fail with `Bad` when the flow is invalid.
pub fn list(root: &Path) -> Result<Value> {
    let root = flow::canon(root);
    let (vs, ps) = (versions(&root)?, parts(&root)?);
    let listed: Vec<Value> = ps.iter().map(|(f, html)| {
        let (screens, held) = users(f, &vs, &ps);
        json!({"file": f, "bytes": html.len(), "screens": screens, "parts": held})
    }).collect();
    Ok(json!({"parts": listed, "suggestions": suggested(&root, &vs)?}))
}

/// Return the suggestions of `list` for the versions `vs` of the flow whose canonical folder is `root`.
fn suggested(root: &Path, vs: &[Version]) -> Result<Vec<Value>> {
    let mut alike: BTreeMap<(String, String), Vec<Place>> = BTreeMap::new();
    for (i, (_, _, html)) in vs.iter().enumerate() {
        for n in node::tree(html)?.iter().skip(1).filter(|n| n.tag != "main" && !n.tag.starts_with("af-") && !n.sel.is_empty() && !node::SKIP.contains(&n.tag.as_str()) && n.end > n.open) {
            let text = &html[n.at..n.end];
            if (MIN_BYTES..=MAX_BYTES).contains(&text.len()) { alike.entry((class(n).to_string(), flow::shape(text))).or_default().push((i, n.at..n.end)); }
        }
    }
    let text = |p: &Place| &vs[p.0].2[p.1.clone()];
    let mut groups: Vec<Vec<Place>> = alike.into_values().map(|mut g| {
        let base = text(&g[0]).to_string();
        g.retain(|p| flow::sets(&base, text(p), true).is_some());
        g
    }).filter(|g| g.len() >= MIN_USES && g.iter().map(|p| p.0).collect::<HashSet<_>>().len() >= 2).collect();
    groups.sort_by_key(|g| std::cmp::Reverse(text(&g[0]).len()));
    let mut kept: Vec<Vec<Place>> = Vec::new();
    for g in groups {
        let inside = |p: &Place| kept.iter().flatten().any(|k| k.0 == p.0 && k.1.start <= p.1.start && p.1.end <= k.1.end);
        if !g.iter().all(inside) { kept.push(g); }
    }
    kept.sort_by_key(|g| std::cmp::Reverse(g.iter().map(|p| p.1.len()).sum::<usize>()));
    let mut out = Vec::new();
    for g in kept.iter().take(MAX_SUGGESTED) {
        let (id, _, html) = &vs[g[0].0];
        let (page, piece) = (flow::assemble(root, html).0, flow::assemble(root, text(&g[0])).0);
        let nodes = node::tree(&page)?;
        let Some(n) = nodes.iter().skip(1).find(|n| !n.sel.is_empty() && page[n.at..n.end] == piece) else { continue };
        let mut screens: Vec<&str> = g.iter().map(|p| vs[p.0].0.as_str()).collect();
        screens.dedup();
        out.push(json!({"artboard": id, "selector": n.sel, "name": named(n), "uses": g.len(), "screens": screens, "bytes": piece.len()}));
    }
    Ok(out)
}

/// Return a name for a part made of the element `n`: its first class, else its tag.
fn named(n: &node::Node) -> String {
    crate::cli::slug(class(n).split_whitespace().next().unwrap_or(&n.tag))
}

/// Return the part `name` (its path, or its file name without .html) of the flow at `root`: {file, html (long `data:` URIs
/// elided, see `node::elide`), outline (see `node::outline`, whose selectors `patch` takes), screens, parts} (see `list`). Fail
/// with `Bad` when there is no such part (see `flow::read_part`) or the flow is invalid.
pub fn get(root: &Path, name: &str) -> Result<Value> {
    let (root, file) = (flow::canon(root), path_of(name));
    let html = flow::read_part(&root, &file).map_err(Error::Bad)?;
    let (screens, held) = users(&file, &versions(&root)?, &parts(&root)?);
    Ok(json!({"file": file, "html": node::elide(&html), "outline": node::outline(&html, None, 2048)?["outline"], "screens": screens, "parts": held}))
}

/// Move the element `sel` picks in version `artboard` of the flow at `root`, as the canvas shows it, into the new part `name`
/// (its first class or its tag when None), and place that part wherever the flow repeats it: in every version and part, each
/// element with the same tag, class and tags inside that differs in at most `flow::MAX_SETS` texts or tags becomes an
/// `<af-part>` with one `<af-set>` per difference. The element may hold other parts, which stay parts inside the new one.
/// Return {file, uses: how many elements became the part, screens and parts that show or hold it (see `list`), skipped: the
/// files left as they were because the part would change what they show}. Fail with `NotFound` for an unknown version or
/// element, with `Conflict` when the part exists with other content, and with `Bad` when the element crosses the edge of a part or
/// parts/ is a link.
pub fn extract(root: &Path, artboard: &str, sel: &str, name: Option<&str>) -> Result<Value> {
    let root = flow::canon(root);
    let (vs, ps) = (versions(&root)?, parts(&root)?);
    let (_, own, html) = vs.iter().find(|v| v.0 == artboard).ok_or_else(|| Error::NotFound(artboard.into()))?;
    let picked = node::get(&flow::assemble(&root, html).0, sel, false)?.0;
    let mut files: Vec<(&str, &str)> = vec![(own.as_str(), html.as_str())];
    for (rel, html) in vs.iter().map(|v| (&v.1, &v.2)).chain(ps.iter().map(|p| (&p.0, &p.1))) {
        if !files.iter().any(|f| f.0 == rel) { files.push((rel.as_str(), html.as_str())); }
    }
    let trees: Vec<Vec<node::Node>> = files.iter().map(|f| node::tree(f.1)).collect::<Result<_>>()?;
    let (raw, tag, cls, plain) = files.iter().zip(&trees).find_map(|((_, html), nodes)| nodes.iter().skip(1).filter(|n| n.end > n.open)
            .find(|n| flow::assemble(&root, &html[n.at..n.end]).0 == picked).map(|n| (html[n.at..n.end].to_string(), n.tag.clone(), class(n).to_string(), named(n))))
        .ok_or_else(|| Error::Bad(format!("the element {:?} picks crosses the edge of a part: pick one that holds whole parts, or one inside the part (part-get)", sel.trim())))?;
    let dir = root.join("parts");
    if flow::canon(&dir) != dir { return Err(Error::Bad("parts/ is a link to outside the flow".into())); }
    let file = match name {
        Some(n) => path_of(&crate::cli::slug(n.trim_start_matches("parts/").trim_end_matches(".html"))),
        None => (1..).map(|n| path_of(&if n == 1 { plain.clone() } else { format!("{plain}-{n}") }))
            .find(|f| ps.iter().all(|p| p.0 != *f || p.1 == raw)).unwrap_or_default(),
    };
    let had = ps.iter().find(|p| p.0 == file);
    if had.is_some_and(|p| p.1 != raw) { return Err(Error::Conflict(format!("{file} holds something else: give another --name"))); }
    shelf::write_all(&root, &[(file.clone(), Some(raw.clone().into_bytes()))])?;
    let (mut changes, mut skipped, mut uses) = (Vec::new(), Vec::new(), 0);
    for ((rel, html), nodes) in files.iter().zip(&trees).filter(|((rel, _), _)| **rel != *file) {
        let (mut new, mut at, mut n_uses) = (String::new(), 0, 0);
        for n in nodes.iter().skip(1).filter(|n| n.end > n.open && n.tag == tag && class(n) == cls) {
            if n.at < at { continue; }
            let Some(swaps) = flow::sets(&picked, &flow::assemble(&root, &html[n.at..n.end]).0, true) else { continue };
            new += &html[at..n.at];
            new += &flow::placed(&file, &swaps);
            at = n.end;
            n_uses += 1;
        }
        if n_uses == 0 { continue; }
        new += &html[at..];
        if flow::assemble(&root, &new) == flow::assemble(&root, html) {
            changes.push((rel.to_string(), Some(new.into_bytes())));
            uses += n_uses;
        } else {
            skipped.push(rel.to_string());
        }
    }
    if changes.is_empty() {
        if had.is_none() { shelf::write_all(&root, &[(file, None)])?; }
        return Err(Error::Bad("with the part placed no screen would show the same page, so nothing was changed".into()));
    }
    shelf::write_all(&root, &changes)?;
    let (screens, held) = users(&file, &versions(&root)?, &parts(&root)?);
    Ok(json!({"file": file, "uses": uses, "screens": screens, "parts": held, "skipped": skipped}))
}

/// Change the part `name` (see `get`) of the flow at `root`, which changes every version that shows it, and return {file, screens,
/// parts (see `list`), bytes_before, bytes_after}: the element `sel` picks in the part gets `op` (see `node::patch`), or, with no
/// `sel`, `Op::Html` replaces the whole part. Fail with `Bad`, changing nothing, when there is no such part, when a version could
/// no longer place its parts (an `<af-set>` whose `from` is gone, or parts that hold each other), naming that version and the
/// reason, or when another `op` has no `sel`; and as `node::patch` fails.
pub fn patch(root: &Path, name: &str, sel: Option<&str>, op: &node::Op) -> Result<Value> {
    let (root, file) = (flow::canon(root), path_of(name));
    let old = flow::read_part(&root, &file).map_err(Error::Bad)?;
    let new = match (sel, op) {
        (Some(s), _) => node::patch(&old, s, op)?.0,
        (None, node::Op::Html(h)) => h.clone(),
        _ => return Err(Error::Bad("text and attr need the selector of an element of the part".into())),
    };
    let vs = versions(&root)?;
    let before: Vec<Vec<String>> = vs.iter().map(|v| flow::assemble(&root, &v.2).1).collect();
    shelf::write(&root.join(&file), new.as_bytes())?;
    let broken = vs.iter().zip(&before).find_map(|(v, had)| flow::assemble(&root, &v.2).1.into_iter().find(|e| !had.contains(e)).map(|e| format!("{}: {e}", v.0)));
    if let Some(why) = broken {
        shelf::write(&root.join(&file), old.as_bytes())?;
        return Err(Error::Bad(format!("{file} was not changed, because a screen could not place it any more: {why}")));
    }
    let (screens, held) = users(&file, &vs, &parts(&root)?);
    Ok(json!({"file": file, "screens": screens, "parts": held, "bytes_before": old.len(), "bytes_after": new.len()}))
}

/// Put the content of the part `name` (see `get`), with the swaps of each use, in the place of that part in version `artboard` of
/// the flow at `root`, so later changes of the part no longer reach it, and return {artboard, file, uses: how many places changed}.
/// The parts inside it stay parts, unless a swap reaches into them. The part itself is kept. Fail with `NotFound` for an
/// unknown version and with `Bad` when it does not place that part itself.
pub fn detach(root: &Path, artboard: &str, name: &str) -> Result<Value> {
    let (root, file) = (flow::canon(root), path_of(name));
    let (_, rel, html) = versions(&root)?.into_iter().find(|v| v.0 == artboard).ok_or_else(|| Error::NotFound(artboard.into()))?;
    let body = flow::read_part(&root, &file).map_err(Error::Bad)?;
    let mut uses = 0;
    let new = flow::PART.replace_all(&html, |c: &regex::Captures| {
        if c[1] != file { return c[0].to_string(); }
        uses += 1;
        flow::swap(&body, &file, &c[2]).unwrap_or_else(|_| flow::assemble(&root, &c[0]).0)
    }).into_owned();
    if uses == 0 { return Err(Error::Bad(format!("{artboard} does not place {file} itself; part-get lists the parts that hold it"))); }
    shelf::write(&root.join(rel), new.as_bytes())?;
    Ok(json!({"artboard": artboard, "file": file, "uses": uses}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Return a new flow folder with one screen s0, s1, … per page of `pages`.
    fn flow_of(pages: &[String]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("anyfeedback-partverbs-{:016x}", rand::random::<u64>()));
        let screens: Vec<Value> = (0..pages.len()).map(|i| json!({"id": format!("s{i}"), "label": format!("S{i}"), "file": format!("screens/s{i}.html")})).collect();
        shelf::write_all(&root, &[("flow.json".into(), Some(json!({"version": 1, "title": "T", "screens": screens}).to_string().into_bytes()))]).unwrap();
        for (i, p) in pages.iter().enumerate() { shelf::write_all(&root, &[(format!("screens/s{i}.html"), Some(p.clone().into_bytes()))]).unwrap(); }
        flow::canon(&root)
    }

    fn page(i: usize) -> String {
        format!(r#"<html><body><header class="top"><b>Acme</b><nav><a href="/">Orders</a></nav></header><main><h1>Page {i}</h1><button class="btn primary" type="button">Save {i}</button></main></body></html>"#)
    }

    fn shown(root: &Path) -> Vec<String> {
        versions(root).unwrap().iter().map(|v| flow::assemble(root, &v.2).0).collect()
    }

    #[test]
    fn importing_extracts_only_the_large_blocks_and_part_list_suggests_the_smaller_without_applying() {
        let root = flow_of(&(0..3).map(page).collect::<Vec<_>>());
        assert_eq!(flow::extract_parts(&root).unwrap()["parts"][0]["file"], json!("parts/header.html"));
        let before = flow::files(&root).unwrap().into_iter().map(|(r, p)| (r, shelf::text(&p).unwrap())).collect::<Vec<_>>();
        let got = list(&root).unwrap();
        assert_eq!(got["parts"], json!([{"file": "parts/header.html", "bytes": before.iter().find(|f| f.0 == "parts/header.html").unwrap().1.len(), "screens": ["s0", "s1", "s2"], "parts": []}]));
        assert_eq!(got["suggestions"], json!([{"artboard": "s0", "selector": "body > main:nth-of-type(1) > button:nth-of-type(1)", "name": "btn", "uses": 3, "screens": ["s0", "s1", "s2"],
                                               "bytes": r#"<button class="btn primary" type="button">Save 0</button>"#.len()}]));
        assert_eq!(flow::files(&root).unwrap().into_iter().map(|(r, p)| (r, shelf::text(&p).unwrap())).collect::<Vec<_>>(), before);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn extracting_and_patching_a_part_changes_every_artboard() {
        let root = flow_of(&(0..3).map(page).collect::<Vec<_>>());
        let before = shown(&root);
        let got = extract(&root, "s1", "button", Some("Main button")).unwrap();
        assert_eq!((got["file"].clone(), got["uses"].clone(), got["screens"].clone()), (json!("parts/main-button.html"), json!(3), json!(["s0", "s1", "s2"])));
        assert_eq!(shown(&root), before);
        assert_eq!(patch(&root, "main-button", Some("button"), &node::Op::Attr("class".into(), Some("btn large".into()))).unwrap()["screens"], json!(["s0", "s1", "s2"]));
        for (i, html) in shown(&root).iter().enumerate() { assert!(html.contains(&format!(r#"<button class="btn large" type="button">Save {i}</button>"#)), "{html}"); }
        let gone = patch(&root, "main-button", None, &node::Op::Html("<button>Go</button>".into()));
        assert!(matches!(&gone, Err(Error::Bad(m)) if m.contains("s0") && m.contains("af-set")), "{gone:?}");
        assert!(shown(&root)[0].contains("Save 0"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_part_extracted_around_another_keeps_it_inside_and_detach_frees_one_screen() {
        let root = flow_of(&(0..2).map(page).collect::<Vec<_>>());
        let before = shown(&root);
        extract(&root, "s0", "nav", None).unwrap();
        let got = extract(&root, "s0", "header", None).unwrap();
        assert_eq!(got["file"], json!("parts/top.html"));
        assert_eq!(get(&root, "nav").unwrap()["parts"], json!(["parts/top.html"]));
        assert_eq!(shown(&root), before);
        assert_eq!(detach(&root, "s1", "top").unwrap()["uses"], json!(1));
        assert_eq!(shown(&root), before);
        patch(&root, "top", Some("b"), &node::Op::Text("Acme 2".into())).unwrap();
        let now = shown(&root);
        assert!(now[0].contains("Acme 2") && !now[1].contains("Acme 2"));
        patch(&root, "nav", Some("a"), &node::Op::Text("All orders".into())).unwrap();
        assert!(shown(&root).iter().all(|h| h.contains("All orders")));
        assert!(matches!(detach(&root, "s0", "nav"), Err(Error::Bad(_))));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
