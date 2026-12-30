use base64::Engine;
use regex::{Captures, Regex};
use std::io::Read;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::LazyLock;
use std::time::Duration;

const MAX_ASSET: u64 = 4 * 1024 * 1024;
static SKIP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:data:|#|about:|javascript:|blob:|mailto:|tel:)").unwrap());
static HTTP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^https?://").unwrap());

/// Return the address of `reference` read from a page at `base` (an http(s) URL, or the absolute path of the folder holding the
/// page, or of a file in it): an absolute http(s) URL as it is, a protocol-relative one with https, a root-relative one under the
/// origin of an http(s) base, and any other relative one, or one with a drive letter, under the folder of the base; None when it
/// cannot be resolved or names a network share, a device or a `file:` address.
pub fn join(base: &str, reference: &str) -> Option<String> {
    let r = reference.trim();
    if HTTP.is_match(r) { return Some(r.to_string()); }
    if let Some(rest) = r.strip_prefix("//") { return Some(format!("https://{rest}")); }
    if base.is_empty() { return None; }
    if HTTP.is_match(base) {
        static ORIGIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^https?://[^/?#]+").unwrap());
        let origin = ORIGIN.find(base)?.as_str();
        if r.starts_with('/') { return Some(format!("{origin}{r}")); }
        let path = base[origin.len()..].split(['?', '#']).next().unwrap_or("");
        let path = if path.is_empty() { "/" } else { path };
        let mut parts: Vec<&str> = Vec::new();
        let joined = format!("{}{r}", &path[..path.rfind('/').map_or(0, |i| i + 1)]);
        for p in joined.split('/') {
            match p {
                ".." => { if parts.len() > 1 { parts.pop(); } }
                "." => {}
                _ => parts.push(p),
            }
        }
        return Some(format!("{origin}{}", parts.join("/")));
    }
    let file = r.split(['?', '#']).next().unwrap_or("");
    if file.starts_with(['/', '\\']) || Path::new(file).components().any(|c| matches!(c, Component::Prefix(p) if !matches!(p.kind(), Prefix::Disk(_)))) { return None; }
    if file.char_indices().any(|(i, c)| c == ':' && !(cfg!(windows) && i == 1)) { return None; }
    let folder = if Path::new(base).is_file() { Path::new(base).parent().unwrap_or(Path::new(base)) } else { Path::new(base) };
    let p = folder.join(file);
    Some(std::fs::canonicalize(&p).unwrap_or(p).to_string_lossy().trim_start_matches(r"\\?\").to_string())
}

/// Return the folder local files may be read from for a page at `base` (the absolute path of its folder, or of a file in it): the
/// nearest one above it holding a `.git`, or its own folder without one; None for an http(s) or unknown base.
fn root_of(base: &str) -> Option<PathBuf> {
    if base.is_empty() || HTTP.is_match(base) { return None; }
    let at = std::fs::canonicalize(base).ok()?;
    let folder = if at.is_file() { at.parent()?.to_path_buf() } else { at };
    let root = folder.ancestors().find(|d| d.join(".git").exists()).map(Path::to_path_buf);
    Some(root.unwrap_or(folder))
}

/// Tell whether the local file at `address` may go into a page whose files live under `root`: with its links followed it stays
/// inside `root` and is a style sheet, a script, an image, a font, audio or video.
fn allowed(address: &str, root: Option<&Path>) -> bool {
    let (Some(root), Ok(at)) = (root, std::fs::canonicalize(address)) else { return false };
    let mime = mime_guess::from_path(&at).first_or_octet_stream().to_string();
    let kind = ["image/", "font/", "audio/", "video/", "application/font-"].iter().any(|k| mime.starts_with(k))
        || ["text/css", "text/javascript", "application/javascript", "application/vnd.ms-fontobject"].contains(&mime.as_str());
    kind && at.starts_with(root)
}

/// Return the bytes and content type of `address` (an http(s) URL, read with a 10-second timeout, or a file path), or None
/// when it cannot be read or is larger than MAX_ASSET bytes.
pub fn fetch(address: &str) -> Option<(Vec<u8>, String)> {
    let mut data = Vec::new();
    let ctype = if HTTP.is_match(address) {
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).build();
        let r = agent.get(address).set("User-Agent", "AnyFeedback").call().ok()?;
        let ctype = r.content_type().to_string();
        r.into_reader().take(MAX_ASSET + 1).read_to_end(&mut data).ok()?;
        ctype
    } else {
        std::fs::File::open(address).ok()?.take(MAX_ASSET + 1).read_to_end(&mut data).ok()?;
        mime_guess::from_path(address).first_or_octet_stream().to_string()
    };
    if data.len() as u64 > MAX_ASSET { return None; }
    Some((data, ctype))
}

/// Return `data` as a base64 data: URI of type `ctype`.
fn data_uri(data: &[u8], ctype: &str) -> String {
    format!("data:{ctype};base64,{}", base64::engine::general_purpose::STANDARD.encode(data))
}

/// Read `reference` from a page at `base` and return its address, bytes and type, or None (adding `reference` to `missed`) when
/// it is empty, a data:, fragment or script address, cannot be read or is a local file `allowed` refuses for `root`.
fn read(base: &str, root: Option<&Path>, reference: Option<&str>, missed: &mut Vec<String>) -> Option<(String, Vec<u8>, String)> {
    let r = reference?;
    if r.trim().is_empty() || SKIP.is_match(r.trim()) { return None; }
    match join(base, r).filter(|a| HTTP.is_match(a) || allowed(a, root)).and_then(|a| fetch(&a).map(|(d, t)| (a, d, t))) {
        Some(got) => Some(got),
        None => { missed.push(r.to_string()); None }
    }
}

/// Return the CSS text `css`, read from `base`, with each @import replaced by the CSS it names (frozen the same way, up to 4
/// levels deep) and each url(...) replaced by a data: URI, local files only as `allowed` says for `root`; every address that cannot be
/// read is kept and added to `missed`.
fn freeze_css(css: &str, base: &str, root: Option<&Path>, missed: &mut Vec<String>, depth: u32) -> String {
    static IMPORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)@import\s+(?:url\(\s*['"]?([^'")]+)['"]?\s*\)|"([^"]+)"|'([^']+)')[^;]*;"#).unwrap());
    static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)url\(\s*(['"]?)([^'")]+)['"]?\s*\)"#).unwrap());
    let css = IMPORT.replace_all(css, |c: &Captures| {
        let r = c.get(1).or(c.get(2)).or(c.get(3)).map_or("", |m| m.as_str());
        if depth >= 4 { missed.push(r.to_string()); return c[0].to_string(); }
        match read(base, root, Some(r), missed) {
            Some((a, d, _)) => freeze_css(&String::from_utf8_lossy(&d), &a, root, missed, depth + 1),
            None => c[0].to_string(),
        }
    }).into_owned();
    URL.replace_all(&css, |c: &Captures| match read(base, root, Some(&c[2]), missed) {
        Some((_, d, t)) => format!("url(\"{}\")", data_uri(&d, &t)),
        None => c[0].to_string(),
    }).into_owned()
}

