//! Publish a new directory only after the SQLite snapshot and its attachments verify.
//! Open a copy of that directory with --library to restore, never replace the live library.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use crate::{files, store::Store};

pub(crate) mod automatic;

const INCOMPLETE: &str = "WNote-缺失附件.json";
const RECOVERY_DB: &str = "library.incomplete.sqlite";

pub(crate) fn check_library(dir: &Path) -> Result<(), String> {
    if files::present(&dir.join(INCOMPLETE))? && files::present(&dir.join(RECOVERY_DB))? {
        return Err(format!(
            "这是不完整备份，请先查看 {INCOMPLETE} 并恢复缺失附件。"
        ));
    }
    Ok(())
}

pub fn backup(store: &Store, root: &Path, dest: &Path) -> Result<(), String> {
    manual(store, root, dest, true)
}

pub(crate) fn strict_copy(store: &Store, root: &Path, dest: &Path) -> Result<(), String> {
    manual(store, root, dest, false)
}

fn manual(store: &Store, root: &Path, dest: &Path, recover: bool) -> Result<(), String> {
    publish(root, dest, |temp| {
        store.backup(&temp.join("library.sqlite"))?;
        match snapshot(store, root, temp)? {
            0 => Ok(Prepared::Complete(())),
            n if recover => Ok(Prepared::Incomplete(n)),
            n => Err(format!("有 {n} 条托管附件引用缺失，未复制笔记库。")),
        }
    })
    .map(|_| ())
}

enum Prepared<T> {
    Unchanged,
    Complete(T),
    Incomplete(usize),
}

// A skipped automatic backup discards only this private staging directory.
fn publish<T>(
    root: &Path,
    dest: &Path,
    prepare: impl FnOnce(&Path) -> Result<Prepared<T>, String>,
) -> Result<Option<T>, String> {
    files::local(root)?;
    files::local(dest)?;
    files::regular(root, true)?;
    if dest.file_name().is_none() || files::present(dest)? {
        return Err("请选择新的备份目录，不能覆盖已有文件或备份".into());
    }
    let temp = dest.with_file_name(format!(".qinote-{}.partial", ulid::Ulid::new()));
    fs::create_dir(&temp).map_err(|e| format!("无法创建临时备份目录（{e}）"))?;
    let mut moved = false;
    let result = prepare(&temp).and_then(|value| match value {
        Prepared::Unchanged => Ok(None),
        Prepared::Complete(value) => {
            files::move_new(&temp, dest).map_err(|e| format!("无法完成备份（{e}）"))?;
            moved = true;
            Ok(Some(value))
        }
        Prepared::Incomplete(count) => {
            // A retry without changes must not consume a new recovery directory.
            // A recovery copy is never a working library or a rotation candidate.
            let seal = automatic::fingerprint(&temp)?;
            let dir = dest.with_file_name(format!("WNote-不完整备份-{seal}"));
            if !files::present(&dir)? {
                files::move_new(&temp, &dir).map_err(|e| format!("无法保留不完整备份（{e}）"))?;
                moved = true;
            } else if automatic::fingerprint(&dir)? != seal {
                return Err("同名不完整备份已变更，原件已保留，请先检查备份目录。".into());
            }
            Err(format!("有 {count} 条托管附件引用缺失，已保留不完整备份，不能整库还原。请查看清单和对应正文：\n{}", dir.join(INCOMPLETE).display()))
        }
    });
    if !moved && let Err(e) = fs::remove_dir_all(&temp) {
        let reason = result.err().unwrap_or_default();
        return Err(format!(
            "{reason} 未能清理临时备份 {}（{e}）",
            temp.display()
        ));
    }
    result
}

fn checksum(path: &Path) -> Result<String, String> {
    files::transfer(files::open_managed(path)?, io::sink()).map_err(|e| e.to_string())
}

/// Accept only the legacy flat layout and the one-level note ID layout.
/// Every child is checked before descending, even for unreferenced assets.
fn visit_assets(
    root: &Path,
    owner: Option<&str>,
    visit: &mut impl FnMut(&Path, &str, bool) -> Result<(), String>,
) -> Result<(), String> {
    let source = if let Some(id) = owner {
        files::asset_dir(root, id)?
    } else {
        root.join("assets")
    };
    if !files::present(&source)? {
        return Ok(());
    }
    files::regular(&source, true)?;
    for entry in fs::read_dir(&source).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "附件名称编码有误")?;
        let path = entry.path();
        if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            if owner.is_some() {
                return Err(format!("发现多余的附件子目录，{}", path.display()));
            }
            if files::assets::validate_id(&name).is_err() {
                // Ordinary Markdown folders can use assets/<title>/picture.png.
                // Copy referenced files separately, never traverse arbitrary trees.
                files::regular(&path, true)?;
                continue;
            }
            visit(&path, &name, true)?;
            visit_assets(root, Some(&name), visit)?;
            continue;
        }
        files::regular(&path, false)?;
        if let Some(stem) = name.strip_prefix('.').and_then(|s| s.strip_suffix(".part"))
            && ulid::Ulid::from_string(stem).is_ok()
        {
            continue;
        }
        let key = match owner {
            Some(id) => format!("{id}/{name}"),
            None => name,
        };
        visit(&path, &key, false)?;
    }
    Ok(())
}

