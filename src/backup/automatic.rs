//! Only the scheduler owns these copies. A manual backup never gets a record.
use super::*;
use crate::library;
use sha2::{Digest, Sha256};
use std::path::PathBuf;

type R<T> = Result<T, String>;
const DB: &str = "library.sqlite";
const MARKER: &str = ".wnote-automatic";

// Reserve room for the live WAL, drafts and Windows even during a large copy.
fn require_space(path: &Path, bytes: u64) -> R<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide = path
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    let mut free = 0;
    // SAFETY: The local directory string and the output buffer outlive this call.
    if unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(format!(
            "无法检查自动备份磁盘空间（{}）",
            io::Error::last_os_error()
        ));
    }
    if free < bytes.saturating_add(256 * 1024 * 1024) {
        return Err("自动备份空间不足，需为笔记库另留 256 MB。".into());
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn impossible_estimate_is_rejected_without_filling_the_disk() {
    assert!(
        require_space(&std::env::temp_dir(), u64::MAX)
            .unwrap_err()
            .contains("空间不足")
    );
}

fn size(path: &Path) -> R<u64> {
    files::regular(path, false)?;
    fs::metadata(path)
        .map(|m| m.len())
        .map_err(|e| e.to_string())
}

// Include every file and even empty directories in the ownership check.
// Opening a copy as a library creates a session or lock, protecting it from rotation.
type Contents = BTreeMap<PathBuf, String>;
fn contents(root: &Path) -> R<Contents> {
    let mut entries = Contents::new();
    let mut dirs = vec![PathBuf::new()];
    while let Some(dir) = dirs.pop() {
        let path = root.join(&dir);
        files::regular(&path, true)?;
        for child in fs::read_dir(path).map_err(|e| e.to_string())? {
            let child = child.map_err(|e| e.to_string())?;
            let rel = dir.join(child.file_name());
            if child.file_type().map_err(|e| e.to_string())?.is_dir() {
                dirs.push(rel.clone());
                entries.insert(rel, String::new());
            } else {
                entries.insert(rel, checksum(&child.path())?);
            }
        }
    }
    Ok(entries)
}

fn seal(entries: &Contents) -> String {
    let mut hash = Sha256::new();
    for (name, digest) in entries {
        hash.update(name.as_os_str().as_encoded_bytes());
        hash.update([0]);
        hash.update(digest);
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}

pub(super) fn fingerprint(path: &Path) -> R<String> {
    Ok(seal(&contents(path)?))
}

/// Compare the stable SQLite snapshot (including drafts and trash), ordinary
/// Markdown, managed assets and linked resources before rewriting any large files.
fn sources(root: &Path, db: &Path) -> R<BTreeSet<PathBuf>> {
    let mut paths = BTreeSet::new();
    for child in fs::read_dir(root).map_err(|e| e.to_string())? {
        let child = child.map_err(|e| e.to_string())?;
        let name = PathBuf::from(child.file_name());
        if name
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("md"))
            && !name.to_string_lossy().starts_with(['.', '~'])
            && !child.file_type().map_err(|e| e.to_string())?.is_dir()
        {
            paths.insert(name);
        }
    }
    visit_assets(root, None, &mut |_, key, directory| {
        if !directory {
            paths.insert(Path::new("assets").join(key));
        }
        Ok(())
    })?;
    let snapshot = Store::open_reader(db)?;
    paths.extend(library::linked_sources(&snapshot, root)?.map(|(rel, _)| rel));
    Ok(paths)
}

fn unchanged(old: &Contents, paths: &BTreeSet<PathBuf>, root: &Path, db: &Path) -> R<bool> {
    if old.get(Path::new(DB)) != Some(&checksum(db)?) {
        return Ok(false);
    }
    let files = old.iter().filter(|(name, digest)| {
        !digest.is_empty()
            && !matches!(
                name.to_str(),
                Some(
                    DB | MARKER
                        | "library.sqlite-wal"
                        | "library.sqlite-shm"
                        | "documents.json"
                        | "manifest.json"
                )
            )
    });
    if files.count() != paths.len() {
        return Ok(false);
    }
    for path in paths {
        if old.get(path) != Some(&checksum(&root.join(path))?) {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn create(
    root: &Path,
    dest: &Path,
    previous: Option<(&Path, &str)>,
) -> R<Option<String>> {
    publish(root, dest, |temp| {
        let source = root.join(DB);
        let wal = root.join("library.sqlite-wal");
        let pending = if files::present(&wal)? {
            size(&wal)?
        } else {
            0
        };
        require_space(temp, size(&source)?.saturating_add(pending))?;
        // A reader never changes the live index. If an external edit hasn't been
        // indexed yet, the existing snapshot checks reject it and we retry later.
        let store = Store::open_reader(&source)?;
        let db = temp.join(DB);
        store.backup(&db)?;
        let paths = sources(root, &db)?;
        let old = previous.and_then(|(path, expected)| {
            contents(path)
                .ok()
                .filter(|entries| seal(entries) == expected)
        });
        if let Some(old) = &old
            && unchanged(old, &paths, root, &db)?
        {
            return Ok(Prepared::Unchanged);
        }
        let mut bytes = size(&db)?; // Also budget for recoverable missing bodies.
        for path in paths {
            bytes = bytes
                .saturating_add(size(&root.join(path))?)
                .saturating_add(4096);
        }
        require_space(temp, bytes)?;
        let missing = snapshot(&store, root, temp)?;
        if missing > 0 {
            return Ok(Prepared::Incomplete(missing));
        }
        // Recovery copies under missing/ have no live source for the quick check.
        if let Some(old) = old
            && old.get(Path::new("manifest.json")) == Some(&checksum(&temp.join("manifest.json"))?)
        {
            return Ok(Prepared::Unchanged);
        }
        let name = dest.file_name().ok_or("缺少备份目录名")?;
        let mut file = File::create_new(temp.join(MARKER)).map_err(|e| e.to_string())?;
        file.write_all(name.as_encoded_bytes())
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
        drop(file);
        Ok(Prepared::Complete(fingerprint(temp)?))
    })
}

pub(crate) fn retire(path: &Path, expected: &str) -> R<()> {
    if !files::present(path)? {
        return Ok(());
    }
    files::regular(path, true)?;
    let name = path.file_name().ok_or("缺少备份目录名")?;
    let entries = contents(path)?;
    if entries.get(Path::new(MARKER))
        != Some(&format!("{:x}", Sha256::digest(name.as_encoded_bytes())))
        || seal(&entries) != expected
    {
        return Err("旧自动备份已有其他内容，已保留该目录。".into());
    }
    // Remove only inventoried paths. Files added meanwhile must survive.
    for (name, digest) in entries.into_iter().rev() {
        let entry = path.join(name);
        if digest.is_empty() {
            fs::remove_dir(entry)
        } else {
            fs::remove_file(entry)
        }
        .map_err(|e| e.to_string())?;
    }
    fs::remove_dir(path).map_err(|e| e.to_string())
}
