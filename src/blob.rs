use base64::Engine;
use regex::{Captures, Regex};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::sync::LazyLock;

pub const MIN_BLOB: usize = 2048;

pub struct Blob {
    pub sha: String,
    pub mime: String,
    pub data: Vec<u8>,
}

/// Return `html` with every base64 data: URI whose base64 text is at least MIN_BLOB characters replaced by `/b/<sha>`, `sha`
/// being the lowercase hex SHA-256 of its decoded bytes, and those blobs, each once, with the media type and parameters of
/// the URI as `mime` (`application/octet-stream` when it names none). URIs that are shorter or not valid base64 stay as they are.
pub fn extract(html: &str) -> (String, Vec<Blob>) {
    static URI: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)data:([a-z0-9!#$&^_.+-]+/[a-z0-9!#$&^_.+-]+)?((?:;[a-z0-9!#$&^_.+-]+=[^;,"'\s()<>]*)*);base64,([A-Za-z0-9+/]+=*)"#).unwrap()
    });
    let mut seen = HashSet::new();
    let mut blobs = Vec::new();
    let out = URI.replace_all(html, |c: &Captures| {
        if c[3].len() < MIN_BLOB { return c[0].to_string(); }
        let Ok(data) = base64::engine::general_purpose::STANDARD.decode(&c[3]) else { return c[0].to_string() };
        let sha = format!("{:x}", Sha256::digest(&data));
        if seen.insert(sha.clone()) {
            let mime = format!("{}{}", c.get(1).map_or("application/octet-stream", |m| m.as_str()), &c[2]).to_ascii_lowercase();
            blobs.push(Blob { sha: sha.clone(), mime, data });
        }
        format!("/b/{sha}")
    }).into_owned();
    (out, blobs)
}

/// Return the distinct SHA-256 hex digests named by the `/b/<sha>` addresses in `html`, in order of first appearance.
pub fn refs(html: &str) -> Vec<String> {
    static REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/b/([0-9a-f]{64})").unwrap());
    let mut seen = HashSet::new();
    REF.captures_iter(html).map(|c| c[1].to_string()).filter(|s| seen.insert(s.clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_replaces_large_uris_once_and_keeps_small_ones() {
        let big = vec![7u8; 3000];
        let b64 = base64::engine::general_purpose::STANDARD.encode(&big);
        let html = format!(r#"<img src="data:image/png;base64,{b64}"><div style="background:url('data:image/png;base64,{b64}')"></div><i src="data:image/gif;base64,R0lGOD=="></i>"#);
        let (out, blobs) = extract(&html);
        assert_eq!(blobs.len(), 1);
        assert_eq!(blobs[0].data, big);
        assert_eq!(blobs[0].mime, "image/png");
        let sha = &blobs[0].sha;
        assert_eq!(out, format!(r#"<img src="/b/{sha}"><div style="background:url('/b/{sha}')"></div><i src="data:image/gif;base64,R0lGOD=="></i>"#));
        assert_eq!(refs(&out), vec![sha.clone()]);
        let (again, none) = extract(&out);
        assert_eq!(again, out);
        assert!(none.is_empty());
    }

    #[test]
    fn extract_keeps_parameters_and_skips_bad_base64() {
        let b64 = base64::engine::general_purpose::STANDARD.encode(vec![1u8; 2000]);
        let (_, blobs) = extract(&format!("url(data:font/otf;charset=utf-8;base64,{b64})"));
        assert_eq!(blobs[0].mime, "font/otf;charset=utf-8");
        let bad = format!("data:image/png;base64,{}=A", "A".repeat(3001));
        assert_eq!(extract(&bad).0, bad);
    }
}