fn copy_assets(root: &Path, dest: &Path) -> Result<BTreeMap<String, String>, String> {
    fs::create_dir(dest).map_err(|e| e.to_string())?;
    let mut hashes = BTreeMap::new();
    visit_assets(root, None, &mut |path, key, directory| {
        let copy = dest.join(key);
        if directory {
            return fs::create_dir(copy).map_err(|e| e.to_string());
        }
        let name = key.rsplit('/').next().unwrap_or(key);
        let mut out = File::create_new(&copy).map_err(|e| e.to_string())?;
        let digest = files::transfer(files::open_managed(path)?, &mut out)
            .map_err(|e| format!("复制附件 {name} 失败（{e}）"))?;
        out.sync_all().map_err(|e| e.to_string())?;
        drop(out);
        let stem = name.split('.').next().unwrap_or_default();
        let managed = stem.len() == 64 && stem.bytes().all(|c| c.is_ascii_hexdigit());
        if (managed && !stem.eq_ignore_ascii_case(&digest)) || checksum(&copy)? != digest {
            return Err(format!("附件内容校验失败（{name}）"));
        }
        hashes.insert(key.to_owned(), digest);
        Ok(())
    })?;
    Ok(hashes)
}

#[derive(serde::Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct Missing {
    note_id: String,
    title: String,
    source: &'static str,
    path: String,
    body_file: String,
}

fn missing_assets(snapshot: &Store, temp: &Path) -> Result<BTreeSet<Missing>, String> {
    use sha2::{Digest, Sha256};
    let mut missing = BTreeSet::new();
    let mut collect = |id: &str, title: &str, body: &str, source: &'static str| {
        let mut paths = BTreeSet::new();
        files::links(body, &mut paths)?;
        let mut saved = None;
        for path in paths {
            if files::present(&temp.join(&path))? {
                files::asset_path(temp, &path)?;
                continue;
            }
            // Keep the precise revision accessible even if it exists only in
            // a private draft, a pending offline save or the verified inbox.
            let file =
                saved.get_or_insert_with(|| format!(".wnote-bodies/{:x}.md", Sha256::digest(body)));
            let dest = temp.join(&*file);
            if !files::present(&dest)? {
                fs::create_dir_all(temp.join(".wnote-bodies")).map_err(|e| e.to_string())?;
                write_new(&dest, body.as_bytes())?;
            }
            missing.insert(Missing {
                note_id: id.into(),
                title: title.into(),
                source,
                path,
                body_file: file.clone(),
            });
        }
        Ok(())
    };
    snapshot.visit_bodies(&mut collect)?;
    snapshot.visit_pending_bodies(collect)?;
    Ok(missing)
}

fn snapshot(store: &Store, root: &Path, temp: &Path) -> Result<usize, String> {
    let db = temp.join("library.sqlite");
    store.backup_documents(temp)?;
    let snapshot = Store::open_reader(&db)?;
    crate::library::ensure_included(root, temp)?;

    // Attachments are published before their links. Preserve unlinked files too, but never
    // copy through reparse points, reach outside the library, or include session contents.
    let hashes = copy_assets(root, &temp.join("assets"))?;
    let linked = crate::library::copy_linked_files(&snapshot, root, temp)?;
    let missing = missing_assets(&snapshot, temp)?;
    drop(snapshot);
    let mut manifest = serde_json::json!({
        "format": "qinote-backup",
        "version": 2,
        "library_sha256": checksum(&db)?,
        "documents_sha256": checksum(&temp.join("documents.json"))?,
        "assets_sha256": hashes,
        "linked_files_sha256": linked,
    });
    let name = if missing.is_empty() {
        "manifest.json"
    } else {
        files::move_new(&db, &temp.join(RECOVERY_DB)).map_err(|e| e.to_string())?;
        manifest["format"] = "wnote-incomplete-backup".into();
        manifest["complete"] = false.into();
        manifest["library_file"] = RECOVERY_DB.into();
        manifest["missing_assets"] = serde_json::json!(missing);
        INCOMPLETE
    };
    let data = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    write_new(&temp.join(name), &data)?;
    Ok(missing.len())
}

