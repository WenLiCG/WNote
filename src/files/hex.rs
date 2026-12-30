//! Raw bytes only. The editor receives hex pairs without an address column.
//! Opening a page never scans bytes belonging to another page.

use super::*;
use serde::{Deserialize, Serialize};
use std::io::{Seek, SeekFrom};

pub(super) const PAGE_BYTES: u64 = 4096;

pub(super) fn pages(size: u64) -> u64 {
    size.div_ceil(PAGE_BYTES).max(1)
}

fn range(size: u64, page: u64) -> Result<(u64, usize), String> {
    if page >= pages(size) {
        return Err("此页超出文件范围，请重新打开文件".into());
    }
    let offset = page * PAGE_BYTES;
    Ok((offset, (size - offset).min(PAGE_BYTES) as usize))
}

/// Metadata complements the digest of the page being edited. No full-file
/// fingerprint is needed to open or advance a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Page {
    pub number: u64,
    pub stamp: Stamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Stamp {
    volume: u32,
    index: u64,
    written: u64,
    changed: Option<i64>,
}

impl Stamp {
    pub fn capture(file: &File) -> Result<Self, String> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO, FileBasicInfo, GetFileInformationByHandle,
            GetFileInformationByHandleEx,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: file owns the handle throughout the call and info is writable.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(format!("无法获取文件标识，{}", io::Error::last_os_error()));
        }
        // NTFS also records metadata changes when a writer resets the mtime.
        // Not all removable volumes provide this additional timestamp.
        let mut basic = FILE_BASIC_INFO::default();
        // SAFETY: FileBasicInfo, the output structure and its size agree.
        let has_basic = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileBasicInfo,
                (&raw mut basic).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            )
        };
        let time = info.ftLastWriteTime;
        Ok(Self {
            volume: info.dwVolumeSerialNumber,
            index: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
            written: (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime),
            changed: (has_basic != 0).then_some(basic.ChangeTime),
        })
    }
}

pub(super) fn read(file: &mut File, size: u64, page: u64) -> Result<Vec<u8>, String> {
    let (offset, count) = range(size, page)?;
    let mut bytes = vec![0; count];
    file.seek(SeekFrom::Start(offset))
        .and_then(|_| file.read_exact(&mut bytes))
        .map_err(|e| format!("无法读取当前页，{e}"))?;
    Ok(bytes)
}

pub(super) fn format(bytes: &[u8]) -> String {
    const HEX: &[u8] = b"0123456789ABCDEF";
    let mut text = String::with_capacity(bytes.len() * 4);
    for (i, &byte) in bytes.iter().enumerate() {
        if i != 0 {
            text.push_str(match i % 16 {
                0 => "\n",
                8 => "  ",
                _ => " ",
            });
        }
        text.push(HEX[(byte >> 4) as usize] as char);
        text.push(HEX[(byte & 15) as usize] as char);
    }
    text
}

pub(super) fn parse(text: &str, size: u64, page: u64) -> Result<Vec<u8>, String> {
    let (_, count) = range(size, page)?;
    let mut bytes = Vec::with_capacity(count);
    let mut high = None;
    for (i, b) in text.bytes().enumerate() {
        if high.is_none() && b.is_ascii_whitespace() {
            continue;
        }
        let Some(digit) = (b as char).to_digit(16) else {
            return Err(format!(
                "第 {} 个字符处无效，请按两位十六进制填写每个字节",
                i + 1
            ));
        };
        if let Some(upper) = high.take() {
            if bytes.len() == count {
                return Err(format!("当前页只能包含 {count} 个字节，不能插入字节"));
            }
            bytes.push(upper | digit as u8);
        } else {
            high = Some((digit as u8) << 4);
        }
    }
    if high.is_some() {
        return Err("末尾字节缺少一位十六进制数字".into());
    }
    if bytes.len() != count {
        return Err(format!(
            "当前页应有 {count} 个字节，实际为 {} 个",
            bytes.len()
        ));
    }
    Ok(bytes)
}

/// Only a save needs to stream the whole file. Hash the original in the same
/// pass so that the backup left by ReplaceFileW can be checked before removal.
pub(super) fn copy_patched(
    source: &mut File,
    output: &mut File,
    size: u64,
    page: u64,
    bytes: &[u8],
) -> Result<[u8; 32], String> {
    let (offset, count) = range(size, page)?;
    if bytes.len() != count {
        return Err("页面长度不匹配".into());
    }
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 32 * PAGE_BYTES as usize];
    source.rewind().map_err(|e| e.to_string())?;
    let mut start = 0;
    while start < size {
        // Each block begins at a page boundary, including the last short block.
        let n = (size - start).min(buffer.len() as u64) as usize;
        let block = &mut buffer[..n];
        source.read_exact(block).map_err(|e| e.to_string())?;
        hash.update(&*block);
        let end = start + n as u64;
        if (start..end).contains(&offset) {
            let from = (offset - start) as usize;
            block[from..from + count].copy_from_slice(bytes);
        }
        output.write_all(block).map_err(|e| e.to_string())?;
        start = end;
    }
    Ok(hash.finalize().into())
}
