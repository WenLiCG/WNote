use super::*;

#[test]
fn sync_manifest_matches_worker_fixtures() {
    let samples = include_str!("../../cloud/worker/asset-paths.json")
        .replace("$hash", &format!("{:x}", Sha256::digest(b"attachment")))
        .replace("$owner", "00000000000000000000000007");
    let fixtures: Vec<(String, Option<std::collections::BTreeSet<String>>)> =
        serde_json::from_str(&samples).unwrap();
    for (body, expected) in fixtures {
        let mut paths = std::collections::BTreeSet::new();
        let result = links(&body, &mut paths);
        assert_eq!(result.map(|_| paths).ok(), expected, "{body}");
    }
}

#[test]
fn asset_filter_preserves_entity_and_reference_destinations() {
    for input in [
        "正文含 assets/ 和 &，无链接",
        "[普通](外部地址)",
        "[转义](&#97;ssets/abc)",
        "![图片][ref]\n\n[ref]: ./assets/abc",
        "[链接](assets&#47;abc)",
        "\x60[例子](assets/abc)\x60",
    ] {
        let expected: Vec<_> = assets::destinations(input)
            .map(|s| s.strip_prefix("./").unwrap_or(&s).to_owned())
            .filter(|s| s.starts_with("assets/"))
            .collect();
        assert_eq!(
            assets::asset_links(input).collect::<Vec<_>>(),
            expected,
            "{input}"
        );
    }
}

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("qinote-files-{}", unique_id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn explicit_save_and_reopened_draft_preserve_bom_and_crlf() {
    let dir = TestDir::new();
    let path = dir.0.join("原文.MD");
    let original = "\u{feff}工作\r\n记录 1";
    fs::write(&path, original).unwrap();
    let (text, state) = open_external(&path).unwrap();
    assert_eq!(text, "工作\n记录 1");
    let mut restored = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    save_external(&mut restored, "次日\n记录 2").unwrap();
    save_external(&mut restored, "次日\n记录 3").unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), "\u{feff}次日\r\n记录 3");
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
}

#[test]
fn external_utf16_round_trip_and_invalid_input_guard() {
    let dir = TestDir::new();
    let path = dir.0.join("samples.txt");
    let utf16 = |s: &str| {
        s.encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>()
    };
    fs::write(&path, utf16("\u{feff}中文\r\n测试")).unwrap();
    let (text, mut state) = open_external(&path).unwrap();
    assert_eq!(text, "中文\n测试");
    save_external(&mut state, "其他\n🖋").unwrap();
    assert_eq!(fs::read(&path).unwrap(), utf16("\u{feff}其他\r\n🖋"));
    for broken in [&b"\xff\xfe\x00"[..], b"\xef\xbb\xbf\xff", b"\0\0\0"] {
        fs::write(&path, broken).unwrap();
        assert!(open_external(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), broken);
    }
}

#[test]
fn refuses_to_overwrite_modified_or_missing_external_file() {
    let dir = TestDir::new();
    let path = dir.0.join("预算.txt");
    fs::write(&path, "同样长度 A").unwrap();
    let (_, mut state) = open_external(&path).unwrap();
    fs::write(&path, "同样长度 B").unwrap();
    assert!(save_external(&mut state, "本机新内容").is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "同样长度 B");
    fs::remove_file(&path).unwrap();
    assert!(save_external(&mut state, "重建").is_err());
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
}

fn href(markdown: &str) -> &str {
    markdown
        .split_once("](")
        .unwrap()
        .1
        .strip_suffix(')')
        .unwrap()
}

#[test]
fn attachment_copy_deduplicates_and_rejects_path_escape() {
    let dir = TestDir::new();
    let id = unique_id();
    assert!(asset_dir(&dir.0, &id).is_err());
    assert!(!dir.0.join("assets").exists());
    let path = dir.0.join("[检测] 结果.PDF");
    fs::write(&path, b"%PDF-local-source").unwrap();
    let link = attach(&dir.0, &id, &path).unwrap();
    assert!(link.starts_with(&format!(r"[\[检测\] 结果.PDF](assets/{id}/")));
    assert_eq!(attach(&dir.0, &id, &path).unwrap(), link);
    assert_eq!(
        attach_bytes(&dir.0, &id, &path, b"%PDF-local-source").unwrap(),
        link
    );
    let stored = asset_path(&dir.0, href(&link)).unwrap();
    assert_ne!(path, stored);
    assert_eq!(fs::read(&stored).unwrap(), b"%PDF-local-source");
    let folder = asset_dir(&dir.0, &id).unwrap();
    assert_eq!(stored.parent(), Some(folder.as_path()));
    assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
    fs::write(&stored, "已损坏").unwrap();
    assert!(attach(&dir.0, &id, &path).is_err());
    assert_eq!(fs::read_to_string(stored).unwrap(), "已损坏");
    for url in [
        "assets/../library.sqlite",
        "assets/../assets/abc",
        "https://example.org/x",
        "C:/test",
    ] {
        assert!(asset_path(&dir.0, url).is_err());
    }
    for bad_id in [
        "",
        "..",
        "a/b",
        r"..\escape",
        "0iiiiiiiiiiiiiiiiiiiiiiiii",
        "zzzzzzzzzzzzzzzzzzzzzzzzzz",
    ] {
        assert!(asset_dir(&dir.0, bad_id).is_err());
        assert!(attach_bytes(&dir.0, bad_id, &path, b"test").is_err());
        assert!(asset_path(&dir.0, &href(&link).replace(&id, bad_id)).is_err());
    }
    for tail in ["/more", ":stream", ".bat", "."] {
        assert!(asset_path(&dir.0, &format!("{}{tail}", href(&link))).is_err());
    }
}

