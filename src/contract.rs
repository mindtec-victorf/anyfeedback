use crate::{Error, Result};
use serde_json::{json, Value};
use std::path::Path;

const READ: &str = include_str!("contract.js");

pub const RULE: &str = "The artboard wins over any text: when a brief, a route or a card says something else, build what the artboard shows and ask the person about the difference.";

const COUNTED: [&str; 9] = ["button", "input", "select", "textarea", "checkbox", "radio", "switch", "tab", "table"];

/// Return the layout contract of the page `url` (http or file) as Chrome draws it in a window `width` px wide and as tall as
/// the one pages are frozen in (900 px, 844 below 768 px wide): {viewport, container, tree, actions, parts}, see
/// `layoutContract` in contract.js. `container` has `kind` (modal, panel, popover or page), `says` (such as "centered modal
/// 1120x780") and, unless it is the page, its x, y, width and height, with `side` for a panel. `home` holds the browser's
/// profile. Fail with `NotFound` when no browser is installed and `Internal` when the page cannot be read.
pub fn measure(home: &Path, url: &str, width: u32) -> Result<Value> {
    let height = crate::flow::window_height(None, width as i64) as u32;
    let v = crate::shot::evaluate(home, url, width, height, &format!("{}.then(() => {{ {READ}\n return layoutContract(); }})", crate::shot::settle()))?;
    if v["container"].is_null() { return Err(Error::Internal(format!("the layout of {url} could not be read"))); }
    Ok(v)
}

/// Return the pieces a person sees on the page `url` in a window `width` px wide, as `measure` opens it: {size, pieces}, see
/// `readPieces` in pieces.js. Fail as `measure` does.
pub fn pieces(home: &Path, url: &str, width: u32) -> Result<Value> {
    let height = crate::flow::window_height(None, width as i64) as u32;
    let read = include_str!("pieces.js");
    let v = crate::shot::evaluate(home, url, width, height, &format!("{}.then(() => {{ {read}\n return readPieces(); }})", crate::shot::settle()))?;
    if !v["pieces"].is_array() { return Err(Error::Internal(format!("the pieces of {url} could not be read"))); }
    Ok(v)
}

/// Return what the layout `page` differs from the layout `approved` in, as a list of {item, approved, page}, empty when they
/// match; both come from `measure` at the same width. The `container` differs when its kind or side does, or its size or
/// place by more than what other data can cause (3% of the viewport's width; 10% of its height; a panel is compared by its
/// thickness only). Every button, field, tab and table counts, those in a repeated piece only by being there; a link differs
/// only when one side has none, and `table columns` when the widest table does. Texts, images and headings never differ.
pub fn differences(approved: &Value, page: &Value) -> Vec<Value> {
    let (a, b) = (&approved["container"], &page["container"]);
    let n = |c: &Value, k: &str| c[k].as_f64().unwrap_or(0.0);
    let (w, h) = (approved["viewport"][0].as_f64().unwrap_or(1440.0) * 0.03, approved["viewport"][1].as_f64().unwrap_or(900.0) * 0.1);
    let size = |k: &str, max: f64| (n(a, k) - n(b, k)).abs() > max;
    let middle = |at: &str, len: &str, max: f64| (n(a, at) + n(a, len) / 2.0 - n(b, at) - n(b, len) / 2.0).abs() > max;
    let moved = a["kind"] != b["kind"] || a["side"] != b["side"] || match (a["kind"].as_str(), a["side"].as_str()) {
        (Some("page"), _) => false,
        (_, Some("left" | "right")) => size("width", w),
        (_, Some(_)) => size("height", h),
        _ => size("width", w) || size("height", h) || middle("x", "width", w) || middle("y", "height", h),
    };
    let mut out = Vec::new();
    if moved { out.push(json!({"item": "container", "approved": a["says"], "page": b["says"]})); }
    let mut check = |item: &str, exact: bool| {
        let count = |v: &Value| v["parts"][item].as_i64().unwrap_or(0);
        let (x, y) = (count(approved), count(page));
        let same = if exact { x == y } else { (x > 0) == (y > 0) };
        if !same { out.push(json!({"item": item, "approved": x, "page": y})); }
    };
    for k in COUNTED {
        check(k, true);
        check(&format!("{k} in each item"), false);
    }
    check("link", false);
    check("link in each item", false);
    check("table columns", true);
    out
}

