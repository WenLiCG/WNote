//! Single-library directory operations. A merge commits one complete note at a
//! time. Copying a library to an empty directory leaves the original in place.
use crate::{backup, files, store::Store};
use pulldown_cmark::CowStr;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use ulid::Ulid;
use unicode_normalization::UnicodeNormalization;

mod export;
pub use export::{is_export, restore_export};

type Result<T> = std::result::Result<T, String>;
const DB: &str = "library.sqlite";

#[derive(Clone, Debug)]
pub struct Summary {
    pub path: PathBuf,
    pub count: usize,
    pub empty: bool,
    pub existing: bool,
}

pub(crate) fn local_dir(dir: &Path) -> Result<PathBuf> {
    files::local(dir)?;
    let abs = std::path::absolute(dir).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        let drive = abs.ancestors().last().ok_or("请选择本地磁盘目录")?;
        let wide: Vec<u16> = drive.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: wide is a NUL-terminated volume root. DRIVE_REMOTE is 4.
        if unsafe { GetDriveTypeW(wide.as_ptr()) } == 4 {
            return Err("请选择本地磁盘目录".into());
        }
    }
    for parent in abs.ancestors().collect::<Vec<_>>().into_iter().rev() {
        files::regular(parent, true)?;
    }
    let full = fs::canonicalize(&abs).map_err(|e| e.to_string())?;
    files::local(&full)?;
    Ok(antheia_io::plain_path(&full))
}

fn markdown(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md"))
}

fn entries(dir: &Path) -> Result<Vec<PathBuf>> {
    fs::read_dir(dir)
        .and_then(|rows| rows.map(|e| e.map(|v| v.path())).collect())
        .map_err(|e| format!("无法列出 {}（{e}）", dir.display()))
}

pub fn inspect(root: &Path, dir: &Path) -> Result<Summary> {
    let root = local_dir(root)?;
    let path = local_dir(dir)?;
    backup::check_library(&path)?;
    let key = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    if key(&root).starts_with(key(&path)) || key(&path).starts_with(key(&root)) {
        return Err("请另选目录，两个笔记库不能相同或互相包含。".into());
    }
    let list = entries(&path)?;
    let mut count = 0;
    for p in &list {
        let name = p
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        if name.starts_with(DB) || name == ".qinote.lock" {
            files::regular(p, false)?;
        }
        if name == "assets" {
            files::regular(p, true)?;
        }
        if markdown(p) && fs::symlink_metadata(p).is_ok_and(|m| m.is_file()) {
            count += 1;
        }
    }
    let existing = files::present(&path.join(DB))?;
    Ok(Summary {
        path,
        count,
        empty: list.is_empty(),
        existing,
    })
}

fn text(path: &Path) -> Result<String> {
    read_text(files::open_managed(path)?)
}

fn read_text(mut file: File) -> Result<String> {
    let mut body = String::new();
    file.read_to_string(&mut body)
        .map_err(|e| format!("无法读取 UTF-8 正文（{e}）"))?;
    files::validate_body(&body)?;
    Ok(body)
}

fn digest(path: &Path) -> Result<String> {
    files::transfer(files::open_managed(path)?, io::sink()).map_err(|e| e.to_string())
}

// Reject Windows device names, alternate streams, short-name aliases,
// hidden/configuration paths and internal artifacts before filesystem access.
fn safe_part(part: &str) -> bool {
    let key = part.nfkc().collect::<String>().to_lowercase();
    if key.is_empty()
        || key.starts_with('.')
        || key.ends_with(['.', ' ', '~'])
        || key
            .chars()
            .any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
        || key
            .as_bytes()
            .windows(2)
            .any(|w| w[0] == b'~' && w[1].is_ascii_digit())
        || key.starts_with("library.sqlite")
        || key.starts_with("library.v1-")
        || key.starts_with("qinote.")
        || key.contains(".sqlite-")
        || matches!(
            key.as_str(),
            "manifest.json" | "documents.json" | "desktop.ini" | "thumbs.db"
        )
        || [".tmp", ".temp", ".partial", ".part", ".sqlite"]
            .iter()
            .any(|s| key.ends_with(s))
    {
        return false;
    }
    let base = key.split('.').next().unwrap_or_default().trim_end();
    !matches!(
        base,
        "con" | "prn" | "aux" | "nul" | "clock$" | "conin$" | "conout$"
    ) && !["com", "lpt"].iter().any(|prefix| {
        base.strip_prefix(prefix)
            .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
    })
}

