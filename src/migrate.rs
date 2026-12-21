use crate::flow::{assemble, canon, extract_parts, files, items, load, read};
use crate::images::{dry_run, extract_images};
use crate::{Error, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Return (id, first 16 hex digits of the SHA-256 of its HTML with its parts placed) for every screen and variant of the flow
/// whose canonical folder is `root`, in the order of flow.json. Fail with `Bad` when the flow is invalid (see `load`).
fn hashes(root: &Path) -> Result<Vec<(String, String)>> {
    let fl = load(root).map_err(|e| Error::Bad(format!("invalid flow: {e}")))?;
    let data = read(root)?;
    let mut out = Vec::new();
    for v in items(&data, "screens").iter().flat_map(|s| std::iter::once(s).chain(items(s, "variants"))) {
        let Some((id, p)) = v["id"].as_str().and_then(|id| fl.files.get(id).map(|p| (id.to_string(), p))) else { continue };
        let (html, _) = assemble(root, &std::fs::read_to_string(p)?);
        out.push((id, Sha256::digest(html.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect()));
    }
    Ok(out)
}

/// Return the total size in bytes of the HTML files under the flow folder `root` (screens, variants and parts).
fn html_bytes(root: &Path) -> Result<u64> {
    Ok(files(root)?.iter().filter(|(r, _)| r.ends_with(".html")).map(|(_, p)| std::fs::metadata(p).map_or(0, |m| m.len())).sum())
}

/// Move the repeated images (see `extract_images`) and then the repeated blocks (see `extract_parts`) of the flow whose
/// canonical folder is `root`, and return {versions, html_before, html_after, images, parts, hashes: [{id, before, images,
/// after}], same_after_parts}: the hashes of each version with its parts placed before, after the images and after the parts,
/// and whether the parts step left every version byte for byte as the images step made it.
fn steps(root: &Path) -> Result<Value> {
    let before = hashes(root)?;
    let html_before = html_bytes(root)?;
    let images = extract_images(root)?;
    let mid = hashes(root)?;
    let parts = extract_parts(root)?;
    let after = hashes(root)?;
    let same = mid == after;
    let rows: Vec<Value> = before.iter().zip(&mid).zip(&after).map(|((b, m), a)| json!({"id": b.0, "before": b.1, "images": m.1, "after": a.1})).collect();
    Ok(json!({"versions": rows.len(), "html_before": html_before, "html_after": html_bytes(root)?, "images": images, "parts": parts,
              "hashes": rows, "same_after_parts": same}))
}

/// Copy every file `files` lists of the flow folder `root` into the new folder `dest`, keeping their relative paths.
fn copy_flow(root: &Path, dest: &Path) -> Result<()> {
    for (rel, p) in files(root)? {
        let to = dest.join(&rel);
        if let Some(d) = to.parent() { std::fs::create_dir_all(d)?; }
        std::fs::copy(&p, &to)?;
    }
    Ok(())
}

/// Return the folder of every canvas not in the trash that the AnyFeedback database `db` binds to a flow folder on disk, sorted and
/// without repeats, read through a read-only connection. Fail with `Bad` when the database cannot be read.
pub fn linked(db: &Path) -> Result<Vec<PathBuf>> {
    let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| Error::Bad(format!("cannot read {}: {e}", db.display())))?;
    let mut st = c.prepare("SELECT DISTINCT flow_dir FROM canvases WHERE flow_dir IS NOT NULL AND flow_dir<>'app:' AND deleted_at IS NULL ORDER BY flow_dir")
        .map_err(|e| Error::Bad(e.to_string()))?;
    let rows = st.query_map([], |r| r.get::<_, String>(0)).map_err(|e| Error::Bad(e.to_string()))?;
    Ok(rows.filter_map(|r| r.ok()).map(PathBuf::from).collect())
}

/// Migrate each flow folder of `flows` to shared images and parts (see `steps`) and return {dry_run, backup, flows: [one
/// report per folder]}. With `dry`, each folder is migrated in a temporary copy (see `dry_run`) and nothing is written. Without
/// it, each folder is first copied whole into `backup`/<name>-<n>/ (`backup` is created; n counts from 1 per name) and its
/// report is written there as report.json, holding {flow, backup} and the result of `steps`. A folder that is not a valid flow
/// or fails gets {flow, error} and the others go on. Running it again on a migrated folder changes nothing.
pub fn migrate(flows: &[PathBuf], dry: bool, backup: &Path) -> Result<Value> {
    let mut out = Vec::new();
    for f in flows {
        let root = canon(f);
        let name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "flow".into());
        let one = (|| -> Result<Value> {
            load(&root).map_err(|e| Error::Bad(format!("invalid flow: {e}")))?;
            if dry {
                let mut r = dry_run(&root, steps)?;
                r["flow"] = json!(root.to_string_lossy());
                return Ok(r);
            }
            let dest = (1..).map(|n| backup.join(format!("{name}-{n}"))).find(|d| !d.exists()).unwrap_or_default();
            copy_flow(&root, &dest)?;
            let mut r = steps(&root)?;
            r["flow"] = json!(root.to_string_lossy());
            r["backup"] = json!(dest.to_string_lossy());
            r["report"] = json!(dest.join("report.json").to_string_lossy());
            std::fs::write(dest.join("report.json"), serde_json::to_string_pretty(&r).unwrap_or_default())?;
            Ok(r)
        })();
        out.push(one.unwrap_or_else(|e| json!({"flow": root.to_string_lossy(), "error": e.to_string()})));
    }
    Ok(json!({"dry_run": dry, "backup": if dry { Value::Null } else { json!(backup.to_string_lossy()) }, "flows": out}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::{add_version, init, Html};

    /// Return a new flow folder with three screens that share a header holding an image and a menu.
    fn old_flow() -> PathBuf {
        let root = std::env::temp_dir().join(format!("anyfeedback-migrate-{:016x}", rand::random::<u64>()));
        init(&root, "Old").unwrap();
        let img = format!("data:image/png;base64,{}", base64::Engine::encode(&base64::engine::general_purpose::STANDARD, vec![7u8; 4096]));
        for i in 0..3 {
            let f = root.join("x.src");
            std::fs::write(&f, "<p></p>").unwrap();
            add_version(&root, None, &format!("s{i}"), "S", (1440, 900), None, Html::File(&f)).unwrap();
            std::fs::remove_file(&f).unwrap();
        }
        for i in 0..3 {
            std::fs::write(root.join(format!("screens/s{i}.html")), format!("<body><header><img src=\"{img}\"><b>Logo</b></header><main>{i}</main></body>")).unwrap();
        }
        root
    }

    /// A dry run reports the images and parts per flow and writes nothing; the real run leaves a backup with the report, keeps
    /// every screen byte for byte through the parts step, and a second run changes nothing.
    #[test]
    fn migrating_an_old_flow_backs_it_up_and_keeps_every_screen() {
        let root = old_flow();
        let backup = root.with_extension("bak");
        let dry = migrate(std::slice::from_ref(&root), true, &backup).unwrap();
        let r = &dry["flows"][0];
        assert_eq!(r["images"]["assets"].as_array().unwrap().len(), 1, "{dry}");
        assert_eq!(r["parts"]["parts"][0]["file"], "parts/header.html", "{dry}");
        assert!(!root.join("parts").exists() && !root.join("shared").exists() && !backup.exists());
        let real = migrate(std::slice::from_ref(&root), false, &backup).unwrap();
        let r = &real["flows"][0];
        assert_eq!(r["same_after_parts"], true, "{real}");
        assert!(r["html_after"].as_u64().unwrap() < r["html_before"].as_u64().unwrap() / 2, "{real}");
        let saved = backup.join(format!("{}-1", root.file_name().unwrap().to_string_lossy()));
        assert!(saved.join("report.json").is_file() && std::fs::read_to_string(saved.join("screens/s0.html")).unwrap().contains("data:image/png"));
        assert!(std::fs::read_to_string(root.join("screens/s0.html")).unwrap().contains("<af-part src=\"parts/header.html\">"));
        let again = migrate(std::slice::from_ref(&root), false, &backup).unwrap();
        assert_eq!(again["flows"][0]["images"]["files"], json!([]), "{again}");
        assert_eq!(again["flows"][0]["parts"]["screens"], json!([]), "{again}");
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&backup).unwrap();
    }

    /// flow-check names a header that several screens repeat without a part, and stops once the part exists.
    #[test]
    fn flow_check_warns_of_a_repeated_block_without_a_part() {
        let root = old_flow();
        let warned = crate::flow::check(&root).unwrap();
        let w: Vec<&str> = warned["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|w| w.starts_with("repeated:")).collect();
        assert_eq!(w, vec!["repeated: the <header> of 3 screens (s0, s1, s2) is the same block without a part; flow-extract-parts moves it to parts/"]);
        extract_parts(&root).unwrap();
        assert!(!crate::flow::check(&root).unwrap()["warnings"].to_string().contains("repeated:"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
