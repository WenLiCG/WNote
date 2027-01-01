use super::*;

// Only the interactive owner of a library may retire a damaged session.
// A sharing violation, unknown schema, or main database error is not corruption.
fn corrupt(path: &Path) -> bool {
    use rusqlite::{Connection, ErrorCode, OpenFlags};
    let probe =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).and_then(|db| {
            db.execute_batch("PRAGMA trusted_schema=OFF;")?;
            db.query_row("SELECT state FROM session WHERE slot=1", [], |_| Ok(()))
        });
    matches!(
        probe.err().and_then(|e| e.sqlite_error_code()),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

fn preserve(root: &Path) -> R<PathBuf> {
    let dir = root.join(format!("WNote-session-recovery-{}", ulid::Ulid::new()));
    let mut paths = Vec::new();
    for suffix in ["-shm", "-wal", "-journal", ""] {
        let name = format!("{DB}.session{suffix}");
        let path = root.join(&name);
        if suffix.is_empty() || files::present(&path)? {
            files::regular(&path, false)?;
            paths.push((path, dir.join(name)));
        }
    }
    fs::create_dir(&dir).map_err(|e| format!("无法创建会话恢复目录，{e}"))?;
    for (i, (src, dst)) in paths.iter().enumerate() {
        if let Err(e) = files::move_new(src, dst) {
            for (src, dst) in paths[..i].iter().rev() {
                files::move_new(dst, src).map_err(|err| {
                    format!(
                        "会话文件未能全部还原，请保留 {} 和原目录，{err}",
                        dir.display()
                    )
                })?;
            }
            let _ = fs::remove_dir(&dir);
            return Err(format!("保留损坏会话失败，{e}"));
        }
    }
    Ok(dir)
}

pub(super) fn open(path: &Path) -> R<(Store, Option<Session>, Option<PathBuf>)> {
    let root = path.parent().ok_or("无法确定笔记库目录")?;
    let state = root.join(format!("{DB}.session"));
    let result = Store::open_deferred(path).and_then(|db| Ok((db.session()?, db)));
    match result {
        Ok((None, db)) => return Ok((db, None, None)),
        Ok((Some(data), db)) => {
            if let Ok(session) = serde_json::from_str(&data) {
                return Ok((db, Some(session), None));
            }
        }
        Err(e) if !corrupt(&state) => return Err(e),
        Err(_) => {}
    }
    let dir = preserve(root)?;
    Ok((Store::open_deferred(path)?, None, Some(dir)))
}

impl Notebook {
    pub(super) fn rescue_copy(&self, folder: &Path) -> R<PathBuf> {
        files::local(folder)?;
        files::regular(folder, true)?;
        let dest = folder.join(format!("WNote-抢救副本-{}.md", ulid::Ulid::new()));
        files::write_new(&dest, self.editor.text().as_bytes())
            .map_err(|e| format!("导出当前正文失败，请换一个有可用空间的目录。{e}"))?;
        Ok(dest)
    }
}
