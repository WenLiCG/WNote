//! Explicit saves only. A reopened draft carries the digest of the original
//! bytes, not the digest of whatever happens to be on disk at restart.

use super::*;
use antheia_io::{Encoding, Eol};
use serde::{Deserialize, Serialize};

const MAX_TEXT: u64 = 32 << 20;
const PREVIEW: u64 = 64 << 10;
const CONFLICT: &str = "原文件已更改，未覆盖。请保留草稿并另存或比较两版。";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct External {
    pub path: PathBuf,
    // Full bytes for a text document, current page bytes for a hex document.
    digest: [u8; 32],
    encoding: String,
    bom: bool,
    eol: String,
    #[serde(default)]
    hex: Option<hex::Page>,
    #[serde(default)]
    preview: bool,
    #[serde(default)]
    read_only: bool,
    #[serde(default)]
    size: u64,
}

impl External {
    pub const HEX_PAGE_BYTES: u64 = hex::PAGE_BYTES;

    pub fn is_hex(&self) -> bool {
        self.hex.is_some()
    }

    pub fn is_preview(&self) -> bool {
        self.preview
    }

    pub fn is_read_only(&self) -> bool {
        self.preview || self.read_only
    }

    pub fn page(&self) -> u64 {
        self.hex.map_or(0, |page| page.number)
    }

    pub fn pages(&self) -> u64 {
        if self.is_hex() {
            hex::pages(self.size)
        } else {
            1
        }
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn encoding(&self) -> &str {
        &self.encoding
    }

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

    fn check_page(&self, current: &mut File) -> Result<(), String> {
        if current.metadata().map_err(|e| e.to_string())?.len() != self.size
            || Some(hex::Stamp::capture(current)?) != self.hex.map(|page| page.stamp)
        {
            return Err(CONFLICT.into());
        }
        let original = hex::read(current, self.size, self.page())?;
        if <[u8; 32]>::from(Sha256::digest(original)) != self.digest {
            return Err(CONFLICT.into());
        }
        Ok(())
    }

    fn edited_bytes(&self, text: &str) -> Result<Vec<u8>, String> {
        if self.is_hex() {
            return hex::parse(text, self.size, self.page());
        }
        if !matches!(self.eol.as_str(), "\r" | "\n" | "\r\n") || text.contains('\0') {
            return Err("无法验证文本格式，已保留草稿".into());
        }
        let text = if self.eol == "\n" {
            std::borrow::Cow::Borrowed(text)
        } else {
            std::borrow::Cow::Owned(text.replace('\n', &self.eol))
        };
        let bytes = self.encode(&text)?;
        if bytes.len() as u64 > MAX_TEXT {
            return Err("编辑后的文件超过 32 MiB，已保留草稿，未覆盖原件".into());
        }
        Ok(bytes)
    }

    /// A separate copy must include the untouched pages from exactly the
    /// document this edit belongs to. Never overwrite an existing destination.
    pub fn copy_edited_hex(&self, text: &str, dest: &Path) -> Result<(), String> {
        if !self.is_hex() || self.preview {
            return Err("当前不是十六进制页面".into());
        }
        self.write_new(dest, &self.edited_bytes(text)?).map(|_| ())
    }

    fn write_new(&self, dest: &Path, data: &[u8]) -> Result<[u8; 32], String> {
        local(dest)?;
        let parent = dest
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        local(&fs::canonicalize(parent).map_err(|e| format!("无法访问保存目录，{e}"))?)?;
        // The handle denies writes and renames through the final sync. This
        // protects both the staged in-place replacement and an independent copy.
        let mut source = self.hex.map(|_| open_source(&self.path)).transpose()?;
        if let Some(input) = &mut source {
            self.check_page(input)?;
        }
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.share_mode(0);
        }
        let mut output = opts
            .open(dest)
            .map_err(|e| format!("无法创建新文件，{e}"))?;
        let result = (|| {
            let original = if let Some(input) = &mut source {
                hex::copy_patched(input, &mut output, self.size, self.page(), data)?
            } else {
                output.write_all(data).map_err(|e| e.to_string())?;
                self.digest
            };
            output.sync_all().map_err(|e| e.to_string())?;
            if let Some(input) = &mut source {
                self.check_page(input)?;
            }
            Ok(original)
        })();
        drop(output);
        if result.is_err() {
            let _ = fs::remove_file(dest);
        }
        result
    }
}