// Decode before checking containment. Never interpret a linked URL as a
// command, a device path or a request to follow a junction out of the folder.
fn relative(url: &str) -> Result<Option<PathBuf>> {
    if url.is_empty() || url.starts_with(['#', '/', '?']) || url.contains(':') {
        return Ok(None);
    }
    let decoded = files::assets::decode_path(url)?;
    let path = PathBuf::from(decoded.strip_prefix("./").unwrap_or(&decoded));
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(n) if safe_part(&n.to_string_lossy())))
    {
        return Err("附件路径不安全或属于笔记库内部文件".into());
    }
    if path.components().count() == 1
        && markdown(Path::new(url.split(['?', '#']).next().unwrap_or_default()))
    {
        return Ok(None);
    }
    if url.contains(['#', '?']) {
        return Err("请检查附件地址中的查询字符串或片段".into());
    }
    Ok(Some(path))
}

fn checked_link(base: &Path, relative: &Path) -> Result<PathBuf> {
    let mut path = base.to_path_buf();
    let mut parts = relative.iter().peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        files::regular(&path, parts.peek().is_some())?;
    }
    Ok(path)
}

// Borrowed destinations include reference definitions. Offset replacement
// preserves link text, code samples, titles, front matter and other URLs.
struct Plan {
    body: String,
    resources: HashMap<PathBuf, String>,
    urls: BTreeMap<usize, (usize, PathBuf)>,
}

impl Plan {
    fn prepare(root: &Path, file: File) -> Result<Self> {
        let body = read_text(file)?;
        let mut urls = BTreeMap::new();
        let mut resources = HashMap::new();
        for dest in files::assets::destinations(&body) {
            let url = dest.strip_prefix("./").unwrap_or(&dest);
            if url.starts_with("assets/") {
                files::assets::classify(url)?;
            }
            let Some(rel) = relative(&dest)? else {
                continue;
            };
            let CowStr::Borrowed(url) = dest else {
                return Err("附件地址包含无法安全替换的转义字符".into());
            };
            let start = url
                .as_ptr()
                .addr()
                .checked_sub(body.as_ptr().addr())
                .filter(|&i| body.get(i..).is_some_and(|s| s.starts_with(url)))
                .ok_or("无法识别附件地址")?;
            if !resources.contains_key(&rel) {
                let source = checked_link(root, &rel)?;
                let mut filename = digest(&source)?;
                let ext = files::extension(&rel);
                if !ext.is_empty() {
                    filename.push('.');
                    filename.push_str(&ext);
                }
                if let Some(stem) = rel.file_stem().and_then(|s| s.to_str())
                    && stem.len() == 64
                    && stem.bytes().all(|b| b.is_ascii_hexdigit())
                    && !filename[..64].eq_ignore_ascii_case(stem)
                {
                    return Err("附件内容校验失败".into());
                }
                resources.insert(rel.clone(), filename);
            }
            urls.insert(start, (url.len(), rel));
        }
        Ok(Self {
            body,
            resources,
            urls,
        })
    }

    fn render(&self, id: &str) -> String {
        let mut body = String::with_capacity(self.body.len());
        let mut pos = 0;
        for (&at, (len, key)) in &self.urls {
            body.push_str(&self.body[pos..at]);
            body.push_str(&format!("assets/{id}/{}", self.resources[key]));
            pos = at + len;
        }
        body.push_str(&self.body[pos..]);
        body
    }
}

