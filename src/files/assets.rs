//! Managed URLs are always relative to the library's Markdown directory.
//! A pasted link may name another note's assets. Neither moving a tag nor
//! renaming a note changes the stable owner ID in that URL.

use super::*;
use pulldown_cmark::{CowStr, Event, Options, Parser, Tag};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn validate_id(id: &str) -> Result<(), String> {
    // Also reject non-canonical spellings and values outside the 128-bit range.
    if Ulid::from_string(id).is_ok_and(|v| v.to_string().to_ascii_lowercase() == id) {
        Ok(())
    } else {
        Err("笔记 ID 必须是规范的小写 ULID".into())
    }
}

fn directory(root: &Path, owner: Option<&str>, create: bool) -> Result<PathBuf, String> {
    if let Some(id) = owner {
        validate_id(id)?;
    }
    local(root)?;
    regular(root, true)?;
    let mut dir = root.to_owned();
    for part in std::iter::once("assets").chain(owner) {
        dir.push(part);
        if create
            && let Err(e) = fs::create_dir(&dir)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(format!("无法创建附件目录，{e}"));
        }
        // Check each level before accessing any child through it.
        regular(&dir, true)?;
    }
    Ok(dir)
}

/// A lookup, including from the "reveal folder" command, never creates a directory.
pub fn asset_dir(root: &Path, id: &str) -> Result<PathBuf, String> {
    directory(root, Some(id), false)
}

fn parts(href: &str) -> Result<(Option<&str>, &str), String> {
    let rest = href
        .strip_prefix("./")
        .unwrap_or(href)
        .strip_prefix("assets/")
        .ok_or("不是库内附件")?;
    let (owner, name) = match rest.split_once('/') {
        Some((id, name)) => (Some(id), name),
        None => (None, rest),
    };
    let (hash, ext) = name.split_once('.').unwrap_or((name, ""));
    if hash.len() != 64
        || !hash.bytes().all(|b| b.is_ascii_hexdigit())
        || name.ends_with('.')
        || ext.len() > 24
        || !ext.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Err("附件路径无效".into());
    }
    Ok((owner, name))
}

pub(crate) fn managed_link(href: &str) -> bool {
    parts(href).is_ok_and(|(owner, _)| owner.is_none_or(|s| validate_id(s).is_ok()))
}

/// Decode once before checking containment. Keep literal '%' in ordinary filenames.
pub(crate) fn decode_path(url: &str) -> Result<String, String> {
    let mut bytes = url.as_bytes();
    let mut plain = Vec::with_capacity(bytes.len());
    while let Some((&head, tail)) = bytes.split_first() {
        if head == b'%'
            && let Some([a, b, ..]) = tail.get(..2)
            && let (Some(a), Some(b)) = ((*a as char).to_digit(16), (*b as char).to_digit(16))
        {
            plain.push((a * 16 + b) as u8);
            bytes = &tail[2..];
        } else {
            plain.push(head);
            bytes = tail;
        }
    }
    String::from_utf8(plain).map_err(|_| "附件地址编码无效".into())
}

/// Ordinary assets belong to Markdown, not to the sync object manifest.
/// Reject traversal and damaged managed names instead of silently downgrading
/// them to ordinary links. Keep this in sync with cloud/worker/markdown.ts.
pub(crate) fn classify(href: &str) -> Result<bool, String> {
    if managed_link(href) {
        return Ok(true);
    }
    let rest = href.strip_prefix("assets/").ok_or("不是附件路径")?;
    let plain = decode_path(rest)?;
    let invalid = plain.split('/').any(|part| {
        part.is_empty()
            || part.ends_with(['.', ' '])
            || part.contains(['\\', ':'])
            || part.chars().any(char::is_control)
    });
    let reserved = plain.split_once('/').is_some_and(|(owner, _)| {
        owner.len() == 26 && validate_id(&owner.to_ascii_lowercase()).is_ok()
    }) || plain.rsplit('/').next().is_some_and(|name| {
        name.as_bytes()
            .get(..64)
            .is_some_and(|s| s.iter().all(u8::is_ascii_hexdigit))
    });
    if invalid || reserved || plain.matches('/').count() != rest.matches('/').count() {
        return Err(format!("附件路径无效，{href}"));
    }
    Ok(false)
}