fn source(path: &Path) -> Result<(PathBuf, File, fs::Metadata), String> {
    local(path)?;
    let canonical = fs::canonicalize(path).map_err(|e| format!("无法找到原文件，{e}"))?;
    let path = antheia_io::plain_path(&canonical);
    let file = open_source(&path)?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    Ok((path, file, meta))
}

pub fn open_hex(path: &Path, page: u64) -> Result<(String, External), String> {
    let (path, mut file, meta) = source(path)?;
    let bytes = hex::read(&mut file, meta.len(), page)?;
    let external = External {
        path,
        digest: Sha256::digest(&bytes).into(),
        encoding: "HEX".into(),
        bom: false,
        eol: String::new(),
        hex: Some(hex::Page {
            number: page,
            stamp: hex::Stamp::capture(&file)?,
        }),
        preview: false,
        read_only: meta.permissions().readonly(),
        size: meta.len(),
    };
    Ok((hex::format(&bytes), external))
}

fn sample(file: &mut File, size: u64, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = vec![0; size.min(limit) as usize];
    file.read_exact(&mut bytes).map_err(|e| e.to_string())?;
    if size > limit {
        // Discard a split Unicode character only at an artificial sample
        // boundary. A truncated file at real EOF must fail strict decoding.
        let end = bytes.len();
        if let [first, second, .., a, b] = bytes.as_slice()
            && matches!((*first, *second), (0xff, 0xfe) | (0xfe, 0xff))
        {
            let high = if *first == 0xff { *b } else { *a };
            if (0xd8..=0xdb).contains(&high) {
                bytes.truncate(end - 2);
            }
        } else if let Err(e) = std::str::from_utf8(&bytes)
            && e.error_len().is_none()
        {
            bytes.truncate(e.valid_up_to());
        }
    }
    Ok(bytes)
}

fn control(c: char) -> bool {
    c.is_control() && !matches!(c, '\t' | '\r' | '\n')
}

/// Sniff only the first page. This chooses a view, never permission to write.
pub fn suggest_text(path: &Path) -> bool {
    let Ok((_, mut file, meta)) = source(path) else {
        return false;
    };
    let Ok(bytes) = sample(&mut file, meta.len(), hex::PAGE_BYTES) else {
        return false;
    };
    let (text, enc) = antheia_io::decode(&bytes);
    let bom = bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]);
    !text.contains(control)
        && !text.contains('\u{fffd}')
        && (is_text(path) || bom || matches!(enc, Encoding::Utf8 | Encoding::Utf8Bom))
}

pub fn open_external(path: &Path) -> Result<(String, External), String> {
    open_text(path, false)
}

/// The preview deliberately permits decoding errors. Never use its text as
/// the source of an in-place save, even if the user restores an old session.
pub fn open_text_view(path: &Path) -> Result<(String, External), String> {
    open_text(path, true)
}