fn import_one(
    store: &Store,
    root: &Path,
    source: &Path,
    file: File,
    title: &str,
    tags: &[String],
    ids: &mut Vec<String>,
) -> Result<bool> {
    let plan = Plan::prepare(source, file)?;
    for id in ids.iter() {
        let local = store.document_path(id)?;
        if text(&local).is_ok_and(|s| s == plan.render(id)) {
            return Ok(false);
        }
    }
    let id = Ulid::new().to_string().to_ascii_lowercase();
    for (rel, filename) in &plan.resources {
        let src = files::open_managed(&checked_link(source, rel)?)?;
        let link = files::assets::place(root, &id, rel, src)?;
        if !link.ends_with(&format!("](assets/{id}/{filename})")) {
            return Err("复制期间附件有变化，请重试".into());
        }
    }
    store.create_with_id(&id, title, &plan.render(&id), tags)?;
    ids.push(id);
    Ok(true)
}

/// Preserve the source's saved classification even if it has an unsaved title
/// or different draft tags. Unregistered Markdown files are also candidates.
pub fn merge(store: &Store, root: &Path, source: &Path) -> Result<String> {
    let info = inspect(root, source)?;
    let mut files = entries(&info.path)?;
    files.retain(|p| markdown(p));
    files.sort();
    let mut originals = HashMap::new();
    let mut owners = HashMap::new();
    let reader = info
        .existing
        .then(|| Store::open_reader(&info.path.join(DB)))
        .transpose()?;
    if let Some(reader) = &reader {
        owners = crate::store::sync::source_owners(reader, &files)?;
        for n in reader.saved_notes()? {
            let p = reader.document_path(&n.id)?;
            originals.insert(n.id.clone(), (p, n));
        }
    }
    let mut known: HashMap<String, Vec<String>> = HashMap::new();
    for n in store.saved_notes()?.into_iter().filter(|n| !n.deleted) {
        known.entry(n.title.to_lowercase()).or_default().push(n.id);
    }
    let mut imported = 0;
    let mut duplicate = 0;
    let mut errors = Vec::new();
    for path in files {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let owner = owners.get(&name.to_ascii_lowercase());
        let original = owner.and_then(|id| originals.remove(id));
        let stem = || {
            path.file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        let (title, tags) = match original {
            Some((_, n)) if n.deleted => continue,
            Some((old, n)) if old.file_name() == path.file_name() => (n.title, n.tags),
            Some((_, n)) => (stem(), n.tags),
            None => (stem(), vec![]),
        };
        let ids = known.entry(title.to_lowercase()).or_default();
        let file = match &reader {
            Some(reader) => reader.merge_source(owner.map(String::as_str), &path),
            None => files::open_managed(&path),
        };
        match file.and_then(|f| import_one(store, root, &info.path, f, &title, &tags, ids)) {
            Ok(true) => imported += 1,
            Ok(false) => duplicate += 1,
            Err(e) => errors.push(format!("{name}（{e}）")),
        }
    }
    for (path, _) in originals.into_values().filter(|(_, n)| !n.deleted) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        errors.push(format!("{name}（源文件缺失）"));
    }
    let mut report = format!(
        "已导入 {imported} 篇，重复 {duplicate} 篇，未完成 {} 篇。",
        errors.len()
    );
    for e in errors.iter().take(3) {
        report.push('\n');
        report.push_str(e);
    }
    Ok(report)
}

fn prepare_copy(store: &Store, root: &Path, stage: &Path) -> Result<()> {
    // The snapshot manifest describes a backup only. The new working library
    // is verified before publication and receives its own session database.
    for name in ["manifest.json", "documents.json"] {
        fs::remove_file(stage.join(name)).map_err(|e| e.to_string())?;
    }
    let copy = Store::open_deferred(&stage.join(DB))?;
    if let Some(state) = store.session()? {
        copy.set_session(&state)?;
        if copy.session()?.as_deref() != Some(&state) {
            return Err("会话复制校验失败".into());
        }
    }
    ensure_included(root, stage)
}

pub(crate) fn ensure_included(root: &Path, stage: &Path) -> Result<()> {
    for path in entries(root)?.into_iter().filter(|p| markdown(p)) {
        let file = path.file_name().ok_or("文件名无效")?;
        if file.to_string_lossy().starts_with(['.', '~'])
            || fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir())
        {
            continue;
        }
        let staged = stage.join(file);
        if !files::present(&staged)? {
            return Err(format!(
                "{} 尚未收录，请按 F5 刷新并检查文件格式。",
                file.to_string_lossy()
            ));
        }
    }
    Ok(())
}