fn write_new(path: &Path, data: &[u8]) -> Result<(), String> {
    let mut file = File::create_new(path).map_err(|e| e.to_string())?;
    file.write_all(data)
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

    fn recovery(root: &Path) -> (PathBuf, serde_json::Value) {
        let copies: Vec<_> = fs::read_dir(root)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join(INCOMPLETE).is_file())
            .collect();
        assert_eq!(copies.len(), 1);
        let dir = copies.into_iter().next().unwrap();
        assert!(!dir.join("manifest.json").exists());
        assert!(!dir.join("library.sqlite").exists());
        assert!(Store::open(&dir.join("library.sqlite")).is_err());
        assert!(!dir.join("library.sqlite").exists());
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join(INCOMPLETE)).unwrap()).unwrap();
        assert_eq!(report["complete"], false);
        assert_eq!(
            report["library_sha256"],
            checksum(&dir.join(RECOVERY_DB)).unwrap()
        );
        (dir, report)
    }

    #[test]
    fn ordinary_asset_folders_follow_links_and_unindexed_notes_block_partial_backups() {
        let dir = Sandbox::new();
        let root = dir.0.as_path();
        let live = Store::open(&root.join("library.sqlite")).unwrap();
        let media = root.join("assets/英语学习");
        fs::create_dir_all(&media).unwrap();
        fs::write(media.join("图 1.png"), b"image").unwrap();
        fs::write(media.join("private.txt"), b"unrelated").unwrap();
        live.create(
            "课程",
            "![图](assets/英语学习/图%201.png) [普通](assets/logo.png)",
            &[],
        )
        .unwrap();
        let dest = root.join("快照");
        fs::write(root.join("刚复制.MD"), "新内容").unwrap();
        assert!(backup(&live, root, &dest).unwrap_err().contains("尚未收录"));
        assert!(!dest.exists());
        crate::store::sync::Scanner::default()
            .scan(&live, &[], &[], true)
            .unwrap();
        backup(&live, root, &dest).unwrap();
        assert_eq!(
            fs::read(dest.join("assets/英语学习/图 1.png")).unwrap(),
            b"image"
        );
        assert!(!dest.join("assets/英语学习/private.txt").exists());
        assert_eq!(
            fs::read_to_string(dest.join("刚复制.MD")).unwrap(),
            "新内容"
        );
    }

    #[test]
    #[cfg(windows)]
    fn linked_markdown_must_be_readable_and_listed_in_the_manifest() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = Sandbox::new();
        let root = dir.0.as_path();
        let live = Store::open(&root.join("library.sqlite")).unwrap();
        let path = root.join("docs/spec.md");
        fs::create_dir(root.join("docs")).unwrap();
        fs::write(&path, b"# spec").unwrap();
        live.create("A", "[spec](docs/spec.md)", &[]).unwrap();
        let dest = root.join("backup");
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(backup(&live, root, &dest).is_err());
        assert!(!dest.exists());
        drop(lock);
        backup(&live, root, &dest).unwrap();
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(dest.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(
            manifest["linked_files_sha256"]["docs/spec.md"],
            checksum(&path).unwrap()
        );
        assert_eq!(fs::read(dest.join("docs/spec.md")).unwrap(), b"# spec");
    }

    #[test]
    fn full_restore_preserves_drafts_trash_and_unreferenced_assets_without_session() {
        let dir = Sandbox::new();
        let root = dir.0.as_path();
        let live = Store::open(&root.join("library.sqlite")).unwrap();
        let src = root.join("资料.txt");
        let id = ulid::Ulid::new().to_string().to_ascii_lowercase();
        fs::write(&src, "附件一").unwrap();
        let link = files::attach(root, &id, &src).unwrap();
        fs::write(&src, "附件二").unwrap();
        files::attach(root, &id, &src).unwrap();
        let legacy = format!("assets/{}.txt", checksum(&src).unwrap());
        fs::copy(&src, root.join(&legacy)).unwrap();
        live.create_with_id(&id, "文档", &link, &["工作/项目".into()])
            .unwrap();
        let shared = format!("{link}\n[历史资料]({legacy})");
        let other = live.create("共享", &shared, &[]).unwrap();
        let mut note = live.load(&id).unwrap();
        note.body = "草稿".into();
        live.draft(&note).unwrap();
        live.trash(&id).unwrap();
        live.set_session("本机私有会话").unwrap();
        let dest = root.join("快照");
        backup(&live, root, &dest).unwrap();
        assert!(!dest.join("library.sqlite.session").exists());
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(dest.join("manifest.json")).unwrap()).unwrap();
        let mapping = dest.join("documents.json");
        assert_eq!(manifest["documents_sha256"], checksum(&mapping).unwrap());
        let map: serde_json::Value = serde_json::from_slice(&fs::read(mapping).unwrap()).unwrap();
        let saved = map["notes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id)
            .unwrap();
        assert_eq!(saved["tags"][0], "工作/项目");
        assert_eq!(
            fs::read_to_string(dest.join(saved["file"].as_str().unwrap())).unwrap(),
            link
        );
        assert_eq!(manifest["assets_sha256"].as_object().unwrap().len(), 3);
        assert_eq!(
            fs::read_dir(files::asset_dir(&dest, &id).unwrap())
                .unwrap()
                .count(),
            2
        );
        assert_eq!(fs::read_to_string(dest.join(&legacy)).unwrap(), "附件二");
        assert!(backup(&live, root, &dest).is_err());

        let copy = Store::open(&dest.join("library.sqlite")).unwrap();
        assert!(copy.session().unwrap().is_none());
        assert_eq!(copy.load(&other).unwrap().body, shared);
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
    fn backup_verifies_assets_only_referenced_by_an_offline_intermediate_save() {
        let dir = Sandbox::new();
        let root = dir.0.as_path();
        let store = Store::open(&root.join("library.sqlite")).unwrap();
        store.enable_sync("00000000000000000000000001").unwrap();
        let id = store.create("离线", "原文", &[]).unwrap();
        let mut n = store.load(&id).unwrap();
        n.body = files::attach_bytes(root, &id, Path::new("附件.txt"), b"required").unwrap();
        store.save_current(&mut n).unwrap();
        n.body = "不再引用附件".into();
        store.save_current(&mut n).unwrap();
        assert_eq!(store.sync_pending().unwrap(), 3);
        let asset = fs::read_dir(files::asset_dir(root, &id).unwrap())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        fs::remove_file(&asset).unwrap();
        let dest = root.join("快照");
        assert!(backup(&store, root, &dest).is_err());
        assert!(!dest.exists());
        let (dir, report) = recovery(root);
        let entry = &report["missing_assets"][0];
        assert_eq!(entry["source"], "queue");
        assert_eq!(entry["note_id"], id);
        let body = fs::read_to_string(dir.join(entry["body_file"].as_str().unwrap())).unwrap();
        assert!(body.contains(entry["path"].as_str().unwrap()));
        fs::write(&asset, b"required").unwrap();
        backup(&store, root, &dest).unwrap();
        assert_eq!(
            Store::open(&dest.join("library.sqlite"))
                .unwrap()
                .sync_pending()
                .unwrap(),
            3
        );
    }

    #[test]
    fn missing_saved_asset_preserves_usable_data_under_a_draft_but_is_never_a_restore_point() {
        let dir = Sandbox::new();
        let root = dir.0.as_path();
        let store = Store::open(&root.join("library.sqlite")).unwrap();
        let src = root.join("文件.txt");
        fs::write(&src, "完整").unwrap();
        let id = ulid::Ulid::new().to_string().to_ascii_lowercase();
        let link = files::attach(root, &id, &src).unwrap();
        store.create_with_id(&id, "测试", &link, &[]).unwrap();
        let mut n = store.load(&id).unwrap();
        n.body.clear();
        store.draft(&n).unwrap();
        let asset = fs::read_dir(files::asset_dir(root, &id).unwrap())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let dest = root.join("快照");
        fs::write(&asset, "已损坏").unwrap();
        assert!(backup(&store, root, &dest).is_err());
        fs::remove_file(asset).unwrap();
        let extra = files::attach_bytes(root, &id, Path::new("保留.txt"), b"usable").unwrap();
        let absent = format!("assets/{}.png", "a".repeat(64));
        n.body = format!("草稿 [未找到]({absent}) {extra}");
        store.draft(&n).unwrap();
        let error = backup(&store, root, &dest).unwrap_err();
        assert!(error.contains("不完整备份") && error.contains(INCOMPLETE));
        let (copy, report) = recovery(root);
        let entries = report["missing_assets"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        for entry in entries {
            assert_eq!(entry["title"], "测试");
            assert_eq!(entry["note_id"], id);
            let body = fs::read_to_string(copy.join(entry["body_file"].as_str().unwrap())).unwrap();
            assert!(body.contains(entry["path"].as_str().unwrap()));
            if entry["source"] == "draft" {
                assert_eq!(body, n.body);
            } else {
                assert_eq!(body, link);
            }
        }
        assert_eq!(fs::read_to_string(copy.join("测试.md")).unwrap(), link);
        assert_eq!(
            fs::read_dir(copy.join("assets").join(&id)).unwrap().count(),
            1
        );
        let out = Sandbox::new();
        assert!(crate::library::inspect(&out.0, &copy).is_err());
        assert!(crate::library::relocate(&store, root, &out.0).is_err());
        assert!(fs::read_dir(&out.0).unwrap().next().is_none());
        assert!(!dest.exists());
        assert!(!fs::read_dir(root).unwrap().any(|f| {
            f.unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".partial")
        }));
    }
}
