//! Explicit saves only. A reopened draft carries the digest of the original
//! bytes, not the digest of whatever happens to be on disk at restart.

use super::*;
use antheia_io::{Encoding, Eol};
use serde::{Deserialize, Serialize};

const MAX_TEXT: u64 = 32 << 20;
const CONFLICT: &str = "原文件已更改，未覆盖。请保留草稿并另存或比较两版。";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct External {
    pub path: PathBuf,
    digest: [u8; 32],
    encoding: String,
    bom: bool,
    eol: String,
}

impl External {
    fn encode(&self, text: &str) -> Result<Vec<u8>, String> {
        match self.encoding.as_str() {
            "UTF-8" => Ok(text.as_bytes().to_vec()),
            "UTF-8 (BOM)" => Ok([b"\xef\xbb\xbf".as_slice(), text.as_bytes()].concat()),
            "UTF-16 LE" | "UTF-16 BE" => {
                let little = self.encoding == "UTF-16 LE";
                let mut data = Vec::with_capacity(text.len() + 2);
                let mark = self.bom.then_some(0xfeff);
                for unit in mark.into_iter().chain(text.encode_utf16()) {
                    let bytes = if little {
                        unit.to_le_bytes()
                    } else {
                        unit.to_be_bytes()
                    };
                    data.extend_from_slice(&bytes);
                }
                Ok(data)
            }
            other => {
                let codec = encoding_rs::Encoding::for_label(other.as_bytes())
                    .ok_or("无法识别原文件编码，未覆盖")?;
                let (encoded, _, loss) = codec.encode(text);
                if loss || codec.decode_without_bom_handling(&encoded).0 != text {
                    return Err(format!("内容无法无损保存为 {other}，请另存为 UTF-8"));
                }
                Ok(encoded.into_owned())
            }
        }
    }
}

pub fn open_external(path: &Path) -> Result<(String, External), String> {
    if !is_text(path) {
        return Err("仅支持直接编辑 Markdown 或纯文本文件".into());
    }
    local(path)?;
    let canonical = fs::canonicalize(path).map_err(|e| format!("无法找到原文件，{e}"))?;
    let path = antheia_io::plain_path(&canonical);
    let file = open_source(&path)?;
    let mut bytes = Vec::new();
    file.take(MAX_TEXT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_TEXT {
        return Err("此版本仅支持直接编辑 32 MiB 以内的外部文件".into());
    }
    let (text, enc) = antheia_io::decode(&bytes);
    if enc == Encoding::Unknown || text.contains('\0') {
        return Err("文件可能是二进制或编码不明，未进入编辑模式".into());
    }
    let eol = if text.contains("\r\n") {
        "\r\n"
    } else if text.contains('\r') && !text.contains('\n') {
        "\r"
    } else {
        "\n"
    };
    let external = External {
        path,
        digest: Sha256::digest(&bytes).into(),
        encoding: enc.name().to_owned(),
        bom: bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]),
        eol: eol.to_owned(),
    };
    // The upstream decoder can substitute unknown bytes. Never permit a lossy
    // interpretation to become the basis of an in-place edit.
    let lossless = if enc == Encoding::Utf8 {
        text.as_bytes() == bytes
    } else {
        external.encode(&text)? == bytes
    };
    if !lossless {
        return Err("原编码无法无损还原，拒绝原位编辑".into());
    }
    drop(bytes);
    let text = if text.contains('\r') {
        Eol::normalize(&text)
    } else {
        text
    };
    Ok((text, external))
}

fn fingerprint(file: &mut File) -> io::Result<[u8; 32]> {
    let mut hasher = Sha256::new();
    io::copy(file, &mut hasher)?;
    Ok(hasher.finalize().into())
}

pub fn save_external(file: &mut External, text: &str) -> Result<(), String> {
    local(&file.path)?;
    if !is_text(&file.path) || !matches!(file.eol.as_str(), "\r" | "\n" | "\r\n") {
        return Err("无法验证原文件的路径和格式，已保留草稿".into());
    }
    let text = if file.eol == "\n" {
        std::borrow::Cow::Borrowed(text)
    } else {
        std::borrow::Cow::Owned(text.replace('\n', &file.eol))
    };
    let bytes = file.encode(&text)?;
    if bytes.len() as u64 > MAX_TEXT {
        return Err("编辑后的文件超过 32 MiB，已保留草稿，未覆盖原件".into());
    }
    let digest = Sha256::digest(&bytes).into();
    let path = &file.path;
    let tmp = path.with_file_name(format!(".{}.tmp", unique_id()));
    let mut output =
        File::create_new(&tmp).map_err(|e| format!("不能在原目录创建临时文件，{e}"))?;
    let saved = (|| -> Result<(), String> {
        output
            .write_all(&bytes)
            .and_then(|_| output.sync_all())
            .map_err(|e| e.to_string())?;
        drop(output);
        // Only replace the exact local file opened by the user. No fallback
        // to truncation, or to recreating a file deleted by another program.
        let actual = fs::canonicalize(path).map_err(|e| format!("原文件无法访问，未覆盖。{e}"))?;
        if antheia_io::plain_path(&actual) != *path {
            return Err(CONFLICT.into());
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ};
            options.share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE);
        }
        let mut old = options
            .open(path)
            .map_err(|e| format!("原文件正在使用或不可读，{e}"))?;
        if old
            .metadata()
            .map_err(|e| e.to_string())?
            .permissions()
            .readonly()
        {
            return Err("原文件只读，未覆盖".into());
        }
        if fingerprint(&mut old).map_err(|e| e.to_string())? != file.digest {
            return Err(CONFLICT.into());
        }
        replace_checked(path, &tmp, &file.digest)
    })();
    if saved.is_err() {
        let _ = fs::remove_file(tmp);
    } else {
        file.digest = digest;
    }
    saved
}

#[cfg(windows)]
fn replace_checked(path: &Path, tmp: &Path, expected: &[u8; 32]) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;
    let backup = path.with_file_name(format!(".{}.previous", unique_id()));
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let (dst, src, bak) = (wide(path), wide(tmp), wide(&backup));
    // SAFETY: Three distinct, NUL-terminated UTF-16 paths remain alive for
    // this synchronous call. No ACL or merge errors are ignored.
    let ok = unsafe {
        ReplaceFileW(
            dst.as_ptr(),
            src.as_ptr(),
            bak.as_ptr(),
            0,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if ok == 0 {
        let error = io::Error::last_os_error();
        return Err(if backup.exists() {
            format!("未能替换文件，先前版本保存在 {}，{error}", backup.display())
        } else {
            format!("未能替换文件，已保留草稿。{error}")
        });
    }
    // A second editor may itself rename a new file onto the path between
    // our digest check and ReplaceFileW. Preserve that version if so.
    let previous = File::open(&backup).and_then(|mut f| fingerprint(&mut f));
    if previous.as_ref().ok() != Some(expected) {
        return Err(format!(
            "保存时发现并发修改，已写入当前版本，另一版保留在 {}",
            backup.display()
        ));
    }
    fs::remove_file(&backup).map_err(|e| format!("已写入，旧副本保留在 {}，{e}", backup.display()))
}

#[cfg(not(windows))]
fn replace_checked(path: &Path, tmp: &Path, _: &[u8; 32]) -> Result<(), String> {
    fs::rename(tmp, path).map_err(|e| e.to_string())
}
