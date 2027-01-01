//! File boundaries for the local notebook. Managed attachments are immutable
//! and content-addressed. External files are never written by draft recovery.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use ulid::Ulid;

pub(crate) mod assets;
pub(crate) mod export;
mod external;
mod hex;
pub use assets::{asset_dir, asset_path, attach, attach_bytes, migrate_assets};
pub(crate) use assets::{links, validate_id};
pub use export::ExportNote;
#[cfg(test)]
pub use export::export;
pub(crate) use export::export_iter;
pub(crate) use external::replace_checked;
pub use external::{
    External, open_external, open_hex, open_text_view, save_external, suggest_text,
};

pub(crate) fn validate_body(body: &str) -> Result<(), String> {
    if body.contains('\0') {
        return Err("正文包含空字符，请确认 Markdown 使用 UTF-8 编码".into());
    }
    Ok(())
}

pub(crate) fn extension(path: &Path) -> String {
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

/// CPUI validates and, for Windows DIBs, encodes the PNG before passing it here.
pub fn paste_png(root: &Path, id: &str, png: &[u8]) -> Result<String, String> {
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("剪贴板内容不是 PNG 图片".into());
    }
    attach_bytes(root, id, Path::new("截图.png"), png)
}

const MARKDOWN: &[&str] = &[
    "md", "markdown", "mdown", "mdx", "mkd", "mkdn", "mkdown", "mdwn",
];

pub fn is_markdown(path: &Path) -> bool {
    MARKDOWN.contains(&extension(path).as_str())
}

pub fn is_text(path: &Path) -> bool {
    const TEXT: &[&str] = &[
        "txt",
        "log",
        "csv",
        "tsv",
        "html",
        "htm",
        "xhtml",
        "xml",
        "svg",
        "json",
        "jsonl",
        "jsonc",
        "yaml",
        "yml",
        "toml",
        "ini",
        "cfg",
        "conf",
        "properties",
        "sql",
        "css",
        "scss",
        "less",
        "js",
        "mjs",
        "cjs",
        "jsx",
        "ts",
        "tsx",
        "vue",
        "svelte",
        "rs",
        "py",
        "java",
        "go",
        "cs",
        "c",
        "h",
        "cpp",
        "hpp",
        "php",
        "rb",
        "lua",
        "ps1",
        "bat",
        "cmd",
        "sh",
        "tex",
        "rst",
        "org",
        "srt",
        "vtt",
    ];
    let ext = extension(path);
    MARKDOWN.contains(&ext.as_str()) || TEXT.contains(&ext.as_str())
}

fn unique_id() -> String {
    Ulid::new().to_string().to_ascii_lowercase()
}

/// Reject UNC and device paths before touching the file system.
pub(crate) fn local(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if let Some(Component::Prefix(p)) = path.components().next()
            && !matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        {
            return Err("仅支持本地磁盘文件".into());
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

/// Unlike Path::try_exists, this also sees dangling links without resolving them.
pub(crate) fn present(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("无法检查 {}，{e}", path.display())),
    }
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
    open_file(&source, false)
}

// Unlike explicitly chosen source files, asset paths must not be canonicalized
// through a junction. Their directory components are checked from the root.
pub(crate) fn open_managed(path: &Path) -> Result<File, String> {
    regular(path, false)?;
    open_file(path, true)
}

fn open_file(path: &Path, managed: bool) -> Result<File, String> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        opts.share_mode(FILE_SHARE_READ);
        if managed {
            opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
    }
    let file = opts
        .open(path)
        .map_err(|e| format!("无法读取 {}，{e}", path.display()))?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("仅支持单个普通文件".into());
    }
    Ok(file)
}

pub(crate) fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create_new(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Publish a fully flushed sibling without replacing an existing file or directory.
#[cfg(windows)]
pub(crate) fn move_new(source: &Path, dest: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Component, Prefix};
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    fn wide(path: &Path) -> io::Result<Vec<u16>> {
        let path = std::path::absolute(path)?;
        let mut out = Vec::new();
        match path.components().next() {
            Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)) => {
                // Preserve long local paths when the extra note ID exceeds MAX_PATH.
                out.extend(r"\\?\".encode_utf16());
            }
            Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::VerbatimDisk(_)) => {}
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "仅支持本地磁盘文件",
                ));
            }
        }
        out.extend(path.as_os_str().encode_wide());
        if out.contains(&0) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "路径含空字符"));
        }
        out.push(0);
        Ok(out)
    }
    let src = wide(source)?;
    let dst = wide(dest)?;
    // SAFETY: both UTF-16 buffers are NUL-terminated and live through the call.
    if unsafe { MoveFileExW(src.as_ptr(), dst.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn move_new(source: &Path, dest: &Path) -> io::Result<()> {
    if source.is_dir() {
        return fs::rename(source, dest);
    }
    fs::hard_link(source, dest)?;
    fs::remove_file(source)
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

#[cfg(test)]
mod tests;
