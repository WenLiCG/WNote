//! Publish a new directory only after the SQLite snapshot and its attachments verify.
//! Open a copy of that directory with --library to restore, never replace the live library.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use crate::{files, store::Store};

pub fn backup(store: &Store, root: &Path, dest: &Path) -> Result<(), String> {
    files::local(root)?;
    files::local(dest)?;
    if dest.file_name().is_none() || dest.try_exists().map_err(|e| e.to_string())? {
        return Err("请选择新的备份目录，不能覆盖已有文件或备份".into());
    }
    let temp = dest.with_file_name(format!(".qinote-{}.partial", ulid::Ulid::new()));
    fs::create_dir(&temp).map_err(|e| format!("无法创建临时备份目录（{e}）"))?;
    let result = snapshot(store, root, &temp)
        .and_then(|_| fs::rename(&temp, dest).map_err(|e| format!("无法完成备份（{e}）")));
    if let Err(reason) = result {
        if let Err(e) = fs::remove_dir_all(&temp) {
            return Err(format!(
                "{reason}。未能清理临时备份 {}（{e}）",
                temp.display()
            ));
        }
        return Err(reason);
    }
    Ok(())
}

fn checksum(path: &Path) -> Result<String, String> {
    files::transfer(files::open_source(path)?, io::sink()).map_err(|e| e.to_string())
}

fn snapshot(store: &Store, root: &Path, temp: &Path) -> Result<(), String> {
    let db = temp.join("library.sqlite");
    store.backup(&db)?;
    let mut references = BTreeSet::new();
    Store::open_reader(&db)?.visit_bodies(|body| files::links(body, &mut references))?;

    // Attachments are published before their links. Preserve unlinked files too, but never
    // copy through reparse points, reach outside the library, or include session contents.
    let source = root.join("assets");
    let target = temp.join("assets");
    fs::create_dir(&target).map_err(|e| e.to_string())?;
    let mut hashes = BTreeMap::new();
    if source.try_exists().map_err(|e| e.to_string())? {
        files::regular(&source, true)?;
        for entry in fs::read_dir(&source).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "附件名称编码有误")?;
            if let Some(stem) = name.strip_prefix('.').and_then(|s| s.strip_suffix(".part"))
                && ulid::Ulid::from_string(stem).is_ok()
            {
                continue;
            }
            let path = entry.path();
            files::regular(&path, false)?;
            let copy = target.join(&name);
            let mut out = File::create_new(&copy).map_err(|e| e.to_string())?;
            let digest = files::transfer(files::open_source(&path)?, &mut out)
                .map_err(|e| format!("复制附件 {name} 失败（{e}）"))?;
            out.sync_all().map_err(|e| e.to_string())?;
            drop(out);
            let stem = name.split('.').next().unwrap_or_default();
            let managed = stem.len() == 64 && stem.bytes().all(|c| c.is_ascii_hexdigit());
            if (managed && !stem.eq_ignore_ascii_case(&digest)) || checksum(&copy)? != digest {
                return Err(format!("附件内容校验失败（{name}）"));
            }
            hashes.insert(name, digest);
        }
    }
    for href in references {
        files::asset_path(temp, &href)
            .map_err(|reason| format!("笔记引用的附件缺失或无效（{href}）。{reason}"))?;
    }
    let manifest = serde_json::json!({
        "format": "qinote-backup",
        "version": 1,
        "library_sha256": checksum(&db)?,
        "assets_sha256": hashes,
    });
    let mut file = File::create_new(temp.join("manifest.json")).map_err(|e| e.to_string())?;
    let data = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    file.write_all(&data)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Sandbox(PathBuf);
    impl Sandbox {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("qinote-backup-{}", ulid::Ulid::new()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Sandbox {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn full_restore_preserves_drafts_trash_and_unreferenced_assets_without_session() {
        let dir = Sandbox::new();
        let root = dir.0.as_path();
        let live = Store::open(&root.join("library.sqlite")).unwrap();
        let src = root.join("资料.txt");
        fs::write(&src, "附件一").unwrap();
        let link = files::attach(root, &src).unwrap();
        fs::write(&src, "附件二").unwrap();
        files::attach(root, &src).unwrap();
        let id = live.create("文档", &link, &["工作/项目".into()]).unwrap();
        let mut note = live.load(&id).unwrap();
        note.body = "草稿".into();
        live.draft(&note).unwrap();
        live.trash(&id).unwrap();
        live.set_session("本机私有会话").unwrap();
        let dest = root.join("快照");
        backup(&live, root, &dest).unwrap();
        assert!(!dest.join("library.sqlite.session").exists());
        assert!(dest.join("manifest.json").is_file());
        assert_eq!(fs::read_dir(dest.join("assets")).unwrap().count(), 2);
        assert!(backup(&live, root, &dest).is_err());

        let copy = Store::open(&dest.join("library.sqlite")).unwrap();
        assert!(copy.session().unwrap().is_none());
        let recovered = copy.load(&id).unwrap();
        assert!(recovered.deleted && recovered.dirty);
        assert_eq!(recovered.body, "草稿");
        assert_eq!(recovered.tags, ["工作/项目"]);
        copy.restore(&id).unwrap();
        copy.discard(&id).unwrap();
        assert_eq!(copy.load(&id).unwrap().body, link);
        assert!(live.load(&id).unwrap().deleted);
    }

    #[test]
    fn missing_or_damaged_saved_asset_blocks_publish_even_under_a_draft() {
        let dir = Sandbox::new();
        let root = dir.0.as_path();
        let store = Store::open(&root.join("library.sqlite")).unwrap();
        let src = root.join("文件.txt");
        fs::write(&src, "完整").unwrap();
        let link = files::attach(root, &src).unwrap();
        let id = store.create("测试", &link, &[]).unwrap();
        let mut n = store.load(&id).unwrap();
        n.body.clear();
        store.draft(&n).unwrap();
        let asset = fs::read_dir(root.join("assets"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let dest = root.join("快照");
        fs::write(&asset, "已损坏").unwrap();
        assert!(backup(&store, root, &dest).is_err());
        fs::remove_file(asset).unwrap();
        assert!(backup(&store, root, &dest).is_err());
        assert!(!dest.exists());
        assert!(!fs::read_dir(root).unwrap().any(|f| {
            f.unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".partial")
        }));
    }
}