fn open_text(path: &Path, preview: bool) -> Result<(String, External), String> {
    let (path, mut file, meta) = source(path)?;
    if !preview && meta.len() > MAX_TEXT {
        return Err("超过 32 MiB，请使用只读文本预览或十六进制分页编辑".into());
    }
    let bytes = sample(
        &mut file,
        meta.len(),
        if preview { PREVIEW } else { MAX_TEXT },
    )?;
    let (mut text, enc) = antheia_io::decode(&bytes);
    if preview {
        text = text.replace(control, "\u{fffd}");
    } else if enc == Encoding::Unknown || text.contains('\0') {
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
        hex: None,
        preview,
        read_only: meta.permissions().readonly(),
        size: meta.len(),
    };
    // The upstream decoder can substitute unknown bytes. Never permit a lossy
    // interpretation to become the basis of an in-place edit.
    if !preview {
        let lossless = if enc == Encoding::Utf8 {
            text.as_bytes() == bytes
        } else {
            external.encode(&text)? == bytes
        };
        if !lossless {
            return Err("原编码无法无损还原，拒绝原位编辑".into());
        }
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

// Deny ordinary writers until replacement completes. ReplaceFileW itself
// requires delete sharing, so also verify the identity at the path at commit.
fn lock_for_replace(path: &Path) -> Result<File, String> {
    let actual = fs::canonicalize(path).map_err(|e| format!("原文件无法访问，未覆盖。{e}"))?;
    local(&actual)?;
    if antheia_io::plain_path(&actual) != path {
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
    let old = options
        .open(path)
        .map_err(|e| format!("原文件正在使用或不可读，{e}"))?;
    let meta = old.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.permissions().readonly() {
        return Err("原文件只读或类型已改变，未覆盖".into());
    }
    Ok(old)
}

fn commit(
    file: &External,
    tmp: &Path,
    stamp: hex::Stamp,
    expected: &[u8; 32],
) -> Result<(), String> {
    let mut current = lock_for_replace(&file.path)?;
    if hex::Stamp::capture(&current)? != stamp {
        return Err(CONFLICT.into());
    }
    if file.is_hex() {
        file.check_page(&mut current)?;
    }
    replace_checked(&file.path, tmp, expected)
}

pub fn save_external(file: &mut External, text: &str) -> Result<(), String> {
    local(&file.path)?;
    if file.is_read_only() {
        return Err("当前为只读模式，未覆盖原文件".into());
    }
    let bytes = file.edited_bytes(text)?;
    let digest = Sha256::digest(&bytes).into();
    let path = &file.path;
    let mut guard = lock_for_replace(path)?;
    let stamp = hex::Stamp::capture(&guard)?;
    if let Some(page) = file.hex {
        if page.stamp != stamp {
            return Err(CONFLICT.into());
        }
    } else if fingerprint(&mut guard).map_err(|e| e.to_string())? != file.digest {
        return Err(CONFLICT.into());
    }
    let tmp = path.with_file_name(format!(".{}.tmp", unique_id()));
    let expected = file.write_new(&tmp, &bytes)?;
    let saved = commit(file, &tmp, stamp, &expected);
    drop(guard);
    if let Err(e) = saved {
        let _ = fs::remove_file(tmp);
        return Err(e);
    }
    if file.is_hex() {
        // ReplaceFileW can change the file ID. Bind subsequent saves to
        // the replacement only after verifying what landed at this path.
        let (_, next) = open_hex(path, file.page())?;
        if next.size != file.size || next.digest != digest {
            return Err("写入后文件再次变化，请重新打开核对".into());
        }
        *file = next;
    } else {
        file.size = bytes.len() as u64;
        file.digest = digest;
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn replace_checked(path: &Path, tmp: &Path, expected: &[u8; 32]) -> Result<(), String> {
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
pub(crate) fn replace_checked(path: &Path, tmp: &Path, _: &[u8; 32]) -> Result<(), String> {
    fs::rename(tmp, path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, SeekFrom};

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("qinote-external-{}", unique_id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn hex_patch_round_trip_updates_only_the_selected_page() {
        let dir = Temp::new();
        let path = dir.0.join("仪表记录.bin");
        let copy = dir.0.join("副本");
        let block = External::HEX_PAGE_BYTES as usize;
        let mut expected: Vec<u8> = (0..35 * block + 17).map(|i| i as u8).collect();
        fs::write(&path, &expected).unwrap();
        let (mut body, state) = open_hex(&path, 33).unwrap();
        assert_eq!((state.page(), state.pages()), (33, 36));
        assert_eq!(body.lines().count(), 256);
        assert!(body.starts_with("00 01 02 03 04 05 06 07  08 09 0A 0B 0C 0D 0E 0F\n10"));
        let mut restored: External =
            serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        body.replace_range(..2, "fa");
        body.replace_range(body.len() - 2.., "31");
        restored.copy_edited_hex(&body, &copy).unwrap();
        assert_eq!(fs::read(&path).unwrap(), expected);
        expected[33 * block] = 0xfa;
        expected[34 * block - 1] = 0x31;
        assert_eq!(fs::read(&copy).unwrap(), expected);
        save_external(&mut restored, &body).unwrap();
        assert_eq!(fs::read(&path).unwrap(), expected);
        body.replace_range(..2, "be");
        save_external(&mut restored, &body).unwrap();
        expected[33 * block] = 0xbe;
        assert_eq!(fs::read(&path).unwrap(), expected);
        let (tail, mut last) = open_hex(&path, 35).unwrap();
        assert!(tail.ends_with("0F\n10"));
        save_external(&mut last, &"ff".repeat(17)).unwrap();
        expected[35 * block..].fill(0xff);
        assert_eq!(fs::read(&path).unwrap(), expected);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
    }

    #[test]
    fn hex_rejects_invalid_edits_bad_offsets_and_colliding_copies() {
        let dir = Temp::new();
        let path = dir.0.join("raw");
        fs::write(&path, []).unwrap();
        let (empty, mut state) = open_hex(&path, 0).unwrap();
        assert!(empty.is_empty());
        assert_eq!(state.pages(), 1);
        assert!(save_external(&mut state, "01").is_err());
        assert!(open_hex(&path, 1).is_err());
        assert!(open_hex(&path, u64::MAX).is_err());
        fs::write(&path, [0, 1]).unwrap();
        let (_, mut state) = open_hex(&path, 0).unwrap();
        for invalid in ["", "12", "fe c", "12 ３4", "0x00 01", "12 3 4", "aa bb cc"] {
            assert!(save_external(&mut state, invalid).is_err());
        }
        assert!(state.copy_edited_hex("fe dc", &path).is_err());
        assert_eq!(fs::read(&path).unwrap(), [0, 1]);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    fn stale_hex_drafts_cannot_replace_or_collect_newer_content() {
        let dir = Temp::new();
        let path = dir.0.join("payload");
        let copy = dir.0.join("copy");
        let original = vec![0; 4098];
        fs::write(&path, &original).unwrap();
        let (_, mut stale) = open_hex(&path, 1).unwrap();
        let mut changed = original.clone();
        changed[4096] = 0x80;
        fs::write(&path, &changed).unwrap();
        assert!(save_external(&mut stale, "00 10").is_err());
        assert!(stale.copy_edited_hex("00 10", &copy).is_err());
        assert!(!copy.exists());
        assert_eq!(fs::read(&path).unwrap(), changed);

        // A different file can have the same size and the exact same last page.
        let (_, mut stale) = open_hex(&path, 1).unwrap();
        fs::rename(&path, dir.0.join("previous")).unwrap();
        changed[0] = 0x81;
        fs::write(&path, &changed).unwrap();
        assert!(save_external(&mut stale, "00 10").is_err());
        assert!(stale.copy_edited_hex("00 10", &copy).is_err());
        let (_, mut current) = open_hex(&path, 1).unwrap();
        let writer = OpenOptions::new().write(true).open(&path).unwrap();
        assert!(save_external(&mut current, "00 10").is_err());
        drop(writer);
        assert_eq!(fs::read(&path).unwrap(), changed);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
    }

    #[test]
    fn refuses_a_path_swap_after_the_full_copy_was_synced() {
        let dir = Temp::new();
        let path = dir.0.join("disk");
        let tmp = dir.0.join("tmp");
        let old = dir.0.join("first");
        let mut bytes = vec![0; 4097];
        fs::write(&path, &bytes).unwrap();
        let (_, state) = open_hex(&path, 1).unwrap();
        let stamp = state.hex.unwrap().stamp;
        let digest = state.write_new(&tmp, &[1]).unwrap();
        // Simulate a competing rename exactly between staging and replacement.
        fs::rename(&path, &old).unwrap();
        bytes[0] = 9;
        fs::write(&path, &bytes).unwrap();
        assert!(commit(&state, &tmp, stamp, &digest).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(fs::read(&old).unwrap(), vec![0; 4097]);
        assert_eq!(fs::read(&tmp).unwrap()[4096], 1);
    }

    #[test]
    fn respects_read_only_even_if_permissions_change_after_open() {
        let dir = Temp::new();
        let path = dir.0.join("权限.txt");
        fs::write(&path, b"ab").unwrap();
        let (_, mut text) = open_external(&path).unwrap();
        let (_, mut hex) = open_hex(&path, 0).unwrap();
        let original = fs::metadata(&path).unwrap().permissions();
        let mut locked = original.clone();
        locked.set_readonly(true);
        fs::set_permissions(&path, locked).unwrap();
        let mut reopened = open_hex(&path, 0).unwrap().1;
        let text_result = save_external(&mut text, "cd");
        let hex_result = save_external(&mut hex, "63 64");
        let reopened_result = save_external(&mut reopened, "63 64");
        fs::set_permissions(&path, original).unwrap();
        assert!(text_result.is_err() && hex_result.is_err() && reopened_result.is_err());
        assert!(reopened.is_read_only());
        assert_eq!(fs::read(path).unwrap(), b"ab");
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    fn split_unicode_at_the_sniff_boundary_does_not_mark_text_as_binary() {
        let dir = Temp::new();
        let path = dir.0.join("表格.中文");
        let limit = hex::PAGE_BYTES as usize;
        for word in ["中", "🖋"] {
            for cut in 1..word.len() {
                let body = "A".repeat(limit - cut) + word;
                fs::write(&path, &body).unwrap();
                assert!(suggest_text(&path));
                assert_eq!(open_external(&path).unwrap().0, body);
            }
        }
        let wide = "\u{feff}".to_owned() + &"A".repeat(limit / 2 - 2) + "🖋";
        fs::write(
            &path,
            wide.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert!(suggest_text(&path));
        fs::write(&path, b"\xef\xbb\xbf\xe4\xb8").unwrap();
        assert!(open_external(&path).is_err());
    }

    #[test]
    fn previews_are_bounded_and_never_writable_even_after_recovery() {
        let dir = Temp::new();
        let path = dir.0.join("raw.txt");
        fs::write(&path, b"\xef\xbb\xbf\xff\0").unwrap();
        assert!(!suggest_text(&path));
        assert!(open_external(&path).is_err());
        let (preview, state) = open_text_view(&path).unwrap();
        assert!(!preview.contains('\0'));
        let mut restored: External =
            serde_json::from_value(serde_json::to_value(state).unwrap()).unwrap();
        assert!(restored.is_preview() && restored.is_read_only());
        assert!(save_external(&mut restored, "edited").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"\xef\xbb\xbf\xff\0");

        let mut big = File::create(&path).unwrap();
        big.write_all(&vec![b'A'; PREVIEW as usize - 1]).unwrap();
        big.write_all("中".as_bytes()).unwrap();
        big.seek(SeekFrom::Start(MAX_TEXT)).unwrap();
        big.write_all(&[0, 0xef, 1]).unwrap();
        drop(big);
        assert!(open_external(&path).is_err());
        let (preview, info) = open_text_view(&path).unwrap();
        assert_eq!(preview, "A".repeat(PREVIEW as usize - 1));
        assert_eq!(info.size(), MAX_TEXT + 3);
        let last = MAX_TEXT / External::HEX_PAGE_BYTES;
        assert_eq!(open_hex(&path, last).unwrap().0, "00 EF 01");
    }

    #[test]
    fn text_without_a_recognized_extension_accepts_legacy_session_fields() {
        let dir = Temp::new();
        let path = dir.0.join("本地配置.custom");
        fs::write(&path, "版本\r\n1").unwrap();
        assert!(suggest_text(&path));
        let (body, state) = open_external(&path).unwrap();
        assert_eq!(body, "版本\n1");
        let mut old = serde_json::to_value(state).unwrap();
        for key in ["hex", "preview", "read_only", "size"] {
            old.as_object_mut().unwrap().remove(key);
        }
        let mut restored: External = serde_json::from_value(old).unwrap();
        assert!(!restored.is_hex());
        assert_eq!(restored.encoding(), "UTF-8");
        save_external(&mut restored, "版本\n2").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "版本\r\n2");
    }
}
