//! Restore a portable Markdown package into a private staging library. Never
//! index the numbered export files in place or merge them into an open library.
use super::*;
use crate::files::{assets, export};
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    version: u32,
    notes: Vec<Entry>,
    assets: Vec<String>,
    #[serde(default)]
    linked_files_sha256: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    title: String,
    file: String,
    tags: Vec<String>,
    // A package contains exactly one exported version of each note.
    #[serde(rename = "draft")]
    _draft: bool,
    added_header_bytes: usize,
    sha256: String,
}

pub fn is_export(source: &Path) -> Result<bool> {
    let manifest = local_dir(source)?.join("manifest.json");
    if !files::present(&manifest)? {
        return Ok(false);
    }
    #[derive(Deserialize)]
    struct Kind {
        format: String,
        version: u32,
    }
    let kind = serde_json::from_reader::<_, Kind>(files::open_managed(&manifest)?);
    Ok(kind.is_ok_and(|kind| kind.format == "qinote-markdown" && kind.version == 2))
}

fn populate(source: &Path, stage: &Path) -> Result<()> {
    let manifest: Manifest =
        serde_json::from_reader(files::open_managed(&source.join("manifest.json"))?)
            .map_err(|_| "导出清单格式无效")?;
    if manifest.format != "qinote-markdown" || manifest.version != 2 {
        return Err("仅支持 WNote Markdown 第 2 版导出包".into());
    }
    let store = Store::open_deferred(&stage.join(DB))?;
    let mut managed = BTreeSet::new();
    let mut ordinary = BTreeSet::new();
    for (n, entry) in manifest.notes.into_iter().enumerate() {
        files::validate_id(&entry.id)?;
        // Only names our exporter can generate. Never open paths supplied
        // by the package until validated against the title and sequence.
        if entry.file != export::filename(n + 1, &entry.title) {
            return Err("导出文件名与清单不符".into());
        }
        let contents = text(&source.join(&entry.file))?;
        if format!("{:x}", Sha256::digest(contents.as_bytes())) != entry.sha256 {
            return Err(format!("正文摘要不符，{}", entry.file));
        }
        let (header, body) = contents
            .split_at_checked(entry.added_header_bytes)
            .ok_or("导出头部长度无效")?;
        if header != export::front_matter(body, &entry.tags) {
            return Err(format!("导出头部与标签不符，{}", entry.file));
        }
        for href in assets::asset_links(body) {
            if assets::classify(&href)? {
                managed.insert(href);
            } else {
                ordinary.insert(href);
            }
        }
        store.create_with_id(&entry.id, &entry.title, body, &entry.tags)?;
        let saved = store.load_saved(&entry.id)?;
        if saved.title != entry.title || saved.body != body || saved.tags != entry.tags {
            return Err(format!("恢复后校验未通过，{}", entry.file));
        }
    }
    if !managed.iter().eq(&manifest.assets) {
        return Err("托管附件清单与正文不一致".into());
    }
    for href in managed {
        assets::export_asset(source, stage, &href)?;
    }
    if export_resources(source, stage, &ordinary)? != manifest.linked_files_sha256 {
        return Err("导出包内的普通附件缺失或摘要不符".into());
    }
    Ok(())
}

pub fn restore_export(source: &Path, dest: &Path) -> Result<()> {
    let source = local_dir(source)?;
    let name = dest
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| safe_part(s))
        .ok_or("新笔记库目录名不安全")?;
    let parent = local_dir(dest.parent().ok_or("请选择本地目录")?)?;
    let dest = parent.join(name);
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    if lower(&dest).starts_with(lower(&source)) || files::present(&dest)? {
        return Err("请选择导出包以外尚不存在的新目录，现有内容不会被覆盖。".into());
    }
    let stage = parent.join(format!(".qinote-{}.partial", Ulid::new()));
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let result = populate(&source, &stage).and_then(|_| {
        files::move_new(&stage, &dest).map_err(|e| format!("发布新笔记库失败（{e}）"))
    });
    if let Err(reason) = result {
        files::regular(&stage, true)?;
        fs::remove_dir_all(&stage)
            .map_err(|e| format!("{reason}，未能清理临时目录 {}（{e}）", stage.display()))?;
        return Err(reason);
    }
    Ok(())
}