/// Return the file URL of the file `p`.
pub fn file_url(p: &Path) -> String {
    let s = crate::flow::canon(p).to_string_lossy().replace('\\', "/").replace('%', "%25").replace('#', "%23").replace('?', "%3F").replace(' ', "%20");
    format!("file://{}{s}", if s.starts_with('/') { "" } else { "/" })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "<!doctype html><meta charset=utf-8><style>*{box-sizing:border-box}body{margin:0;font:14px sans-serif}table{width:100%}</style>";

    /// The boards page of Acme with `rows` boards, the page the settings open over.
    fn under(rows: usize) -> String {
        format!("<nav><a href='#'>Boards</a><a href='#'>People</a></nav><main style='padding:24px'><h1>Boards</h1><button>New board</button><ul>{}</ul></main>",
            "<li><a href='#'>Board</a></li>".repeat(rows))
    }

    /// What the settings hold: three tabs, a name field, a table of `rows` people with an action each and two buttons, each
    /// text written with `word`.
    fn settings(rows: usize, word: &str) -> String {
        format!("<header style='padding:16px'><h2>{word} settings</h2><button aria-label='Close'>x</button></header>\
            <div role=tablist><button role=tab>{word}</button><button role=tab>People {word}</button><button role=tab>Labels</button></div>\
            <div style='padding:16px'><label>Name <input value='{word}'></label><table><thead><tr><th>Person</th><th>Role</th><th></th></tr></thead><tbody>{}</tbody></table></div>\
            <footer><button>Cancel</button><button>Save {word}</button></footer>",
            format!("<tr><td>{word}</td><td>Editor</td><td><button>Remove</button></td></tr>").repeat(rows))
    }

    /// Settings approved as a modal over the boards, held as a page frozen from the running system holds a fixed overlay:
    /// absolute, with its box in pixels.
    fn modal(rows: usize, word: &str) -> String {
        format!("{HEAD}<body>{}<div style='position:absolute!important;inset:auto!important;top:0!important;left:0!important;width:1440px!important;height:900px!important;\
            background:rgba(15,23,42,.45);display:flex;align-items:center;justify-content:center;z-index:50'>\
            <div style='width:1120px;height:780px;background:#fff;border-radius:12px;overflow:auto'>{}</div></div></body>", under(rows), settings(rows, word))
    }

    /// The same settings built as a side panel of a route of its own.
    fn panel() -> String {
        format!("{HEAD}<body>{}<aside style='position:fixed;top:0;right:0;bottom:0;width:480px;background:#fff;box-shadow:0 0 24px rgba(0,0,0,.3);z-index:5'>{}</aside></body>",
            under(4), settings(4, "Acme"))
    }

    /// Measure `html` at 1440 px wide, or return None on a computer without a browser.
    fn read(html: &str) -> Option<Value> {
        crate::shot::browser()?;
        let home = std::env::temp_dir().join(format!("anyfeedback-contract-{}", rand::random::<u64>()));
        std::fs::create_dir_all(&home).unwrap();
        let f = home.join("page.html");
        std::fs::write(&f, html).unwrap();
        Some(measure(&home, &file_url(&f), 1440).unwrap())
    }

    #[test]
    fn the_contract_of_the_settings_artboard_says_centered_modal_1120x780() {
        let Some(c) = read(&modal(4, "Acme")) else { return };
        assert_eq!(c["container"]["says"], "centered modal 1120x780", "{c}");
        assert_eq!((&c["container"]["x"], &c["container"]["y"]), (&json!(160), &json!(60)));
        let tree = c["tree"].as_str().unwrap();
        assert!(tree.contains("tabs\n  tab x3") && tree.contains("table of 3 columns\n  button in each item") && !tree.contains("Acme"), "{tree}");
        let actions = c["actions"].as_array().unwrap();
        assert!(actions.contains(&json!({"kind": "button", "name": "Save Acme"})), "{actions:?}");
        assert!(actions.contains(&json!({"kind": "button", "name": "Remove", "each": true})), "{actions:?}");
        assert!(!actions.iter().any(|a| a["name"] == "New board"), "{actions:?}");
    }

    #[test]
    fn a_side_panel_does_not_pass_for_an_approved_modal() {
        let (Some(a), Some(b)) = (read(&modal(4, "Acme")), read(&panel())) else { return };
        assert_eq!(differences(&a, &b), [json!({"item": "container", "approved": "centered modal 1120x780", "page": "panel on the right 480x900"})], "{b}");
    }

    #[test]
    fn the_same_screen_with_other_texts_images_and_records_passes() {
        let other = modal(23, "A much longer name of a board").replace("<h2>", "<img width=40 height=40 src='data:image/gif;base64,R0lGODlhAQABAAAAACw='><h2>")
            .replace("position:absolute!important;inset:auto!important", "position:fixed;inset:auto");
        let (Some(a), Some(b)) = (read(&modal(4, "Acme")), read(&other)) else { return };
        assert_eq!(differences(&a, &b), Vec::<Value>::new(), "{a}\n{b}");
        let c = read(&modal(4, "Acme").replace("<button>Cancel</button>", "")).unwrap();
        assert_eq!(differences(&a, &c), [json!({"item": "button", "approved": 3, "page": 2})], "{c}");
    }

    #[test]
    fn a_page_is_read_by_its_main_region_and_a_menu_over_it_is_a_popover() {
        let page = format!("{HEAD}<body>{}</body>", under(4));
        let Some(a) = read(&page) else { return };
        assert_eq!((&a["container"]["kind"], &a["tree"]), (&json!("page"), &json!("heading\nbutton\nlist\n  link in each item")), "{a}");
        let menu = "<div style='position:absolute;top:80px;left:200px;width:220px;height:180px;background:#fff;box-shadow:0 4px 12px rgba(0,0,0,.2);z-index:9'><button>Rename</button></div></body>";
        let b = read(&page.replace("</body>", menu)).unwrap();
        assert_eq!(b["container"]["says"], "popover 220x180", "{b}");
        assert_eq!(differences(&a, &b)[0]["item"], "container");
    }
}
