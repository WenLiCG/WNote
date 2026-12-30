//! A portable, non-destructive Markdown snapshot. Only managed files linked
//! from exported documents are included, never unrelated or trashed assets.

use super::*;
use pulldown_cmark::{Event, Options, Parser, Tag};
use serde_json::json;
use std::collections::BTreeSet;

pub struct ExportNote {
    pub id: String,
    pub title: String,
    pub text: String,
    pub tags: Vec<String>,
    pub draft: bool,
}

fn filename(index: usize, title: &str) -> String {
    // The numeric prefix also prevents Windows device names (CON, AUX, …)
    // and collisions between identically titled or case-differing notes.
    let name: String = title
        .chars()
        .take(60)
        .map(|ch| match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let name = name.trim_matches([' ', '.']);
    let name = if name.is_empty() { "未命名" } else { name };
    format!("{index:04}-{name}.md")
}

/// Do not reserialize user-authored YAML. If metadata already exists, preserve
/// it byte-for-byte and keep the complete tag list in the manifest. Otherwise
/// JSON strings in a YAML sequence can represent arbitrary Unicode tag paths.
fn front_matter(note: &ExportNote) -> String {
    let body = note.text.trim_start_matches('\u{feff}');
    let first = body.lines().next().unwrap_or_default().trim();
    if note.tags.is_empty() || matches!(first, "---" | "+++") {
        return String::new();
    }
    format!("---\ntags: {}\n---\n", json!(note.tags))
}

pub(crate) fn links(text: &str, files: &mut BTreeSet<String>) {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_TASKLISTS;
    for event in Parser::new_ext(text, options) {
        let Event::Start(Tag::Image { dest_url, .. } | Tag::Link { dest_url, .. }) = event else {
            continue;
        };
        let url = dest_url.strip_prefix("./").unwrap_or(&dest_url);
        if url.starts_with("assets/") {
            files.insert(url.to_owned());
        }
    }
}

fn snapshot(root: &Path, directory: &Path, notes: &[ExportNote]) -> Result<(), String> {
    let mut files = BTreeSet::new();
    let mut entries = Vec::with_capacity(notes.len());
    for (i, note) in notes.iter().enumerate() {
        let name = filename(i + 1, &note.title);
        let header = front_matter(note);
        let mut out = String::with_capacity(header.len() + note.text.len());
        out.push_str(&header);
        out.push_str(&note.text);
        write_new(&directory.join(&name), out.as_bytes())
            .map_err(|e| format!("无法导出 {name}，{e}"))?;
        links(&note.text, &mut files);
        entries.push(json!({
            "id": note.id, "title": note.title, "file": name, "tags": note.tags,
            "draft": note.draft, "added_header_bytes": header.len(),
            "sha256": format!("{:x}", Sha256::digest(out.as_bytes()))
        }));
    }
    if !files.is_empty() {
        fs::create_dir(directory.join("assets")).map_err(|e| e.to_string())?;
    }
    for href in &files {
        // Validate before using the link for either source or destination.
        let original = asset_path(root, href)?;
        let source = open_source(&original)?;
        let mut file = File::create_new(directory.join(href)).map_err(|e| e.to_string())?;
        let digest = transfer(source, &mut file).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        if original.file_stem().and_then(|n| n.to_str()) != Some(digest.as_str()) {
            return Err(format!("附件校验失败，{href}"));
        }
    }
    let data = json!({"format":"qinote-markdown","version":1,"notes":entries,"assets":files});
    let bytes = serde_json::to_vec_pretty(&data).map_err(|e| e.to_string())?;
    write_new(&directory.join("manifest.json"), &bytes).map_err(|e| e.to_string())
}

/// Destination must be a new child of an existing directory. Publish only
/// after every note, asset and the manifest have been written successfully.
pub fn export(root: &Path, dest: &Path, notes: &[ExportNote]) -> Result<(), String> {
    local(dest)?;
    if dest.file_name().is_none() || dest.try_exists().map_err(|e| e.to_string())? {
        return Err("请选择尚不存在的导出目录，原目录未更改".into());
    }
    let tmp = dest.with_file_name(format!(".qinote-{}.partial", unique_id()));
    fs::create_dir(&tmp).map_err(|e| format!("无法创建导出目录，{e}"))?;
    let result = snapshot(root, &tmp, notes)
        .and_then(|_| fs::rename(&tmp, dest).map_err(|e| format!("无法完成导出，{e}")));
    if result.is_err() {
        let _ = fs::remove_dir_all(&tmp);
    }
    result
}
