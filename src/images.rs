use crate::flow::{assemble, canon, fresh, is_link, items, load, read, scratch, staged};
use crate::{Error, Result};
use base64::Engine;
use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

pub const MIN_BYTES: usize = 2048;
static FILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:\.\.?/)+shared/assets/").unwrap());
static URI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"data:([a-zA-Z0-9.+/-]+);base64,([A-Za-z0-9+/]+={0,2})").unwrap());

/// Return the file extension for the MIME type `mime` of an image or font the flow keeps in shared/assets/: AnySnap's table
/// (raster images and fonts) plus SVG, or None for any other type.
fn ext(mime: &str) -> Option<&'static str> {
    Some(match mime.to_ascii_lowercase().as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/avif" => "avif",
        "image/x-icon" | "image/vnd.microsoft.icon" => "ico",
        "image/svg+xml" => "svg",
        "font/woff2" => "woff2",
        "font/woff" => "woff",
        "font/ttf" => "ttf",
        "font/otf" => "otf",
        _ => return None,
    })
}

/// Return (file name, bytes) of the data URI `uri`, a match of `URI`, when it is a base64 image or font of a type `ext` knows, its payload decodes
/// to at least MIN_BYTES bytes and encodes back to the same text (so the file holds exactly what the browser decoded), the name
/// being the first 16 hex digits of the SHA-256 of the bytes and the extension, as AnySnap names the files it fetches; None
/// otherwise.
fn asset(uri: &str) -> Option<(String, Vec<u8>)> {
    let (mime, data) = uri.strip_prefix("data:")?.split_once(";base64,")?;
    let e = ext(mime)?;
    let engine = base64::engine::general_purpose::STANDARD;
    let bytes = engine.decode(data).ok()?;
    if bytes.len() < MIN_BYTES || engine.encode(&bytes) != data { return None; }
    let sha = Sha256::digest(&bytes);
    let hex: String = sha.iter().take(8).map(|b| format!("{b:02x}")).collect();
    Some((format!("{hex}.{e}"), bytes))
}

/// Return the path from the folder of `file` to `root`/shared/assets/`name`, with / separators, for a file inside `root`.
fn link(root: &Path, file: &Path, name: &str) -> String {
    let depth = file.parent().and_then(|d| d.strip_prefix(root).ok()).map_or(0, |d| d.components().count());
    format!("{}shared/assets/{name}", "../".repeat(depth))
}

/// Return `text` with every data URI that is a key of `to` replaced by its value.
fn swap(text: &str, to: &BTreeMap<String, String>) -> String {
    URI.replace_all(text, |c: &regex::Captures| to.get(&c[0]).cloned().unwrap_or_else(|| c[0].to_string())).into_owned()
}

/// Return `text` with every image or font it carries inline as a data URI that `asset` reads, and every address of a file of
/// shared/assets/, written as `shared/assets/<name>`, so the same image reads the same inline or as a file and from any folder.
pub(crate) fn named(text: &str) -> String {
    let (mut inline, mut from) = (String::new(), 0);
    for m in URI.find_iter(text) {
        let Some((name, _)) = asset(m.as_str()) else { continue };
        inline.push_str(&text[from..m.start()]);
        inline.push_str(&format!("shared/assets/{name}"));
        from = m.end();
    }
    inline.push_str(&text[from..]);
    FILE.replace_all(&inline, "shared/assets/").into_owned()
}

/// Write `body` to `dest` through a staged file renamed over it; fail when `dest` is a symbolic link or the write fails,
/// removing the staged file.
pub(crate) fn put(dest: &Path, body: &[u8]) -> Result<()> {
    let tmp = staged(dest)?;
    let done = std::fs::write(&tmp, body).map_err(Error::from).and_then(|_| {
        if is_link(dest) { return Err(Error::Bad(format!("{} is a symbolic link", dest.display()))); }
        std::fs::rename(&tmp, dest).map_err(Error::from)
    });
    if done.is_err() { let _ = std::fs::remove_file(&tmp); }
    done
}