pub fn asset_path(root: &Path, href: &str) -> Result<PathBuf, String> {
    let (owner, name) = parts(href)?;
    let file = directory(root, owner, false)?.join(name);
    regular(&file, false)?;
    Ok(file)
}

/// Resolve and validate both ends of an exported reference before opening files.
pub(crate) fn export_asset(root: &Path, dest: &Path, href: &str) -> Result<(), String> {
    let source = asset_path(root, href)?;
    let (owner, name) = parts(href)?;
    let dir = directory(dest, owner, true)?;
    let staged = Staged::copy(&dir, open_managed(&source)?)?;
    if !staged.matches(name) {
        return Err(format!("附件校验失败，{href}"));
    }
    staged.publish(&dir.join(name))
}

struct Staged {
    path: PathBuf,
    digest: String,
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

impl Staged {
    fn copy(dir: &Path, source: impl Read) -> Result<Self, String> {
        let path = dir.join(format!(".{}.part", unique_id()));
        let mut writer = File::create_new(&path).map_err(|e| format!("无法创建临时附件，{e}"))?;
        let mut staged = Self {
            path,
            digest: String::new(),
        };
        let copy = transfer(source, &mut writer).and_then(|hash| {
            writer.sync_all()?;
            Ok(hash)
        });
        drop(writer);
        staged.digest = copy.map_err(|e| format!("保存附件失败，{e}"))?;
        Ok(staged)
    }

    fn matches(&self, name: &str) -> bool {
        name.split('.')
            .next()
            .is_some_and(|stem| stem.eq_ignore_ascii_case(&self.digest))
    }

