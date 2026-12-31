//! Launch through cloud/test/desktop.mjs. Uses only disposable localhost data.
use super::*;
use crate::{files, online, store::Store};
use std::{env, fs, thread, time::Duration};

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn open(root: &Path) -> R<Store> {
    Store::open(&root.join("library.sqlite"))
}
fn sync(root: &Path, store: &Store, c: &Client) -> R<()> {
    let round = online::run(&root.join("library.sqlite"), c)?;
    let status = store.apply_sync(round)?;
    assert_eq!(store.sync_pending()?, 0, "{status}");
    Ok(())
}

#[test]
#[ignore = "requires the isolated cloud/test/desktop.mjs runner"]
fn desktop_worker_roundtrip() -> R<()> {
    let origin = env::var("WNOTE_LOCAL_TEST").map_err(|_| "missing localhost runner")?;
    let (host, _, secure) = endpoint(&origin)?;
    assert!(host == "127.0.0.1" && !secure);
    let ticket = begin(&origin)?;
    println!("approval {}", ticket.user_code);
    let mut client = None;
    for _ in 0..10 {
        thread::sleep(Duration::from_secs(ticket.interval_sec));
        client = poll(&origin, &ticket)?;
        if client.is_some() {
            break;
        }
    }
    let c = client.ok_or("未在本地测试服务确认")?;
    let tmp = Temp(env::temp_dir().join(format!("wnote-qa-{}", ulid::Ulid::new())));
    fs::create_dir(&tmp.0).unwrap();
    let a = tmp.0.join("a");
    let b = tmp.0.join("b");
    fs::create_dir(&a).unwrap();
    fs::create_dir(&b).unwrap();
    let s = open(&a)?;
    let id = s.create("双端交接", "初稿", &["现场/装配".into()])?;
    s.enable_sync(&c.library)?;
    sync(&a, &s, &c)?;
    let mut n = s.load(&id)?;
    let attachment = files::attach_bytes(&a, &id, Path::new("sample.txt"), b"sample")?;
    n.body = format!("B\n\n{attachment}");
    s.save_current(&mut n)?;
    n.body = "初稿".into();
    s.save_current(&mut n)?;
    drop(s);
    let s = open(&a)?;
    sync(&a, &s, &c)?;
    let epoch = c.json("GET", "/info", None)?["epoch"]
        .as_str()
        .unwrap()
        .to_owned();
    let versions = c.json("GET", &format!("/history/{id}?epoch={epoch}"), None)?;
    assert_eq!(versions["events"].as_array().unwrap().len(), 3);
    let prior = &versions["events"][1];
    assert_eq!(prior["state"]["assets"].as_array().unwrap().len(), 1);
    let other = open(&b)?;
    other.enable_sync(&c.library)?;
    sync(&b, &other, &c)?;
    let mut copy = other.load(&id)?;
    assert_eq!(copy.body, "初稿");
    assert_eq!(copy.tags, ["现场/装配"]);
    let wire = json!({"epoch":epoch,"kind":"note","writeSchema":2,"noteId":id,"opId":ulid::Ulid::new().to_string().to_lowercase(),
        "baseRev":3,"restoreFrom":{"noteId":id,"rev":2,"mode":"content"},"state":prior["state"]});
    let r = c.json("POST", "/commit", Some(&json!({"ops":[wire.to_string()]})))?;
    assert_eq!(r["results"][0]["receipt"]["rev"], 4, "{r}");
    sync(&b, &other, &c)?;
    assert_eq!(other.load(&id)?.body, format!("B\n\n{attachment}"));
    let path = prior["state"]["assets"][0]["path"].as_str().unwrap();
    assert_eq!(fs::read(b.join(path)).unwrap(), b"sample");
    copy = other.load(&id)?;
    copy.body = "网页可见的笔记".into();
    other.save_current(&mut copy)?;
    sync(&b, &other, &c)?;
    sync(&a, &s, &c)?;
    assert_eq!(s.load(&id)?.body, "网页可见的笔记");
    other.trash(&id)?;
    sync(&b, &other, &c)?;
    sync(&a, &s, &c)?;
    assert!(s.load(&id)?.deleted);
    other.restore(&id)?;
    sync(&b, &other, &c)?;
    sync(&a, &s, &c)?;
    assert!(!s.load(&id)?.deleted);
    Ok(())
}
