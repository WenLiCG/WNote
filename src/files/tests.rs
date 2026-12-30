use super::*;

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
    let path = dir.0.join("[检测] 结果.PDF");
    fs::write(&path, b"%PDF-local-source").unwrap();
    let link = attach(&dir.0, &path).unwrap();
    assert!(link.starts_with(r"[\[检测\] 结果.PDF](assets/"));
    assert_eq!(attach(&dir.0, &path).unwrap(), link);
    let stored = asset_path(&dir.0, href(&link)).unwrap();
    assert_ne!(path, stored);
    assert_eq!(fs::read(&stored).unwrap(), b"%PDF-local-source");
    assert_eq!(fs::read_dir(dir.0.join("assets")).unwrap().count(), 1);
    fs::write(&stored, "已损坏").unwrap();
    assert!(attach(&dir.0, &path).is_err());
    assert_eq!(fs::read_to_string(stored).unwrap(), "已损坏");
    for url in [
        "assets/../library.sqlite",
        "assets/../assets/abc",
        "https://example.org/x",
        "C:/test",
    ] {
        assert!(asset_path(&dir.0, url).is_err());
    }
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
    let picture = paste_png(&dir.0, &png).unwrap();
    assert!(picture.starts_with("![截图.png](assets/"));
    assert!(paste_png(&dir.0, b"invalid").is_err());
    let unlinked = dir.0.join("私人附件.txt");
    fs::write(&unlinked, "私有").unwrap();
    let unused = attach(&dir.0, &unlinked).unwrap();
    let other = format!("---\ntags: [自定义]\n---\n\n`{unused}`");
    let docs = [note(&picture, "id1"), note(&other, "id2")];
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