/// Resolve ordinary local resources for backup sizing and copying alike.
/// Broken links and non-file syntax shouldn't prevent a backup.
pub(crate) fn linked_sources<'a>(
    store: &Store,
    root: &'a Path,
) -> Result<impl Iterator<Item = (PathBuf, PathBuf)> + 'a> {
    files::regular(root, true)?;
    let mut paths = BTreeSet::new();
    store.visit_bodies(|_, _, body, _| {
        for url in files::assets::destinations(body) {
            if let Ok(Some(rel)) = relative(&url)
                && !files::assets::managed_link(&url)
                // Root Markdown belongs to the document snapshot. Subdirectories
                // are never scanned, even when a linked resource ends in .md.
                && !(markdown(&rel) && rel.components().count() == 1)
            {
                paths.insert(rel);
            }
        }
        Ok(())
    })?;
    Ok(paths
        .into_iter()
        .filter_map(move |rel| checked_link(root, &rel).ok().map(|src| (rel, src))))
}

/// Once a source has been accepted, verify its copy against the frozen backup.
pub(crate) fn copy_linked_files(
    store: &Store,
    root: &Path,
    stage: &Path,
) -> Result<BTreeMap<String, String>> {
    copy_sources(stage, linked_sources(store, root)?)
}

/// Only carry ordinary assets named in the selected Markdown. Never enumerate
/// all local links or unrelated resources for a portable export.
pub(crate) fn export_resources(
    root: &Path,
    stage: &Path,
    hrefs: &BTreeSet<String>,
) -> Result<BTreeMap<String, String>> {
    files::regular(root, true)?;
    copy_sources(
        stage,
        hrefs.iter().filter_map(|href| {
            let rel = relative(href).ok()??;
            checked_link(root, &rel).ok().map(|src| (rel, src))
        }),
    )
}

fn copy_sources(
    stage: &Path,
    sources: impl Iterator<Item = (PathBuf, PathBuf)>,
) -> Result<BTreeMap<String, String>> {
    files::regular(stage, true)?;
    let mut hashes = BTreeMap::new();
    for (rel, src) in sources {
        let mut parent = stage.to_path_buf();
        if let Some(dir) = rel.parent() {
            for part in dir.iter() {
                parent.push(part);
                if !files::present(&parent)? {
                    fs::create_dir(&parent).map_err(|e| e.to_string())?;
                }
                files::regular(&parent, true)?;
            }
        }
        let dest = stage.join(&rel);
        if files::present(&dest)? {
            if digest(&dest)? != digest(&src)? {
                return Err("备份附件重名且内容不一致".into());
            }
            continue;
        }
        let input = files::open_managed(&src)?;
        let mut f = File::create_new(&dest).map_err(|e| e.to_string())?;
        let sha = files::transfer(input, &mut f).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
        drop(f);
        if digest(&dest)? != sha {
            return Err("复制的附件校验失败".into());
        }
        hashes.insert(rel.to_string_lossy().replace('\\', "/"), sha);
    }
    Ok(hashes)
}

