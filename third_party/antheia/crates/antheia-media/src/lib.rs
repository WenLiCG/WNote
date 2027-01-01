//! Modified by QiNote 2026-12-30. No URL fetching, SVG or shell handlers.

// Modified by WNote 2027-01-01. Keep the crop encoder optional.
#[cfg(feature = "image-crop")]
pub mod crop;
mod decode;
pub use decode::{Decoded, decode_bytes};
use std::fs::{self, File, OpenOptions};
use std::io::BufReader;
use std::path::{Component, Path};

pub const MAX_SIDE: u32 = 2048;
const MAX_FILE: u64 = 32 << 20;

#[cfg(windows)]
fn check_drive(dir: &Path) -> Result<(), String> {
    use std::path::Prefix;
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows_sys::Win32::System::WindowsProgramming::{
        DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE,
    };
    let drive = match dir.components().next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter,
            _ => return Err("仅支持本地磁盘".into()),
        },
        _ => return Err("无效文档目录".into()),
    };
    let root = [u16::from(drive), b':' as u16, b'\\' as u16, 0];
    // SAFETY: root is a terminated UTF-16 drive root, valid for this call.
    match unsafe { GetDriveTypeW(root.as_ptr()) } {
        DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK => Ok(()),
        _ => Err("不自动加载网络驱动器中的图片".into()),
    }
}

/// The user-selected document directory is the boundary. Check descendants
/// in order before opening the file, so a junction cannot point at a share.
fn local_file(dir: &Path, path: &Path) -> Result<File, String> {
    if !dir.is_absolute() {
        return Err("需要文档的完整路径".into());
    }
    #[cfg(windows)]
    check_drive(dir)?;
    let relative = path.strip_prefix(dir).map_err(|_| "图片位于文档目录外")?;
    let mut current = dir.to_owned();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err("图片路径无效".into());
        };
        if name.to_string_lossy().contains(':') {
            return Err("不允许附加数据流".into());
        }
        current.push(name);
        let meta = fs::symlink_metadata(&current).map_err(|e| e.to_string())?;
        if meta.file_type().is_symlink() {
            return Err("不跟随符号链接".into());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT,
            };
            if meta.file_attributes() & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_OFFLINE) != 0
            {
                return Err("不加载重解析点或未离线保存的图片".into());
            }
        }
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ);
    }
    let file = options.open(&current).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Err("仅预览 32 MiB 内的本地图片".into());
    }
    Ok(file)
}

pub fn load(dir: &Path, path: &Path, side: u32) -> Result<Decoded, String> {
    decode::read(BufReader::new(local_file(dir, path)?), side)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_escaped_paths_before_loading() {
        let root = std::env::temp_dir().join("qinote-media");
        assert!(local_file(&root, &root.join("../a.png")).is_err());
        assert!(local_file(&root, &root.with_file_name("other.png")).is_err());
        assert!(local_file(Path::new("."), Path::new("a.png")).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn rejects_network_and_device_drives() {
        for root in [r"\\server\test", r"\\?\UNC\server\test", r"\\.\PIPE"] {
            assert!(check_drive(Path::new(root)).is_err());
        }
    }
}