#[test]
fn publish_handles_long_paths_and_cannot_clobber_another_file() {
    let dir = TestDir::new();
    let root = dir.0.join("a".repeat(105)).join("文".repeat(80));
    fs::create_dir_all(&root).unwrap();
    let id = unique_id();
    let link = attach_bytes(&root, &id, Path::new("附件.bin"), b"original").unwrap();
    let asset = asset_path(&root, href(&link)).unwrap();
    let pending = asset.with_file_name("temporary");
    fs::write(&pending, "replacement").unwrap();
    assert!(move_new(&pending, &asset).is_err());
    assert_eq!(fs::read(&asset).unwrap(), b"original");
    assert_eq!(fs::read(&pending).unwrap(), b"replacement");
}

#[test]
fn migration_changes_only_live_destinations_and_preserves_shared_sources() {
    let dir = TestDir::new();
    let root = &dir.0;
    fs::create_dir(root.join("assets")).unwrap();
    let filename = format!("{:x}.png", Sha256::digest(b"legacy"));
    let old = format!("assets/{filename}");
    fs::write(root.join(&old), b"legacy").unwrap();
    let example = format!("示例 {old}\n\n`![图]({old})`\n\n```md\n[样例]({old})\n```");
    let body = |url: &str| {
        format!(
            "---\nnote: '[引用]({old})'\n---\n\n{example}\n\n![{old}](<./{url}> \"{old}\") [图][source] [图][source]\n\n[source]: {url}\n"
        )
    };
    for id in [unique_id(), unique_id()] {
        let migrated = migrate_assets(root, &id, &body(&old)).unwrap();
        let new = format!("assets/{id}/{filename}");
        assert_eq!(migrated, body(&new));
        assert_eq!(migrate_assets(root, &id, &migrated).unwrap(), migrated);
        assert_eq!(
            fs::read(asset_path(root, &new).unwrap()).unwrap(),
            b"legacy"
        );
        assert_eq!(
            fs::read(asset_path(root, &old).unwrap()).unwrap(),
            b"legacy"
        );
        assert_eq!(
            fs::read_dir(asset_dir(root, &id).unwrap()).unwrap().count(),
            1
        );
    }
    let broken = unique_id();
    fs::write(root.join(&old), "损坏").unwrap();
    assert_eq!(
        migrate_assets(root, &broken, &body(&old)).unwrap(),
        body(&old)
    );
    fs::remove_file(root.join(&old)).unwrap();
    assert_eq!(
        migrate_assets(root, &broken, &body(&old)).unwrap(),
        body(&old)
    );
}