/// Return the value of attribute `name` in the start tag `tag`, or None when it has none.
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let re = Regex::new(&format!(r#"(?i)\s{name}\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#)).ok()?;
    let c = re.captures(tag)?;
    c.get(1).or(c.get(2)).or(c.get(3)).map(|m| m.as_str())
}

/// Return `html`, read from `base` (an http(s) URL or the folder of the file, "" when unknown), as one self-contained file, and
/// the warnings about what could not be inlined: each <link rel=stylesheet> becomes a <style> with its frozen CSS, each
/// <script src> an inline script, each <img src> and every url(...) in the other <style> elements and in style attributes a
/// data: URI. Local files come only from the project of the page (see `root_of` and `allowed`). Addresses that cannot be read stay
/// as they are and are named in one warning, with the code `not-inlined`.
pub fn freeze(html: &str, base: &str) -> (String, Vec<String>) {
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<link\b[^>]*>").unwrap());
    static SHEET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)\srel\s*=\s*["']?[^"'>]*stylesheet"#).unwrap());
    static SCRIPT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)(<script\b[^>]*>)\s*</script>").unwrap());
    static SRC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)(\ssrc\s*=\s*)(?:"[^"]*"|'[^']*'|[^\s>]+)"#).unwrap());
    static IMG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<img\b[^>]*>").unwrap());
    static STYLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)(<style\b[^>]*>)(.*?)(</style>)|(\sstyle\s*=\s*)("[^"]*"|'[^']*')"#).unwrap());
    let mut missed: Vec<String> = Vec::new();
    let root = root_of(base);
    let root = root.as_deref();
    let html = LINK.replace_all(html, |c: &Captures| {
        let tag = &c[0];
        if !SHEET.is_match(tag) { return tag.to_string(); }
        match read(base, root, attr(tag, "href"), &mut missed) {
            Some((a, d, _)) => {
                let css = freeze_css(&String::from_utf8_lossy(&d), &a, root, &mut missed, 0).replace("</style", "<\\/style");
                let open = attr(tag, "media").map_or("<style data-frozen>".to_string(), |m| format!("<style data-frozen media=\"{m}\">"));
                format!("{open}{css}</style>")
            }
            None => tag.to_string(),
        }
    }).into_owned();
    let html = SCRIPT.replace_all(&html, |c: &Captures| match read(base, root, attr(&c[1], "src"), &mut missed) {
        Some((_, d, _)) => format!("{}{}</script>", SRC.replace(&c[1], ""), String::from_utf8_lossy(&d).replace("</script", "<\\/script")),
        None => c[0].to_string(),
    }).into_owned();
    let html = IMG.replace_all(&html, |c: &Captures| match read(base, root, attr(&c[0], "src"), &mut missed) {
        Some((_, d, t)) => { let uri = data_uri(&d, &t); SRC.replace(&c[0], |s: &Captures| format!("{}\"{uri}\"", &s[1])).into_owned() }
        None => c[0].to_string(),
    }).into_owned();
    let html = STYLE.replace_all(&html, |c: &Captures| match c.get(1) {
        Some(open) if open.as_str().contains("data-frozen") => c[0].to_string(),
        Some(open) => format!("{}{}{}", open.as_str(), freeze_css(&c[2], base, root, &mut missed, 0), &c[3]),
        None => {
            let v = &c[5];
            let q = &v[..1];
            let css = freeze_css(&v[1..v.len() - 1], base, root, &mut missed, 0).replace(q, if q == "\"" { "'" } else { "\"" });
            format!("{}{q}{css}{q}", &c[4])
        }
    }).into_owned();
    let mut seen = std::collections::HashSet::new();
    missed.retain(|m| seen.insert(m.clone()));
    let warnings = match missed.first() {
        Some(first) => vec![format!("not-inlined: {} file(s) could not be inlined ({first}): the screen shows without them; publish again with them reachable (local files: only styles, scripts, images, fonts and media inside the project of the page)", missed.len())],
        None => Vec::new(),
    };
    (html, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Local files go into a page only from inside its project and only when they are of a kind a page uses; the others stay out,
    /// named in the warning.
    #[test]
    fn a_page_takes_only_its_own_project_files() {
        let top = std::env::temp_dir().join(format!("anyfeedback-freeze-{}", rand::random::<u64>()));
        let page = top.join("project/pages/orders");
        std::fs::create_dir_all(&page).unwrap();
        std::fs::create_dir_all(top.join("project/shared")).unwrap();
        for (p, text) in [("project/shared/app.css", "a{color:red}.i{background:url(../../outside.svg)}.j{background:url(dot.svg)}"), ("project/shared/dot.svg", "<svg id='dot'/>"), ("project/.env", "KEY=inside"), ("project/notes.txt", "inside"),
                          ("outside.svg", "<svg id='out'/>"), ("outside.css", "b{color:blue}"), ("project/pages/orders/own.js", "own()")] { std::fs::write(top.join(p), text).unwrap(); }
        let base = page.to_string_lossy().into_owned();
        let abs = |p: &str| top.join(p).to_string_lossy().into_owned();
        let html = |refs: &[&str]| refs.iter().map(|r| if r.ends_with(".css") { format!("<link rel=stylesheet href=\"{r}\">") } else { format!("<script src=\"{r}\"></script><img src=\"{r}\">") }).collect::<String>();
        let shared = html(&["../../shared/app.css", "own.js"]);

        let (alone, warned) = freeze(&shared, &base);
        assert!(alone.contains("own()") && !alone.contains("color:red") && warned[0].contains("../../shared/app.css"), "{alone} {warned:?}");

        std::fs::create_dir(top.join("project/.git")).unwrap();
        let (whole, warned) = freeze(&shared, &base);
        assert!(whole.contains("own()") && whole.contains("color:red") && whole.contains("url(\"data:image/svg+xml;base64,") && whole.contains("url(../../outside.svg)"), "{whole}");
        assert!(warned[0].starts_with("not-inlined: 1 file(s)") && warned[0].contains("../../outside.svg"), "{warned:?}");

        let (env, txt, out) = (abs("project/.env"), abs("project/notes.txt"), abs("outside.css"));
        let mut refs = vec!["../../.env", "../../notes.txt", "../../../outside.css", env.as_str(), txt.as_str(), out.as_str(), r"\\127.0.0.1\c$\x.css", r"\\?\C:\x.css", r"\\.\NUL", "file://127.0.0.1/c$/x.css", "file:///C:/x.css", "own.js:x.css"];
        refs.retain(|r| cfg!(windows) || !r.contains('\\'));
        for r in refs {
            let page = html(&[r]);
            let (got, warned) = freeze(&page, &base);
            assert!(got == page && warned.len() == 1, "{r}: {got} {warned:?}");
        }
        if cfg!(windows) {
            let own = abs("project/shared/app.css");
            assert!(freeze(&html(&[own.as_str()]), &base).0.contains("color:red"));
        }
        assert_eq!(join("http://localhost:5173/a/b.html", "C:/x.css").as_deref(), Some("http://localhost:5173/a/C:/x.css"));
        let _ = std::fs::remove_dir_all(&top);
    }
}
