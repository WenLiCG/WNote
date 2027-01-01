use super::*;

#[test]
fn selected_export_preserves_order_and_omits_draft_and_unselected_content() -> R {
    let d = Sandbox::new();
    let output = Sandbox::new();
    let mut nb = d.open();
    let a = nb.store.create("同名", "第一篇", &[])?;
    let b = nb.store.create("同名", "", &["工作/归档".into()])?;
    let mut note = nb.store.load(&b)?;
    let name = Path::new("附件.txt");
    let saved = files::attach_bytes(&d.0, &b, name, b"saved")?;
    let draft = files::attach_bytes(&d.0, &b, name, b"private")?;
    note.body = format!("已保存\r\n{saved}");
    nb.store.save_current(&mut note)?;
    note.title = "草稿标题".into();
    note.tags = vec!["草稿标签".into()];
    note.body = draft.clone();
    nb.store.draft(&note)?;
    nb.refresh()?;
    let get = |id: &str| nb.notes.iter().find(|n| n.id == id).unwrap().clone();
    let targets = [get(&b), get(&a)];
    nb.editor.insert("未选中的活动页");
    let before = nb.editor.text();
    nb.export_selected(&output.0, &targets)?;
    assert!(nb.busy());
    nb.finish_work()?;
    assert_eq!(nb.editor.text(), before);
    assert!(nb.editor.dirty());
    assert_eq!(nb.store.load(&b)?.body, draft);
    assert!(matches!(&nb.panel, Some(Panel::Info(_, msg)) if msg.contains("未包含 1 篇草稿")));

    let mut entries = fs::read_dir(&output.0).unwrap();
    let dest = entries.next().unwrap().unwrap().path();
    assert!(entries.next().is_none());
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(dest.join("manifest.json")).unwrap()).unwrap();
    let notes = manifest["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0]["id"], b);
    assert_eq!(notes[1]["id"], a);
    assert_eq!(notes[0]["title"], "同名");
    assert_eq!(notes[0]["tags"], serde_json::json!(["工作/归档"]));
    assert_eq!(notes[0]["draft"], false);
    assert_ne!(notes[0]["file"], notes[1]["file"]);
    let read =
        |i: usize| fs::read_to_string(dest.join(notes[i]["file"].as_str().unwrap())).unwrap();
    assert!(read(0).ends_with(&format!("已保存\r\n{saved}")));
    assert_eq!(read(1), "第一篇");
    let assets = manifest["assets"].as_array().unwrap();
    assert_eq!(assets.len(), 1);
    assert_eq!(
        fs::read(dest.join(assets[0].as_str().unwrap())).unwrap(),
        b"saved"
    );
    assert_eq!(
        fs::read_dir(files::asset_dir(&dest, &b)?).unwrap().count(),
        1
    );
    Ok(())
}

#[test]
fn selected_export_refuses_invalid_or_stale_batches_without_partial_files() -> R {
    let d = Sandbox::new();
    let output = Sandbox::new();
    let mut nb = d.open();
    let first = nb.notes[0].clone();
    let id = nb.store.create("末篇", "保存版", &[])?;
    nb.refresh()?;
    let last = nb.notes.iter().find(|n| n.id == id).unwrap().clone();
    let targets = [first.clone(), last.clone()];
    assert!(nb.export_selected(&output.0, &[]).is_err());
    assert!(
        nb.export_selected(&output.0, &[first.clone(), first])
            .is_err()
    );
    for invalid in [
        Summary {
            deleted: true,
            ..last.clone()
        },
        Summary {
            unavailable: true,
            ..last.clone()
        },
        Summary {
            conflict: true,
            ..last
        },
    ] {
        assert!(nb.export_selected(&output.0, &[invalid]).is_err());
    }
    let export = |nb: &mut Notebook, notes: &[Summary]| -> R {
        nb.export_selected(&output.0, notes)?;
        nb.finish_work()
    };
    let path = nb.store.document_path(&id)?;
    fs::write(&path, "尚未扫描的外部内容").unwrap();
    assert!(export(&mut nb, &targets).is_err());
    fs::remove_file(&path).unwrap();
    assert!(export(&mut nb, &targets).is_err());
    fs::write(&path, "保存版").unwrap();
    let mut changed = nb.store.load(&id)?;
    changed.body = "新的保存版".into();
    nb.store.save_current(&mut changed)?;
    assert!(export(&mut nb, &targets).is_err());
    let mut current = targets;
    nb.store.trash(&id)?;
    current[1].rev = changed.rev + 1;
    assert!(export(&mut nb, &current).is_err());
    nb.store.restore(&id)?;
    let mut changed = nb.store.load(&id)?;
    changed.body = format!("[缺失](assets/{}.txt)", "0".repeat(64));
    nb.store.save_current(&mut changed)?;
    current[1].rev = changed.rev;
    assert!(export(&mut nb, &current).is_err());
    assert_eq!(fs::read_dir(&output.0).unwrap().count(), 0);
    Ok(())
}