#[cfg(windows)]
#[test]
fn managed_folders_refuse_junctions_at_either_level() {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
    let dir = TestDir::new();
    let id = unique_id();
    let root = &dir.0;
    let folder = root.join("assets");
    let outside = root.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::create_dir(&folder).unwrap();
    let name = format!("{:x}.bin", Sha256::digest(b"original"));
    fs::write(outside.join(&name), b"original").unwrap();
    // mklink /J works without the developer-mode privilege for symbolic links.
    let link = |alias: &str| {
        let result = Command::new("cmd.exe")
            .current_dir(root)
            .args(["/d", "/c", "mklink", "/J", alias, "outside"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
    };
    link(&format!(r"assets\{id}"));
    assert!(asset_dir(root, &id).is_err());
    assert!(asset_path(root, &format!("assets/{id}/{name}")).is_err());
    assert!(attach_bytes(root, &id, Path::new("x"), b"no").is_err());
    fs::remove_dir(folder.join(&id)).unwrap();
    fs::remove_dir(&folder).unwrap();
    link("assets");
    assert!(asset_path(root, &format!("assets/{name}")).is_err());
    assert!(attach_bytes(root, &id, Path::new("x"), b"no").is_err());
    fs::remove_dir(&folder).unwrap();
    assert_eq!(fs::read_dir(outside).unwrap().count(), 1);
}

#[test]
fn recognizes_common_text_formats_separately_from_markdown() {
    for file in ["X.MD", "x.markdown", "x.mdown"] {
        assert!(is_markdown(Path::new(file)) && is_text(Path::new(file)));
    }
    for file in [
        "index.HTML",
        "表格.csv",
        "notes.txt",
        "main.rs",
        "data.json",
    ] {
        assert!(is_text(Path::new(file)) && !is_markdown(Path::new(file)));
    }
    assert!(!is_text(Path::new("x.xlsx")));
}

fn note(text: &str, id: &str) -> ExportNote {
    ExportNote {
        id: id.to_owned(),
        title: "CON../分支:操作".to_owned(),
        text: text.to_owned(),
        tags: vec!["工作/项目".into(), "待办".into()],
        draft: true,
    }
}

#[test]
fn snapshot_preserves_metadata_and_exports_only_referenced_files() {
    let dir = TestDir::new();
    let screenshot = dir.0.join("图片.png");
    image::RgbaImage::new(2, 2).save(&screenshot).unwrap();
    let png = fs::read(screenshot).unwrap();
    let id = unique_id();
    let picture = paste_png(&dir.0, &id, &png).unwrap();
    assert!(picture.starts_with(&format!("![截图.png](assets/{id}/")));
    assert!(paste_png(&dir.0, &id, b"invalid").is_err());
    let unlinked = dir.0.join("私人附件.txt");
    fs::write(&unlinked, "私有").unwrap();
    let unused = attach(&dir.0, &id, &unlinked).unwrap();
    let flat = format!("assets/{:x}.png", Sha256::digest(&png));
    fs::write(dir.0.join(&flat), &png).unwrap();
    let other = format!("---\ntags: [自定义]\n---\n\n`{unused}`\n\n{picture}\n\n[旧图]({flat})");
    let docs = [note(&picture, &id), note(&other, &unique_id())];
    let dest = dir.0.join("导出");
    export(&dir.0, &dest, &docs).unwrap();
    let meta: serde_json::Value =
        serde_json::from_slice(&fs::read(dest.join("manifest.json")).unwrap()).unwrap();
    let records = meta["notes"].as_array().unwrap();
    assert_eq!(records.len(), 2);
    assert_ne!(records[0]["file"], records[1]["file"]);
    let read =
        |i: usize| fs::read_to_string(dest.join(records[i]["file"].as_str().unwrap())).unwrap();
    assert!(read(0).contains("\"工作/项目\""));
    assert_eq!(read(1), other);
    assert_eq!(records[1]["tags"][1], "待办");
    assert_eq!(records[1]["draft"], true);
    assert_eq!(meta["assets"].as_array().unwrap().len(), 2);
    assert_eq!(fs::read(asset_path(&dest, &flat).unwrap()).unwrap(), png);
    assert_eq!(
        fs::read(asset_path(&dest, href(&picture)).unwrap()).unwrap(),
        png
    );
    assert!(!dest.join(href(&unused)).exists());
    assert!(export(&dir.0, &dest, &[]).is_err());
    assert_eq!(read(1), other);
}

#[test]
fn export_never_publishes_incomplete_assets() {
    let dir = TestDir::new();
    let doc = note("[失效](assets/../secret)", "id");
    let dest = dir.0.join("bad");
    assert!(export(&dir.0, &dest, &[doc]).is_err());
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
}

#[test]
fn ordinary_asset_exports_only_the_linked_resource_and_missing_managed_links_stay_strict() {
    let dir = TestDir::new();
    let media = dir.0.join("assets");
    fs::create_dir(&media).unwrap();
    fs::write(media.join("logo.png"), b"logo").unwrap();
    fs::write(media.join("private.png"), b"private").unwrap();
    let doc = note(
        "![图](assets/logo.png) [普通](assets/unavailable.jpg)",
        "id",
    );
    let dest = dir.0.join("导出");
    export(&dir.0, &dest, &[doc]).unwrap();
    assert_eq!(fs::read(dest.join("assets/logo.png")).unwrap(), b"logo");
    assert!(!dest.join("assets/private.png").exists());
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(dest.join("manifest.json")).unwrap()).unwrap();
    assert!(manifest["assets"].as_array().unwrap().is_empty());
    assert!(manifest["linked_files_sha256"]["assets/logo.png"].is_string());
    let missing = note(&format!("[托管](assets/{}.jpg)", "f".repeat(64)), "id");
    let invalid = dir.0.join("缺件导出");
    assert!(export(&dir.0, &invalid, &[missing]).is_err());
    assert!(!invalid.exists());
}