pub fn relocate(store: &Store, root: &Path, empty_dest: &Path) -> Result<()> {
    let info = inspect(root, empty_dest)?;
    if !info.empty {
        return Err("整库迁移需要一个空目录。".into());
    }
    let stage = info.path.join(format!(".qinote-{}.partial", Ulid::new()));
    backup::strict_copy(store, root, &stage)?;
    let result = (|| {
        prepare_copy(store, root, &stage)?;
        if entries(&info.path)?.as_slice() != std::slice::from_ref(&stage) {
            return Err("目标目录已发生变化，已停止迁移。".into());
        }
        // Keep the selected directory and its ACLs. Never replace a path if a
        // concurrent writer got there first. Publish the main DB last.
        let db = stage.join(DB);
        let mut paths = entries(&stage)?;
        paths.sort_by_key(|p| p == &db);
        for path in paths {
            let target = info.path.join(path.file_name().ok_or("迁移文件名无效")?);
            files::move_new(&path, &target)
                .map_err(|e| format!("无法完成迁移，原库保留，目标可能有部分副本（{e}）"))?;
        }
        Ok(())
    })();
    if files::present(&stage)? {
        files::regular(&stage, true)?;
        fs::remove_dir_all(&stage)
            .map_err(|e| format!("无法清理临时目录 {}（{e}）", stage.display()))?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Sandbox(PathBuf);
    impl Sandbox {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("qinote-lib-{}", Ulid::new()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn folder(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::create_dir(&path).unwrap();
            path
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn portable_restore_preserves_original_text_identity_and_only_included_resources() -> Result<()>
    {
        let d = Sandbox::new();
        let root = d.folder("源库");
        let source = d.0.join("导出包");
        let dest = d.0.join("新库");
        let owner = crate::store::new_id();
        let link = files::attach_bytes(&root, &owner, Path::new("截图.png"), b"managed")?;
        fs::write(root.join("assets/logo.png"), b"ordinary").unwrap();
        let note = |text: String, draft| files::ExportNote {
            id: crate::store::new_id(),
            title: "同名 / 测试".into(),
            tags: vec!["工作/设备".into(), "个人".into()],
            text,
            draft,
        };
        let notes = [
            note(format!("草稿\r\n{link}\r\n![图](assets/logo.png)"), true),
            note("---\n自定义: 1\n---\n正文\n".into(), false),
        ];
        files::export(&root, &source, &notes)?;
        assert!(is_export(&source)?);
        restore_export(&source, &dest)?;
        assert!(!source.join(DB).exists());
        assert!(restore_export(&source, &dest).is_err());
        assert!(restore_export(&source, &source.join("不能覆盖")).is_err());
        let store = Store::open(&dest.join(DB))?;
        assert_eq!(store.notes()?.len(), notes.len());
        for note in &notes {
            let loaded = store.load(&note.id)?;
            assert_eq!(loaded.title, note.title);
            assert_eq!(loaded.body, note.text);
            assert_eq!(loaded.tags, note.tags);
            assert!(!loaded.dirty && !loaded.deleted);
        }
        let href = files::assets::asset_links(&link).next().unwrap();
        assert_eq!(fs::read(dest.join(&href)).unwrap(), b"managed");
        assert_eq!(fs::read(dest.join("assets/logo.png")).unwrap(), b"ordinary");
        let reject = d.0.join("失败目标");
        fs::remove_file(source.join("assets/logo.png")).unwrap();
        assert!(restore_export(&source, &reject).is_err());
        fs::write(source.join("assets/logo.png"), b"ordinary").unwrap();
        fs::write(source.join(&href), b"damaged").unwrap();
        assert!(restore_export(&source, &reject).is_err());
        fs::remove_file(source.join(&href)).unwrap();
        assert!(restore_export(&source, &reject).is_err());
        assert!(!reject.exists());
        Ok(())
    }

    #[test]
    fn legacy_export_restores_but_unsafe_or_tampered_packages_never_publish() -> Result<()> {
        let d = Sandbox::new();
        let root = d.folder("输入");
        let source = d.0.join("导出");
        let dest = d.0.join("恢复");
        let notes = [files::ExportNote {
            id: crate::store::new_id(),
            title: "原文".into(),
            tags: vec!["上级/子标签".into()],
            text: "汉字开头".into(),
            draft: false,
        }];
        files::export(&root, &source, &notes)?;
        let path = source.join("manifest.json");
        let mut original: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        original
            .as_object_mut()
            .unwrap()
            .remove("linked_files_sha256");
        let write = |value: &serde_json::Value| {
            fs::write(&path, serde_json::to_vec(value).unwrap()).unwrap()
        };
        write(&original);
        restore_export(&source, &d.0.join("旧版"))?;
        for (field, value) in [
            ("file", serde_json::json!("../原文.md")),
            ("id", serde_json::json!("bad")),
            ("tags", serde_json::json!(["伪造"])),
            ("added_header_bytes", serde_json::json!(1)),
            ("added_header_bytes", serde_json::json!(99999)),
            ("sha256", serde_json::json!("0".repeat(64))),
        ] {
            let mut invalid = original.clone();
            invalid["notes"][0][field] = value;
            write(&invalid);
            assert!(restore_export(&source, &dest).is_err(), "{field}");
            assert!(!dest.exists());
        }
        assert!(
            !entries(&d.0)?
                .iter()
                .any(|p| p.extension().is_some_and(|e| e == "partial"))
        );
        Ok(())
    }

    #[test]
    fn merge_preserves_labels_and_rewrites_only_local_link_destinations() -> Result<()> {
        let d = Sandbox::new();
        let root = d.folder("当前库");
        let src = d.folder("导入");
        let store = Store::open(&root.join(DB))?;
        let old = store.create("单词", "其他同名笔记", &[])?;
        fs::create_dir(src.join("media")).unwrap();
        fs::write(src.join("media/图 1.png"), b"img").unwrap();
        fs::write(src.join("doc.pdf"), b"attachment").unwrap();
        let original = "![单词图](media/图%201.png)\n[资料][ref]\n\n[ref]: doc.pdf\n\n`doc.pdf` [在线](https://example.org)";
        fs::write(src.join("单词.MD"), original).unwrap();
        fs::write(src.join("失效.md"), "![图](missing.png)").unwrap();
        fs::write(src.join("越界.md"), "[越界](%2e%2e/outside.txt)").unwrap();
        fs::write(d.0.join("outside.txt"), "不得读取").unwrap();
        let s = inspect(&root, &src)?;
        assert_eq!(s.count, 3);
        assert!(!s.empty && !s.existing);
        let msg = merge(&store, &root, &src)?;
        assert!(
            msg.contains("已导入 1 篇") && msg.contains("未完成 2 篇"),
            "{msg}"
        );
        assert_eq!(store.load(&old)?.body, "其他同名笔记");
        let list = store.notes()?;
        assert_eq!(list.len(), 2);
        let id = &list.iter().find(|n| n.id != old).unwrap().id;
        let imported = store.load(id)?;
        assert!(imported.body.contains(&format!("![单词图](assets/{id}/")));
        assert!(imported.body.contains(&format!("[ref]: assets/{id}/")));
        assert!(
            imported
                .body
                .contains("`doc.pdf` [在线](https://example.org)")
        );
        assert_eq!(text(&src.join("单词.MD"))?, original);
        assert_eq!(entries(&files::asset_dir(&root, id)?)?.len(), 2);
        assert!(merge(&store, &root, &src)?.contains("重复 1 篇"));
        assert_eq!(store.notes()?.len(), 2);
        assert_eq!(entries(&root.join("assets"))?.len(), 1);
        Ok(())
    }

    #[test]
    fn merge_uses_saved_tags_and_body_and_excludes_trash() -> Result<()> {
        let d = Sandbox::new();
        let root = d.folder("current");
        let src = d.folder("source");
        let store = Store::open(&root.join(DB))?;
        let source = Store::open(&src.join(DB))?;
        let id = Ulid::new().to_string().to_ascii_lowercase();
        let link = files::attach_bytes(&src, &id, Path::new("说明.pdf"), b"contents")?;
        source.create_with_id(&id, "保存版", &link, &["英语/阅读".into()])?;
        let mut draft = source.load(&id)?;
        draft.title = "草稿".to_string();
        draft.tags = vec!["修改后".into()];
        draft.body = "未保存".into();
        source.draft(&draft)?;
        source.trash(&source.create("回收站", "不导入", &[])?)?;
        let msg = merge(&store, &root, &src)?;
        let notes = store.notes()?;
        assert_eq!(notes.len(), 1, "{msg}");
        let note = store.load(&notes[0].id)?;
        assert_eq!(note.title, "保存版");
        assert_eq!(note.tags, ["英语/阅读"]);
        assert!(note.body.contains(&format!("assets/{}/", note.id)));
        assert_eq!(source.load(&id)?.body, "未保存");
        assert!(merge(&store, &root, &src)?.contains("重复 1 篇"));
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn merge_follows_offline_renames_without_writing_the_source_index() -> Result<()> {
        let d = Sandbox::new();
        let root = d.folder("current");
        let src = d.folder("source");
        let store = Store::open(&root.join(DB))?;
        let source = Store::open(&src.join(DB))?;
        let id = source.create("A", "saved text", &["work".into()])?;
        source.trash(&source.create("B", "deleted text", &[])?)?;
        crate::store::sync::Scanner::default().scan(&source, &[], &[], true)?;
        drop(source);
        fs::rename(src.join("A.md"), src.join("C.md")).unwrap();
        fs::rename(src.join("B.md"), src.join("D.md")).unwrap();
        let report = merge(&store, &root, &src)?;
        assert!(report.contains("已导入 1 篇") && report.contains("未完成 0 篇"));
        let imported = store.saved_notes()?;
        assert_eq!(imported.len(), 1);
        assert_eq!(imported[0].title, "C");
        assert_eq!(imported[0].tags, ["work"]);
        assert!(store.search("deleted text")?.is_empty());
        let reader = Store::open_reader(&src.join(DB))?;
        assert_eq!(reader.document_path(&id)?, src.join("A.md"));
        Ok(())
    }

    #[test]
    fn merge_stops_when_an_unindexed_rename_could_be_trashed() -> Result<()> {
        let d = Sandbox::new();
        let root = d.folder("current");
        let src = d.folder("source");
        let store = Store::open(&root.join(DB))?;
        let source = Store::open(&src.join(DB))?;
        source.trash(&source.create("A", "deleted text", &[])?)?;
        drop(source);
        fs::rename(src.join("A.md"), src.join("C.md")).unwrap();
        assert!(merge(&store, &root, &src).unwrap_err().contains("F5"));
        assert!(store.notes()?.is_empty());
        Ok(())
    }

    #[test]
    fn relocate_preserves_session_saved_note_draft_tags_trash_and_attachments() -> Result<()> {
        let d = Sandbox::new();
        let root = d.folder("current");
        let dest = d.folder("new");
        let store = Store::open(&root.join(DB))?;
        fs::create_dir(root.join("media")).unwrap();
        fs::write(root.join("media/x.png"), b"photo").unwrap();
        fs::write(root.join("media/详情.md"), b"linked markdown").unwrap();
        let body = "![x](media/x.png) [资料](media/详情.md)";
        let id = store.create("示例", body, &["资料/图片".to_owned()])?;
        let mut draft = store.load(&id)?;
        draft.body = files::attach_bytes(&root, &id, Path::new("doc.pdf"), b"contents")?;
        fs::write(root.join("media/draft.png"), b"draft image").unwrap();
        draft.body.push_str("\n![草稿](media/draft.png)");
        store.draft(&draft)?;
        store.trash(&id)?;
        store.set_session("本机草稿")?;
        assert!(inspect(&root, &dest)?.empty);
        relocate(&store, &root, &dest)?;
        assert!(inspect(&root, &dest)?.existing);
        let copied = Store::open(&dest.join(DB))?;
        assert_eq!(copied.session()?.as_deref(), Some("本机草稿"));
        let note = copied.load(&id)?;
        assert!(note.deleted && note.dirty);
        assert_eq!(note.tags, ["资料/图片"]);
        assert_eq!(note.body, draft.body);
        assert!(files::asset_dir(&dest, &id)?.is_dir());
        assert_eq!(
            fs::read(dest.join("media/draft.png")).unwrap(),
            b"draft image"
        );
        assert_eq!(fs::read(dest.join("media/x.png")).unwrap(), b"photo");
        assert_eq!(text(&copied.document_path(&id)?)?, body);
        assert_eq!(text(&dest.join("media/详情.md"))?, "linked markdown");
        assert!(!dest.join("manifest.json").exists());
        assert!(store.load(&id)?.deleted);
        assert!(relocate(&store, &root, &dest).is_err());
        Ok(())
    }

    #[test]
    fn overlapping_dirs_and_partial_copies_are_rejected() -> Result<()> {
        let d = Sandbox::new();
        let root = d.folder("current");
        let dest = d.folder("new");
        let store = Store::open(&root.join(DB))?;
        assert!(inspect(&root, &root).is_err());
        assert!(inspect(&root, &d.0).is_err());
        let nested = d.folder("current/nested");
        assert!(inspect(&root, &nested).is_err());
        fs::write(root.join("unregistered.md"), "new").unwrap();
        assert!(relocate(&store, &root, &dest).is_err());
        assert!(entries(&dest)?.is_empty());
        fs::write(dest.join("preserved.txt"), "existing").unwrap();
        assert!(relocate(&store, &root, &dest).is_err());
        assert_eq!(text(&dest.join("preserved.txt"))?, "existing");
        Ok(())
    }
    #[test]
    fn local_backup_never_follows_unsafe_links_or_overwrites_files() -> Result<()> {
        let d = Sandbox::new();
        let root = d.folder("current");
        let stage = d.folder("stage");
        let media = d.folder("current/media");
        let store = Store::open(&root.join(DB))?;
        fs::write(media.join("doc 1.pdf"), b"document").unwrap();
        fs::write(media.join("secret.tmp"), b"temp").unwrap();
        fs::write(root.join(".env"), b"private").unwrap();
        fs::write(d.0.join("outside.pdf"), b"outside").unwrap();
        let links = [
            "../outside.pdf",
            "%2e%2e/outside.pdf",
            "C%3A/some.file",
            "https://example.org/a",
            "file:///outside",
            "//remote/file",
            "media/secret.tmp",
            "media/doc.pdf:other",
            "media/doc.pdf%3aother",
            "a/..%20/x",
            "%2Eenv",
            "CON.txt",
            "LPT².jpg",
            "MANIFE~1.JSO",
            "library.sqlite",
            "library.sqlite.session",
            "library.v1-example.sqlite",
            "documents.json",
            ".qinote-123.partial/x",
            "manifest.json",
        ];
        for url in links {
            assert!(!matches!(relative(url), Ok(Some(_))), "{url}");
        }
        let mut body = "[说明](media/doc%201.pdf) [未找到](not-found.png)".to_string();
        for url in links {
            body.push_str(&format!("\n[测试]({url})"));
        }
        let id = store.create("说明", &body, &[])?;
        let hashes = copy_linked_files(&store, &root, &stage)?;
        assert_eq!(hashes.len(), 1);
        assert_eq!(hashes["media/doc 1.pdf"], digest(&media.join("doc 1.pdf"))?);
        let dest = stage.join("media/doc 1.pdf");
        assert_eq!(text(&dest)?, "document");
        fs::write(&dest, "other").unwrap();
        assert!(copy_linked_files(&store, &root, &stage).is_err());
        assert_eq!(text(&dest)?, "other");
        assert_eq!(store.load(&id)?.body, body);
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn linked_file_source_and_destination_refuse_junctions() -> Result<()> {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        let d = Sandbox::new();
        let root = d.folder("current");
        let stage = d.folder("stage");
        let outside = d.folder("outside");
        let store = Store::open(&root.join(DB))?;
        store.create("example", "![test](media/a.png)", &[])?;
        fs::write(outside.join("a.png"), b"outside").unwrap();
        let link = |alias: &str| {
            let out = Command::new("cmd.exe")
                .current_dir(&d.0)
                .args(["/d", "/c", "mklink", "/J", alias, "outside"])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
        };
        link(r"current\media");
        assert!(copy_linked_files(&store, &root, &stage)?.is_empty());
        assert!(entries(&stage)?.is_empty());
        fs::remove_dir(root.join("media")).unwrap();
        let media = d.folder("current/media");
        fs::write(media.join("a.png"), b"personal").unwrap();
        link(r"stage\media");
        assert!(copy_linked_files(&store, &root, &stage).is_err());
        fs::remove_dir(stage.join("media")).unwrap();
        assert_eq!(text(&outside.join("a.png"))?, "outside");
        Ok(())
    }
}