    fn publish(self, dest: &Path) -> Result<(), String> {
        if present(dest)? {
            let current = transfer(open_managed(dest)?, io::sink()).map_err(|e| e.to_string())?;
            if current != self.digest {
                return Err("同名附件内容异常，已保留原文件".into());
            }
            return Ok(());
        }
        move_new(&self.path, dest).map_err(|e| format!("无法发布附件，{e}"))
    }
}

fn escaped_label(label: &str) -> String {
    let mut out = String::new();
    for ch in label.chars().filter(|c| !c.is_control()) {
        if matches!(ch, '\\' | '[' | ']' | '<' | '>' | '*' | '_' | '`' | '|') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

pub(crate) fn place(
    root: &Path,
    id: &str,
    name: &Path,
    source: impl Read,
) -> Result<String, String> {
    place_with_limit(root, id, name, source, u64::MAX)
}

fn place_with_limit(
    root: &Path,
    id: &str,
    name: &Path,
    source: impl Read,
    limit: u64,
) -> Result<String, String> {
    let dir = directory(root, Some(id), true)?;
    let mut reader = source.take(limit.saturating_add(1));
    let staged = Staged::copy(&dir, &mut reader)?;
    if reader.limit() == 0 {
        return Err(TOO_LARGE.into());
    }
    let ext = extension(name);
    let filename = if ext.is_empty() {
        staged.digest.clone()
    } else {
        format!("{}.{ext}", staged.digest)
    };
    staged.publish(&dir.join(&filename))?;
    let label = name.file_name().and_then(|n| n.to_str()).unwrap_or("附件");
    let mark = if is_image(name) { "!" } else { "" };
    Ok(format!(
        "{mark}[{}](assets/{id}/{filename})",
        escaped_label(label)
    ))
}

pub fn attach(root: &Path, id: &str, source: &Path) -> Result<String, String> {
    place(root, id, source, open_source(source)?)
}

pub(crate) const SYNC_ASSET_LIMIT: u64 = 64 * 1024 * 1024;
const TOO_LARGE: &str = "单个同步附件不能超过 64 MiB，未插入笔记。";

pub(crate) fn attach_for_sync(root: &Path, id: &str, source: &Path) -> Result<String, String> {
    let file = open_source(source)?;
    if file.metadata().map_err(|e| e.to_string())?.len() > SYNC_ASSET_LIMIT {
        return Err(TOO_LARGE.into());
    }
    // The same handle can grow after metadata was read.
    place_with_limit(root, id, source, file, SYNC_ASSET_LIMIT)
}

pub(crate) fn paste_png_for_sync(root: &Path, id: &str, png: &[u8]) -> Result<String, String> {
    if png.len() as u64 > SYNC_ASSET_LIMIT {
        return Err(TOO_LARGE.into());
    }
    super::paste_png(root, id, png)
}

#[test]
fn growing_source_cannot_publish_over_the_sync_limit() {
    let root = std::env::temp_dir().join(format!("wnote-limit-{}", unique_id()));
    fs::create_dir(&root).unwrap();
    let id = unique_id();
    let name = Path::new("data.bin");
    let oversized = place_with_limit(&root, &id, name, &b"long"[..], 3);
    let exact = place_with_limit(&root, &id, name, &b"abc"[..], 3);
    let count = fs::read_dir(root.join("assets").join(&id)).unwrap().count();
    fs::remove_dir_all(root).unwrap();
    assert_eq!(oversized.unwrap_err(), TOO_LARGE);
    assert!(exact.is_ok());
    assert_eq!(count, 1);
}

pub fn attach_bytes(root: &Path, id: &str, name: &Path, bytes: &[u8]) -> Result<String, String> {
    place(root, id, name, bytes)
}

pub(crate) fn destinations(body: &str) -> impl Iterator<Item = CowStr<'_>> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS
        | Options::ENABLE_TASKLISTS;
    Parser::new_ext(body, options).filter_map(|event| match event {
        Event::Start(Tag::Image { dest_url, .. } | Tag::Link { dest_url, .. }) => Some(dest_url),
        _ => None,
    })
}

pub(crate) fn asset_links(body: &str) -> impl Iterator<Item = String> + '_ {
    // A relative Markdown destination needs a link/image label. Autolinks
    // require a scheme or an email and cannot be managed asset paths.
    (body.contains('[') && (body.contains("assets") || body.contains('&')))
        .then(|| destinations(body))
        .into_iter()
        .flatten()
        .filter_map(|dest| {
            let url = dest.strip_prefix("./").unwrap_or(&dest);
            url.starts_with("assets/").then(|| url.to_owned())
        })
}

pub(crate) fn links(body: &str, files: &mut BTreeSet<String>) -> Result<(), String> {
    for url in asset_links(body) {
        if classify(&url)? {
            files.insert(url);
        }
    }
    Ok(())
}

/// Migrate only literal, previously managed link destinations. The parser
/// borrows plain URLs directly from the input, including reference definitions.
/// Using that exact slice avoids replacing identical text in labels, titles,
/// inline code, fenced examples, or metadata. Leave generated URLs alone.
pub fn migrate_assets(root: &Path, id: &str, body: &str) -> Result<String, String> {
    validate_id(id)?;
    if !body.contains("assets/") {
        return Ok(body.to_owned());
    }
    let mut copied = BTreeMap::new();
    let mut insertions = BTreeSet::new();
    for dest in destinations(body) {
        let CowStr::Borrowed(url) = dest else {
            continue;
        };
        let Ok((None, name)) = parts(url) else {
            continue;
        };
        let Some(at) = name.as_ptr().addr().checked_sub(body.as_ptr().addr()) else {
            continue;
        };
        if !body.get(at..).is_some_and(|s| s.starts_with(name)) {
            continue;
        }
        let valid = match copied.get(name) {
            Some(&valid) => valid,
            None => {
                let valid = if let Ok(source) = asset_path(root, url) {
                    let dir = directory(root, Some(id), true)?;
                    let staged = Staged::copy(&dir, open_managed(&source)?)?;
                    if staged.matches(name) {
                        staged.publish(&dir.join(name))?;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                copied.insert(name, valid);
                valid
            }
        };
        if valid {
            insertions.insert(at);
        }
    }
    let mut out = String::with_capacity(body.len() + insertions.len() * (id.len() + 1));
    let mut previous = 0;
    for at in insertions {
        out.push_str(&body[previous..at]);
        out.push_str(id);
        out.push('/');
        previous = at;
    }
    out.push_str(&body[previous..]);
    Ok(out)
}
