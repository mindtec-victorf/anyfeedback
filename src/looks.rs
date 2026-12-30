use crate::{flow, images, shelf, Result};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

const MAX_KEPT: usize = 32;
static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z0-9_-][A-Za-z0-9._-]*\.[A-Za-z][A-Za-z0-9]{1,5}").unwrap());
static HASHED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9a-f]{16}\.[a-z0-9]+$").unwrap());

struct Drawn {
    id: String,
    names: HashSet<String>,
}

#[derive(Default)]
struct Kept {
    files: BTreeMap<String, String>,
    looks: HashMap<String, u64>,
    texts: HashMap<String, Drawn>,
}

/// Return the last name of the path `rel`, written with / separators.
fn name_of(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

/// Return whether the file `rel` has one of the extensions `list`, in any case.
fn is(rel: &str, list: &[&str]) -> bool {
    name_of(rel).rsplit_once('.').is_some_and(|(_, x)| list.iter().any(|y| x.eq_ignore_ascii_case(y)))
}

/// Return whether `rel` is an HTML file.
fn is_page(rel: &str) -> bool {
    is(rel, &["html", "htm"])
}

/// Return whether `rel` is a stylesheet or a script, whose text can name other files.
fn is_sheet(rel: &str) -> bool {
    is(rel, &["css", "js", "mjs"])
}

/// Return whether the file `rel` with the SHA-256 `sha` is named by its own content, as AnySnap and `crate::images` name the files
/// of shared/assets/.
fn is_named_by_content(rel: &str, sha: &str) -> bool {
    let name = name_of(rel);
    HASHED.is_match(name) && sha.starts_with(&name[..16])
}

/// Return every file name written in `text`: letters, digits, dots, dashes and underscores ending in an extension.
fn names(text: &str) -> HashSet<String> {
    NAME.find_iter(text).map(|m| m.as_str().to_string()).collect()
}

/// Return the paths, inside the flow folder `root` on disk, of the page `page` and of every other file it needs: each file whose
/// name the page, or a stylesheet or script it needs, writes. A page of base/ needs the stylesheets of base/, and no other page
/// does. Fail when the page or a file it needs cannot be read.
pub(crate) fn needs(root: &Path, page: &str) -> Result<BTreeSet<String>> {
    let base = page.starts_with("base/");
    let files: Vec<String> = flow::files(root)?.into_iter().map(|(rel, _)| rel).filter(|rel| !is_page(rel) && (base || !rel.starts_with("base/"))).collect();
    let (mut out, mut todo) = (BTreeSet::from([page.to_string()]), vec![page.to_string()]);
    while let Some(rel) = todo.pop() {
        if rel != page && !is_sheet(&rel) { continue; }
        let seen = names(&String::from_utf8_lossy(&shelf::read(&root.join(&rel))?));
        for f in files.iter().filter(|f| seen.contains(name_of(f))) {
            if out.insert(f.clone()) { todo.push(f.clone()); }
        }
    }
    Ok(out)
}

/// Return, for each file of `pages` (screen files of the flow at `root`, relative to it), a number under 2^48 that changes only
/// when what the page draws does; None for a flow in a folder on disk. It is made of the page with its parts placed (see
/// `flow::assemble`) and each inline image written as the file of shared/assets/ it would be (see `images::named`), and of the
/// path and content of the files it needs: the ones whose name the page, or a stylesheet or script it needs, writes. So moving
/// its images to files or its blocks to parts keeps the number, and a file only other pages use does not touch it. A file no
/// page names, or whose name has other characters than the ones `names` reads, counts for every page; the pages of base/, other
/// HTML files and flow.json count for none. A file named by its content adds nothing, since the text already holds its name,
/// and one that is missing from the flow does. The numbers and the texts read are kept until the files change,
/// and flows with different roots are read at the same time.
pub(crate) fn looks(root: &Path, pages: &BTreeSet<String>) -> Option<HashMap<String, u64>> {
    static KEPT: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<Kept>>>>> = LazyLock::new(Default::default);
    let files = shelf::shas(root)?;
    let one = {
        let mut all = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        if all.len() >= MAX_KEPT && !all.contains_key(root) { all.clear(); }
        all.entry(root.to_path_buf()).or_default().clone()
    };
    let mut held = one.lock().unwrap_or_else(|e| e.into_inner());
    let kept = &mut *held;
    if kept.files == files && pages.iter().all(|p| kept.looks.contains_key(p)) { return Some(kept.looks.clone()); }
    let parts: String = files.iter().filter(|(rel, _)| rel.starts_with("parts/") && is_page(rel)).map(|(rel, sha)| format!("{rel} {sha}\n")).collect();
    let key = |rel: &str| format!("{} {}", files.get(rel).map_or("", String::as_str), if is_page(rel) { parts.as_str() } else { "" });
    let assets: Vec<&str> = files.keys().map(String::as_str).filter(|rel| !is_page(rel) && !rel.starts_with("base/") && !name_of(rel).starts_with("flow.json")).collect();
    let mut texts = HashMap::new();
    for rel in pages.iter().map(String::as_str).chain(assets.iter().copied().filter(|rel| is_sheet(rel))) {
        let k = key(rel);
        if texts.contains_key(&k) { continue; }
        let drawn = kept.texts.remove(&k).unwrap_or_else(|| {
            let text = String::from_utf8_lossy(&shelf::read(&root.join(rel)).unwrap_or_default()).into_owned();
            let text = if is_page(rel) { flow::assemble(root, &text).0 } else { text };
            Drawn { id: if is_page(rel) { shelf::sha(images::named(&text).as_bytes()) } else { String::new() }, names: names(&text) }
        });
        texts.insert(k, drawn);
    }
    let mut by_name: HashMap<&str, Vec<&str>> = HashMap::new();
    for rel in &assets { by_name.entry(name_of(rel)).or_default().push(rel); }
    let reach = |page: &str| {
        let (mut used, mut missing, mut todo) = (BTreeSet::new(), BTreeSet::new(), vec![page.to_string()]);
        while let Some(rel) = todo.pop() {
            for name in texts.get(&key(&rel)).into_iter().flat_map(|d| &d.names) {
                match by_name.get(name.as_str()) {
                    Some(list) => for rel in list { if used.insert(*rel) && is_sheet(rel) { todo.push(rel.to_string()); } },
                    None if HASHED.is_match(name) => { missing.insert(name.clone()); }
                    None => {}
                }
            }
        }
        (used, missing)
    };
    let reached: Vec<(&String, (BTreeSet<&str>, BTreeSet<String>))> = pages.iter().map(|p| (p, reach(p))).collect();
    let used: HashSet<&str> = reached.iter().flat_map(|(_, (u, _))| u.iter().copied()).collect();
    let common: Vec<&str> = assets.iter().copied().filter(|rel| !used.contains(rel) || NAME.find(name_of(rel)).is_none_or(|m| m.as_str() != name_of(rel))).collect();
    let looks = reached.iter().map(|(page, (mine, missing))| {
        let mut text = texts.get(&key(page)).map_or(String::new(), |d| d.id.clone());
        for rel in mine.iter().copied().chain(common.iter().copied()).collect::<BTreeSet<_>>() {
            if !is_named_by_content(rel, &files[rel]) { text.push_str(&format!("\n{rel} {}", files[rel])); }
        }
        for name in missing { text.push_str(&format!("\nmissing {name}")); }
        ((*page).clone(), u64::from_str_radix(&shelf::sha(text.as_bytes())[..12], 16).unwrap_or(0))
    }).collect();
    kept.texts = texts;
    kept.files = files.clone();
    kept.looks = looks;
    Some(kept.looks.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use serde_json::json;

    const HEADER: &str = "<header><b>Menu</b></header>";

    /// Return a new folder on disk and the root of a flow kept in a new database, both empty.
    fn places() -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("anyfeedback-looks-{:016x}", rand::random::<u64>()));
        std::fs::create_dir_all(dir.join("copy")).unwrap();
        let db = dir.join("a.db");
        rusqlite::Connection::open(&db).unwrap().execute_batch(&format!("CREATE TABLE canvases (id TEXT); {}", shelf::SCHEMA)).unwrap();
        (dir.join("copy"), shelf::root(&db, "c1"))
    }

    /// Make the flow in the database at `app` hold what the folder `copy` holds, as a command that worked on a copy does.
    fn send(copy: &Path, app: &Path) {
        let now: Vec<shelf::Change> = flow::files(&flow::canon(copy)).unwrap().into_iter().map(|(rel, p)| (rel, Some(std::fs::read(p).unwrap()))).collect();
        let gone = shelf::shas(app).unwrap().into_keys().filter(|rel| !now.iter().any(|(r, _)| r == rel)).map(|rel| (rel, None)).collect::<Vec<_>>();
        shelf::write_all(app, &[now, gone].concat()).unwrap();
    }

    /// Return the revision of each screen of the flow at `app`, in order.
    fn revs(app: &Path) -> Vec<u64> {
        flow::load(app).unwrap().data["screens"].as_array().unwrap().iter().map(|s| s["rev"].as_u64().unwrap()).collect()
    }

    /// Write to `copy` a flow whose screens s0… have the bodies `pages`, each linking shared/app.css.
    fn write(copy: &Path, pages: &[String]) {
        std::fs::create_dir_all(copy.join("screens")).unwrap();
        std::fs::create_dir_all(copy.join("shared/assets")).unwrap();
        for (i, body) in pages.iter().enumerate() {
            std::fs::write(copy.join(format!("screens/s{i}.html")), format!("<html><head><link rel=\"stylesheet\" href=\"../shared/app.css\"></head><body>{body}</body></html>")).unwrap();
        }
        let screens: Vec<_> = (0..pages.len()).map(|i| json!({"id": format!("s{i}"), "label": "S", "file": format!("screens/s{i}.html")})).collect();
        std::fs::write(copy.join("flow.json"), json!({"version": 1, "title": "Looks", "screens": screens, "edges": []}).to_string()).unwrap();
    }

    #[test]
    fn extraction_and_the_arrival_of_another_page_keep_the_revision_of_a_screen() {
        let (copy, app) = places();
        let img = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode([7u8; 3000]));
        let page = |t: &str| format!("{HEADER}<h1>{t}</h1><img src=\"{img}\">");
        write(&copy, &[page("One"), page("Two")]);
        std::fs::write(copy.join("shared/app.css"), "h1{color:red}").unwrap();
        send(&copy, &app);
        let first = revs(&app);
        assert_ne!(first[0], first[1]);
        crate::images::extract_images(&copy).unwrap();
        flow::extract_parts(&copy).unwrap();
        assert!(std::fs::read_to_string(copy.join("screens/s0.html")).unwrap().contains("<af-part"));
        assert_eq!(std::fs::read_dir(copy.join("shared/assets")).unwrap().count(), 1);
        send(&copy, &app);
        assert_eq!(revs(&app), first);
        std::fs::write(copy.join("shared/other.css"), "p{color:red}").unwrap();
        std::fs::write(copy.join("screens/s2.html"), "<link rel=\"stylesheet\" href=\"../shared/other.css\"><p>Three</p>").unwrap();
        let mut data = flow::read(&copy).unwrap();
        data["screens"].as_array_mut().unwrap().push(json!({"id": "s2", "label": "S", "file": "screens/s2.html"}));
        std::fs::write(copy.join("flow.json"), data.to_string()).unwrap();
        send(&copy, &app);
        assert_eq!(revs(&app)[..2], first[..]);
        let _ = std::fs::remove_dir_all(copy.parent().unwrap());
    }

    #[test]
    fn only_the_screens_that_draw_a_changed_file_get_a_new_revision() {
        let (copy, app) = places();
        write(&copy, &["<af-part src=\"parts/header.html\"></af-part>".into(), "<img src=\"../shared/assets/0123456789abcdef.png\">".into(), "<p>x</p>".into()]);
        std::fs::create_dir_all(copy.join("parts")).unwrap();
        std::fs::write(copy.join("parts/header.html"), HEADER).unwrap();
        std::fs::write(copy.join("shared/app.css"), "a{background:url(assets/bg.png)}").unwrap();
        std::fs::write(copy.join("shared/assets/bg.png"), "one").unwrap();
        send(&copy, &app);
        let mut was = revs(&app);
        let mut step = |rel: &str, body: &str, moved: [bool; 3]| {
            std::fs::write(copy.join(rel), body).unwrap();
            send(&copy, &app);
            let now = revs(&app);
            assert_eq!([now[0] != was[0], now[1] != was[1], now[2] != was[2]], moved, "{rel}: {body}");
            was = now;
        };
        step("parts/header.html", "<header><b>Menu 2</b></header>", [true, false, false]);
        step("shared/assets/0123456789abcdef.png", "arrived", [false, true, false]);
        step("shared/assets/0123456789abcdef.png", "changed", [false, true, false]);
        step("shared/assets/bg.png", "two", [true; 3]);
        step("shared/app.css", "a{color:red;background:url(assets/bg.png)}", [true; 3]);
        step("shared/data.txt", "read by no name", [true; 3]);
        let _ = std::fs::remove_dir_all(copy.parent().unwrap());
    }

    #[test]
    fn a_page_needs_the_files_it_names_and_the_ones_its_stylesheets_name() {
        let (copy, _) = places();
        write(&copy, &["<img src=\"../shared/assets/a.png\">".into()]);
        for (rel, body) in [("shared/app.css", "@font-face{src:url(\"assets/f.woff2\")}"), ("shared/late.css", "p{}"), ("shared/assets/a.png", "a"), ("shared/assets/f.woff2", "f"), ("shared/assets/b.png", "b")] {
            std::fs::write(copy.join(rel), body).unwrap();
        }
        assert_eq!(needs(&flow::canon(&copy), "screens/s0.html").unwrap().into_iter().collect::<Vec<_>>(), ["screens/s0.html", "shared/app.css", "shared/assets/a.png", "shared/assets/f.woff2"]);
        let _ = std::fs::remove_dir_all(copy.parent().unwrap());
    }
}
