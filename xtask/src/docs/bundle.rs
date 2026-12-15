//! `cargo xtask docs build`: the explorer as files, for someone with no
//! checkout. One HTML file holds the viewer and a snapshot of the model, so it
//! opens from disk with the network off.

use std::{fs, path::Path};

use super::{
    export::{self, Format},
    model::Model,
};

/// Where the hand-written viewer is, relative to the workspace root.
pub const VIEWER_DIR: &str = "docs/architecture/viewer";

const STYLE_TAG: &str = "<link rel=\"stylesheet\" href=\"viewer.css\">";
const SCRIPT_TAG: &str = "<script src=\"viewer.js\"></script>";

/// The viewer page with its style and script inlined, and `model_json` after
/// the style so the script finds it.
pub fn standalone(html: &str, css: &str, js: &str, model_json: &str) -> Result<String, String> {
    if !html.contains(STYLE_TAG) || !html.contains(SCRIPT_TAG) {
        return Err(format!(
            "viewer.html must contain `{STYLE_TAG}` and `{SCRIPT_TAG}` for the build to inline them"
        ));
    }
    if js.contains("</script") || css.contains("</style") {
        return Err(
            "the viewer's script or style contains a closing tag and cannot be inlined".to_owned(),
        );
    }
    // `<` could end the script early; JSON allows the escape.
    let json = model_json.replace('<', "\\u003c");
    Ok(html
        .replace(STYLE_TAG, &format!("<style>\n{css}\n</style>"))
        .replace(
            SCRIPT_TAG,
            &format!(
                "<script id=\"model\" type=\"application/json\">{json}</script>\n<script>\n{js}\n</script>"
            ),
        ))
}

/// Writes the explorer, the model, and every diagram into `out`.
pub fn build(root: &Path, out: &Path, model: &Model) -> Result<Vec<String>, String> {
    let read = |name: &str| {
        let path = root.join(VIEWER_DIR).join(name);
        fs::read_to_string(&path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))
    };
    let json = serde_json::to_string(model).map_err(|error| error.to_string())?;
    let page = standalone(
        &read("viewer.html")?,
        &read("viewer.css")?,
        &read("viewer.js")?,
        &json,
    )?;
    fs::create_dir_all(out).map_err(|error| format!("cannot create {}: {error}", out.display()))?;
    let mut written = Vec::new();
    let mut write = |name: String, text: &str| -> Result<(), String> {
        fs::write(out.join(&name), text)
            .map_err(|error| format!("cannot write {name}: {error}"))?;
        written.push(name);
        Ok(())
    };
    write("index.html".to_owned(), &page)?;
    write(
        "model.json".to_owned(),
        &serde_json::to_string_pretty(model).map_err(|error| error.to_string())?,
    )?;
    for view in &model.views {
        for (format, extension) in [(Format::Mermaid, "mmd"), (Format::Dot, "dot")] {
            if let Some(text) = export::diagram(model, &view.id, format) {
                write(format!("{}.{extension}", view.id), &text)?;
            }
        }
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HTML: &str = "<head>\n<link rel=\"stylesheet\" href=\"viewer.css\">\n</head><body><script src=\"viewer.js\"></script></body>";

    #[test]
    fn inlines_the_style_the_model_and_the_script() {
        let page = standalone(HTML, "body{}", "run();", "{\"a\":1}").unwrap();
        assert!(page.contains("<style>\nbody{}\n</style>"));
        assert!(page.contains("<script id=\"model\" type=\"application/json\">{\"a\":1}</script>"));
        assert!(page.contains("<script>\nrun();\n</script>"));
        assert!(!page.contains("viewer.css") && !page.contains("viewer.js"));
        // The model comes before the script that reads it.
        assert!(page.find("id=\"model\"").unwrap() < page.find("run();").unwrap());
    }

    #[test]
    fn a_model_cannot_close_its_own_script() {
        let page = standalone(HTML, "", "", "{\"x\":\"</script><b>\"}").unwrap();
        assert_eq!(
            page.matches("</script>").count(),
            2,
            "only the two the page itself closes"
        );
        assert!(page.contains("\\u003c/script>"));
    }

    #[test]
    fn refuses_a_page_or_script_it_cannot_inline_safely() {
        assert!(standalone("<html></html>", "", "", "{}").is_err());
        assert!(standalone(HTML, "", "document.write('</script>')", "{}").is_err());
        assert!(standalone(HTML, "a{}/*</style>*/", "", "{}").is_err());
    }
}