/// Move each base64 data URI of an image or font (see `asset`) that the screens and variants of the flow in `folder` use in two
/// or more of them, with their parts placed (see `assemble`), into its own file `shared/assets/<sha>.<ext>`, and make every
/// version and every part of parts/ that holds it link that file by a relative path instead. Return {assets: [{file, new,
/// bytes, uses, screens}], files: [paths changed, relative to the folder], saved: bytes the HTML lost, skipped: [{file,
/// reason}]}. An existing asset file with the same name and bytes is reused and one with other bytes is never overwritten (its
/// image stays inline). A part used by screens in folders at different depths keeps its images inline, since one relative path cannot
/// serve them all. Every changed file is written through a staged file renamed over it; afterwards each version, with its
/// parts placed, must equal its old HTML with the same links swapped in, byte for byte, else every changed file is put back as
/// it was and the call fails with `Bad`. Running it again changes nothing. Fail with `Bad` when the flow is invalid (see
/// `load`) or shared/ or shared/assets/ is a symbolic link or lies outside the folder.
pub fn extract_images(folder: &Path) -> Result<Value> {
    let root = canon(folder);
    let fl = load(&root).map_err(|e| Error::Bad(format!("invalid flow: {e}")))?;
    let data = read(&root)?;
    let versions: Vec<(String, PathBuf)> = items(&data, "screens").iter().flat_map(|s| std::iter::once(s).chain(items(s, "variants")))
        .filter_map(|v| v["id"].as_str().and_then(|id| fl.files.get(id).map(|p| (id.to_string(), p.clone())))).collect();
    let mut old: BTreeMap<PathBuf, String> = BTreeMap::new();
    for (_, p) in &versions { old.insert(p.clone(), std::fs::read_to_string(p)?); }
    let parts_dir = root.join("parts");
    let mut parts: Vec<PathBuf> = Vec::new();
    if parts_dir.is_dir() && !is_link(&parts_dir) && canon(&parts_dir) == parts_dir {
        for e in std::fs::read_dir(&parts_dir)?.filter_map(|e| e.ok()) {
            let p = e.path();
            if !is_link(&p) && p.is_file() && !scratch(&p) && p.extension().is_some_and(|x| x == "html") {
                old.insert(p.clone(), std::fs::read_to_string(&p)?);
                parts.push(p);
            }
        }
    }
    let built: Vec<String> = versions.iter().map(|(_, p)| assemble(&root, &old[p]).0).collect();
    let mut uses: BTreeMap<String, (BTreeSet<String>, usize)> = BTreeMap::new();
    for ((id, _), html) in versions.iter().zip(&built) {
        for m in URI.find_iter(html) {
            let u = uses.entry(m.as_str().to_string()).or_default();
            u.0.insert(id.clone());
            u.1 += 1;
        }
    }
    let mut skipped = Vec::new();
    let mut chosen: BTreeMap<String, (String, Vec<u8>)> = BTreeMap::new();
    for (uri, (ids, _)) in &uses {
        if ids.len() < 2 { continue; }
        if let Some(a) = asset(uri) { chosen.insert(uri.clone(), a); }
    }
    let mut prefix: BTreeMap<PathBuf, String> = BTreeMap::new();
    for p in &parts {
        let src = format!("\"parts/{}\"", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        let seen: BTreeSet<String> = versions.iter().filter(|(_, v)| old[v].contains(&src)).map(|(_, v)| link(&root, v, "")).collect();
        if seen.len() == 1 {
            prefix.insert(p.clone(), seen.into_iter().next().unwrap_or_default());
            continue;
        }
        let held: Vec<String> = URI.find_iter(&old[p]).map(|m| m.as_str().to_string()).filter(|u| chosen.contains_key(u)).collect();
        if !held.is_empty() && seen.len() > 1 {
            skipped.push(json!({"file": rel(&root, p), "reason": "used by screens in folders at different depths; its images stay inline"}));
            held.iter().for_each(|u| { chosen.remove(u); });
        }
    }
    if chosen.is_empty() {
        return Ok(json!({"assets": [], "files": [], "saved": 0, "skipped": skipped}));
    }
    let shared = root.join("shared");
    let dir = shared.join("assets");
    for (d, name) in [(&shared, "shared"), (&dir, "shared/assets")] {
        if is_link(d) { return Err(Error::Bad(format!("{name} is a symbolic link"))); }
        std::fs::create_dir_all(d)?;
        if !canon(d).starts_with(&root) { return Err(Error::Bad("shared/ is outside the flow folder".into())); }
    }
    let mut written: BTreeMap<String, bool> = BTreeMap::new();
    chosen.retain(|_, (name, bytes)| {
        if written.contains_key(name.as_str()) { return true; }
        let dest = dir.join(name.as_str());
        let ok = match std::fs::symlink_metadata(&dest) {
            Ok(m) if m.is_file() && std::fs::read(&dest).is_ok_and(|b| b == *bytes) => { written.insert(name.clone(), false); true }
            Ok(_) => { skipped.push(json!({"file": format!("shared/assets/{name}"), "reason": "a different file already has this name"})); false }
            Err(_) => match fresh(&dest, "tmp").and_then(|t| {
                let r = std::fs::write(&t, &bytes).and_then(|_| std::fs::rename(&t, &dest));
                if r.is_err() { let _ = std::fs::remove_file(&t); }
                r.map_err(Error::from)
            }) {
                Ok(()) => { written.insert(name.clone(), true); true }
                Err(e) => { skipped.push(json!({"file": format!("shared/assets/{name}"), "reason": e.to_string()})); false }
            },
        };
        ok
    });
    let mut new: BTreeMap<PathBuf, String> = BTreeMap::new();
    for (p, text) in &old {
        let base = if parts.contains(p) {
            match prefix.get(p) { Some(b) => b.clone(), None => continue }
        } else { link(&root, p, "") };
        let to: BTreeMap<String, String> = chosen.iter().map(|(u, (name, _))| (u.clone(), format!("{base}{name}"))).collect();
        let changed = swap(text, &to);
        if changed != *text { new.insert(p.clone(), changed); }
    }
    let mut done: Vec<PathBuf> = Vec::new();
    let mut failed = None;
    for (p, text) in &new {
        match put(p, text.as_bytes()) {
            Ok(()) => done.push(p.clone()),
            Err(e) => { failed = Some(format!("{} cannot be written: {e}", rel(&root, p))); break; }
        }
    }
    if failed.is_none() {
        for ((id, p), before) in versions.iter().zip(&built) {
            let to: BTreeMap<String, String> = chosen.iter().map(|(u, (name, _))| (u.clone(), link(&root, p, name))).collect();
            let now = assemble(&root, &std::fs::read_to_string(p)?).0;
            if now != swap(before, &to) { failed = Some(format!("screen {id} would not give back the same page with its images linked")); break; }
        }
    }
    if let Some(why) = failed {
        for p in &done { let _ = put(p, old[p].as_bytes()); }
        for (name, created) in &written { if *created { let _ = std::fs::remove_file(dir.join(name)); } }
        return Err(Error::Bad(why));
    }
    let saved: usize = new.iter().map(|(p, t)| old[p].len().saturating_sub(t.len())).sum();
    let mut assets: BTreeMap<String, Value> = BTreeMap::new();
    for (uri, (name, bytes)) in &chosen {
        let (ids, n) = &uses[uri];
        let a = assets.entry(name.clone()).or_insert_with(|| json!({"file": format!("shared/assets/{name}"), "new": written[name], "bytes": bytes.len(), "uses": 0, "screens": []}));
        a["uses"] = json!(a["uses"].as_u64().unwrap_or(0) + *n as u64);
        let mut s: BTreeSet<String> = a["screens"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
        s.extend(ids.iter().cloned());
        a["screens"] = json!(versions.iter().map(|(id, _)| id).filter(|id| s.contains(*id)).collect::<Vec<_>>());
    }
    Ok(json!({"assets": assets.into_values().collect::<Vec<_>>(), "files": new.keys().map(|p| rel(&root, p)).collect::<Vec<_>>(), "saved": saved, "skipped": skipped}))
}

/// Return `p` relative to `root` with / separators.
fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

/// Run `work` on a copy of the flow in `folder` made in a new temporary folder (every file `crate::flow::files` lists) and
/// return its result, removing the copy afterwards, so the caller sees what `work` would do without anything in `folder`
/// changing.
pub fn dry_run(folder: &Path, work: impl FnOnce(&Path) -> Result<Value>) -> Result<Value> {
    let root = canon(folder);
    let copy = std::env::temp_dir().join(format!("anyfeedback-dry-{:016x}", rand::random::<u64>()));
    let made = (|| -> Result<()> {
        for (rel, p) in crate::flow::files(&root)? {
            let dest = copy.join(&rel);
            if let Some(d) = dest.parent() { std::fs::create_dir_all(d)?; }
            std::fs::copy(&p, &dest)?;
        }
        Ok(())
    })();
    let out = made.and_then(|_| work(&copy));
    let _ = std::fs::remove_dir_all(&copy);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::{add_version, init, Html};

    /// Return a new flow folder titled "Images" with one screen per HTML of `pages` (ids s0, s1…).
    fn flow_of(pages: &[String]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("anyfeedback-images-{:016x}", rand::random::<u64>()));
        init(&root, "Images").unwrap();
        for i in 0..pages.len() {
            let f = root.join(format!("{i}.src"));
            std::fs::write(&f, "<p></p>").unwrap();
            add_version(&root, None, &format!("s{i}"), "S", (1440, 900), None, Html::File(&f)).unwrap();
            std::fs::remove_file(&f).unwrap();
        }
        for (i, html) in pages.iter().enumerate() { std::fs::write(root.join(format!("screens/s{i}.html")), html).unwrap(); }
        root
    }

    /// Return a base64 PNG data URI of `n` bytes starting with `seed`.
    fn png(seed: u8, n: usize) -> String {
        let bytes: Vec<u8> = (0..n).map(|i| seed.wrapping_add(i as u8)).collect();
        format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))
    }

    /// Two screens with the same data URI end up with one file in shared/assets/ named by its hash, both linking it by a
    /// relative path; an image used by one screen and a small one stay inline; a second run changes nothing.
    #[test]
    fn the_same_data_uri_in_two_screens_becomes_one_shared_asset() {
        let (big, alone, small) = (png(1, 5000), png(7, 5000), png(3, 100));
        let pages = vec![
            format!("<body><img src=\"{big}\"><i style=\"background:url({small})\"></i></body>"),
            format!("<body><div style=\"background-image:url('{big}')\"></div><img src=\"{small}\"><img src=\"{alone}\"></body>"),
        ];
        let root = flow_of(&pages);
        let out = extract_images(&root).unwrap();
        let (name, _) = asset(&big).unwrap();
        assert_eq!(out["assets"], json!([{"file": format!("shared/assets/{name}"), "new": true, "bytes": 5000, "uses": 2, "screens": ["s0", "s1"]}]), "{out}");
        assert_eq!(out["files"], json!(["screens/s0.html", "screens/s1.html"]));
        let files: Vec<_> = std::fs::read_dir(root.join("shared/assets")).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(root.join("shared/assets").join(&name)).unwrap().len(), 5000);
        let link = format!("../shared/assets/{name}");
        for (i, html) in pages.iter().enumerate() {
            let now = std::fs::read_to_string(root.join(format!("screens/s{i}.html"))).unwrap();
            assert_eq!(now, html.replace(&big, &link));
        }
        let again = extract_images(&root).unwrap();
        assert_eq!(again, json!({"assets": [], "files": [], "saved": 0, "skipped": []}));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// An image in a part counts once per screen that places the part, and the part links it by the path its screens see.
    #[test]
    fn an_image_inside_a_part_is_linked_from_the_part() {
        let big = png(9, 4000);
        let pages = vec!["<body><af-part src=\"parts/h.html\"></af-part>a</body>".to_string(), "<body><af-part src=\"parts/h.html\"></af-part>b</body>".to_string()];
        let root = flow_of(&pages);
        std::fs::create_dir_all(root.join("parts")).unwrap();
        std::fs::write(root.join("parts/h.html"), format!("<header><img src=\"{big}\"></header>")).unwrap();
        let out = extract_images(&root).unwrap();
        assert_eq!(out["files"], json!(["parts/h.html"]), "{out}");
        let (name, _) = asset(&big).unwrap();
        let (html, errors) = assemble(&root, &std::fs::read_to_string(root.join("screens/s0.html")).unwrap());
        assert!(errors.is_empty() && html.contains(&format!("src=\"../shared/assets/{name}\"")), "{html}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Adding a second screen that repeats an image of the first moves it to shared/assets/ by itself, in both screens.
    #[test]
    fn adding_a_screen_extracts_the_image_it_repeats() {
        let big = png(4, 3000);
        let root = flow_of(&[format!("<img src=\"{big}\">")]);
        let f = root.join("new.src");
        std::fs::write(&f, format!("<p><img src=\"{big}\"></p>")).unwrap();
        let entry = add_version(&root, None, "s1", "S", (1440, 900), None, Html::File(&f)).unwrap();
        assert_eq!(entry["images"]["files"], json!(["screens/s0.html", "screens/s1.html"]), "{entry}");
        let (name, _) = asset(&big).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("screens/s1.html")).unwrap(), format!("<p><img src=\"../shared/assets/{name}\"></p>"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A dry run reports what it would extract and leaves the folder as it was.
    #[test]
    fn a_dry_run_changes_nothing() {
        let big = png(5, 3000);
        let root = flow_of(&[format!("<img src=\"{big}\">"), format!("<img src=\"{big}\">")]);
        let out = dry_run(&root, extract_images).unwrap();
        assert_eq!(out["assets"].as_array().unwrap().len(), 1, "{out}");
        assert!(!root.join("shared/assets").exists());
        assert!(std::fs::read_to_string(root.join("screens/s0.html")).unwrap().contains(&big));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
