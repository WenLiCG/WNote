//! A portable Markdown snapshot. Copy only files under assets/ referenced by
//! exported notes. Ordinary relative files never enter the managed manifest.

use super::*;
use serde_json::json;
use std::borrow::Borrow;
use std::collections::BTreeSet;

pub struct ExportNote {
    pub id: String,
    pub title: String,
    pub text: String,
    pub tags: Vec<String>,
    pub draft: bool,
}

pub(crate) fn filename(index: usize, title: &str) -> String {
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
pub(crate) fn front_matter(text: &str, tags: &[String]) -> String {
    let body = text.trim_start_matches('\u{feff}');
    let first = body.lines().next().unwrap_or_default().trim();
    if tags.is_empty() || matches!(first, "---" | "+++") {
        return String::new();
    }
    format!("---\ntags: {}\n---\n", json!(tags))
}

fn snapshot<T: Borrow<ExportNote>>(
    root: &Path,
    directory: &Path,
    notes: impl Iterator<Item = Result<T, String>>,
) -> Result<(), String> {
    let mut files = BTreeSet::new();
    let mut ordinary = BTreeSet::new();
    let mut entries = Vec::with_capacity(notes.size_hint().0);
    for (i, note) in notes.enumerate() {
        let item = note?;
        let note = item.borrow();
        let name = filename(i + 1, &note.title);
        let header = front_matter(&note.text, &note.tags);
        let mut out = String::with_capacity(header.len() + note.text.len());
        out.push_str(&header);
        out.push_str(&note.text);
        write_new(&directory.join(&name), out.as_bytes())
            .map_err(|e| format!("无法导出 {name}，{e}"))?;
        for href in assets::asset_links(&note.text) {
            if assets::classify(&href)? {
                files.insert(href);
            } else {
                ordinary.insert(href);
            }
        }
        entries.push(json!({
            "id": note.id, "title": note.title, "file": name, "tags": note.tags,
            "draft": note.draft, "added_header_bytes": header.len(),
            "sha256": format!("{:x}", Sha256::digest(out.as_bytes()))
        }));
    }
    for href in &files {
        assets::export_asset(root, directory, href)?;
    }
    let linked = crate::library::export_resources(root, directory, &ordinary)?;
    let data = json!({"format":"qinote-markdown","version":2,"notes":entries,"assets":files,"linked_files_sha256":linked});
    let bytes = serde_json::to_vec_pretty(&data).map_err(|e| e.to_string())?;
    write_new(&directory.join("manifest.json"), &bytes).map_err(|e| e.to_string())
}

/// Destination must be a new child of an existing directory. Publish only
/// after every note, asset and the manifest have been written successfully.
#[cfg(test)]
pub fn export(root: &Path, dest: &Path, notes: &[ExportNote]) -> Result<(), String> {
    export_iter(root, dest, notes.iter().map(Ok))
}

/// Load selected documents one at a time. A read error discards the same
/// staging directory as a failed attachment copy, even late in the batch.
pub(crate) fn export_iter<T: Borrow<ExportNote>>(
    root: &Path,
    dest: &Path,
    notes: impl Iterator<Item = Result<T, String>>,
) -> Result<(), String> {
    local(dest)?;
    if dest.file_name().is_none() || present(dest)? {
        return Err("请选择尚不存在的导出目录，原目录未更改".into());
    }
    let tmp = dest.with_file_name(format!(".qinote-{}.partial", unique_id()));
    fs::create_dir(&tmp).map_err(|e| format!("无法创建导出目录，{e}"))?;
    let result = snapshot(root, &tmp, notes)
        .and_then(|_| move_new(&tmp, dest).map_err(|e| format!("无法完成导出，{e}")));
    if result.is_err() {
        let _ = fs::remove_dir_all(&tmp);
    }
    result
}
