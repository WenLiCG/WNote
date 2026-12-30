//! File boundaries for the local notebook. Managed attachments are immutable
//! and content-addressed. External files are never written by draft recovery.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use ulid::Ulid;

mod export;
mod external;
pub(crate) use export::links;
pub use export::{ExportNote, export};
pub use external::{External, open_external, save_external};

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|v| v.to_str())
        .filter(|v| v.len() <= 24 && v.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or_default()
        .to_ascii_lowercase()
}

pub fn is_image(path: &Path) -> bool {
    matches!(
        extension(path).as_str(),
        "png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp"
    )
}

pub fn is_text(path: &Path) -> bool {
    matches!(
        extension(path).as_str(),
        "md" | "markdown" | "mdown" | "txt" | "log" | "mdx"
    )
}

fn unique_id() -> String {
    Ulid::new().to_string().to_ascii_lowercase()
}

/// Reject UNC and device paths before touching the file system.
pub(crate) fn local(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if let Some(Component::Prefix(p)) = path.components().next() {
            if !matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) {
                return Err("仅支持本地磁盘文件".into());
            }
        }
        if path
            .components()
            .any(|c| matches!(c, Component::Normal(n) if n.to_string_lossy().contains(':')))
        {
            return Err("不支持文件的附加数据流".into());
        }
    }
    if path.as_os_str().is_empty() {
        return Err("文件路径为空".into());
    }
    Ok(())
}

pub(crate) fn regular(path: &Path, directory: bool) -> Result<(), String> {
    let meta =
        fs::symlink_metadata(path).map_err(|e| format!("无法访问 {}，{e}", path.display()))?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(format!("请使用本地普通文件或目录，{}", path.display()));
        }
    }
    if (directory && meta.is_dir()) || (!directory && meta.is_file()) {
        Ok(())
    } else {
        Err(format!("文件类型不匹配，{}", path.display()))
    }
}

// Explicitly selected files may be on a synced drive. Restrict the actual
// destination and refuse concurrent writers while streaming a source.
pub(crate) fn open_source(path: &Path) -> Result<File, String> {
    local(path)?;
    let source = fs::canonicalize(path).map_err(|e| format!("无法读取 {}，{e}", path.display()))?;
    local(&source)?;
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
        opts.share_mode(FILE_SHARE_READ);
    }
    let file = opts
        .open(source)
        .map_err(|e| format!("无法读取 {}，{e}", path.display()))?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("仅支持单个普通文件".into());
    }
    Ok(file)
}

fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create_new(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Stream the bytes once. The same digest verifies immutable names at export.
pub(crate) fn transfer(mut source: impl Read, mut target: impl Write) -> io::Result<String> {
    let mut hash = Sha256::new();
    let mut block = [0_u8; 64 * 1024];
    loop {
        let n = source.read(&mut block)?;
        if n == 0 {
            break;
        }
        target.write_all(&block[..n])?;
        hash.update(&block[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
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

fn place(root: &Path, name: &Path, source: impl Read) -> Result<String, String> {
    local(root)?;
    let dir = root.join("assets");
    match fs::create_dir(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("无法创建附件目录，{e}")),
    }
    regular(&dir, true)?;
    let tmp = dir.join(format!(".{}.part", unique_id()));
    let mut writer = File::create_new(&tmp).map_err(|e| format!("无法写入附件，{e}"))?;
    let result = (|| -> io::Result<String> {
        let digest = transfer(source, &mut writer)?;
        writer.sync_all()?;
        drop(writer);
        let ext = extension(name);
        let filename = if ext.is_empty() {
            digest.clone()
        } else {
            format!("{digest}.{ext}")
        };
        let dest = dir.join(&filename);
        if dest.try_exists()? {
            regular(&dest, false).map_err(io::Error::other)?;
            let file = open_source(&dest).map_err(io::Error::other)?;
            if transfer(file, io::sink())? != digest {
                return Err(io::Error::other("同名附件内容异常，已保留原文件"));
            }
        } else {
            fs::rename(&tmp, &dest)?;
        }
        let label = name.file_name().and_then(|n| n.to_str()).unwrap_or("附件");
        let mark = if is_image(name) { "!" } else { "" };
        Ok(format!(
            "{mark}[{}](assets/{filename})",
            escaped_label(label)
        ))
    })();
    let _ = fs::remove_file(tmp);
    result.map_err(|e| format!("保存附件失败，{e}"))
}

/// Takes a copy and returns the Markdown to insert only once it is durable.
pub fn attach(root: &Path, source: &Path) -> Result<String, String> {
    place(root, source, open_source(source)?)
}

/// CPUI validates and, for Windows DIBs, encodes the PNG before passing it here.
pub fn paste_png(root: &Path, png: &[u8]) -> Result<String, String> {
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("剪贴板内容不是 PNG 图片".into());
    }
    place(root, Path::new("截图.png"), png)
}

/// Resolve links created by this module, never arbitrary Markdown paths or URLs.
pub fn asset_path(root: &Path, href: &str) -> Result<PathBuf, String> {
    local(root)?;
    let name = href
        .strip_prefix("./")
        .unwrap_or(href)
        .strip_prefix("assets/")
        .ok_or("不是库内附件")?;
    let (hash, ext) = name.split_once('.').unwrap_or((name, ""));
    if hash.len() != 64
        || !hash.bytes().all(|b| b.is_ascii_hexdigit())
        || name.ends_with('.')
        || ext.len() > 24
        || !ext.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Err("附件路径无效".into());
    }
    let dir = root.join("assets");
    regular(&dir, true)?;
    let file = dir.join(name);
    regular(&file, false)?;
    Ok(file)
}

#[cfg(test)]
mod tests;
