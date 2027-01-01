//! Launch through cloud/test/desktop.mjs. Uses only disposable localhost data.
use super::*;
use crate::{files, online, store::Store};
use std::{env, fs};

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
    // The disposable secret arrives over stdin, never in argv or logs.
    let mut password = Password::default();
    std::io::stdin()
        .read_line(&mut password.0)
        .map_err(|e| e.to_string())?;
    if password.0.pop() != Some('\n') {
        return Err("missing local test password".into());
    }
    assert!(matches!(
        login(&origin, "admin", Password(format!("{} ", password.0))),
        Err(message) if message.contains("账户或密码")
    ));
    let c = login(&origin, " admin ", password)?;
    println!("desktop signed in");
    let mut ready = String::new();
    std::io::stdin()
        .read_line(&mut ready)
        .map_err(|e| e.to_string())?;
    assert_eq!(ready.trim(), "ready");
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

    // When another client retires a tag, an offline branch must still
    // publish all its saved bodies, preserving the remaining active tags.
    let mut n = s.load(&id)?;
    n.tags.push("现场".into());
    // A blank line after the first divider makes this ordinary Markdown.
    let intermediate = format!("---\n\n离线中间版\n\n{attachment}\n\n---\n");
    for body in [&*intermediate, "离线最终版"] {
        n.body = body.to_owned();
        s.save_current(&mut n)?;
    }
    let retired = other
        .tags()?
        .into_iter()
        .find(|t| t.path == "现场/装配")
        .unwrap();
    other.delete_tag(&retired.id)?;
    sync(&b, &other, &c)?;
    let rejected = online::run(&a.join("library.sqlite"), &c)?;
    assert!(s.apply_sync(rejected).is_err());
    assert_eq!(s.sync_pending()?, 2);
    drop(s);
    let s = open(&a)?;
    sync(&a, &s, &c)?;
    sync(&b, &other, &c)?;
    let received = other.load(&id)?;
    assert_eq!(received.tags, ["现场"]);
    assert_eq!(received.body, "离线最终版");
    let versions = c.json("GET", &format!("/history/{id}?epoch={epoch}"), None)?;
    let events = versions["events"].as_array().unwrap();
    assert_eq!(events.len(), 9);
    let active = other
        .tags()?
        .into_iter()
        .find(|t| t.path == "现场")
        .unwrap();
    for (i, body) in ["离线最终版", &intermediate].iter().enumerate() {
        let state = &events[i]["state"];
        assert_eq!(state["body"]["sha256"], online::digest(body.as_bytes()));
        assert_eq!(state["tagIds"], json!([active.id]));
        assert_eq!(state["assets"].as_array().unwrap().len(), i);
    }
    assert_eq!(events[1]["state"]["assets"][0]["path"], path);
    assert_eq!(
        events[1]["state"]["assets"][0]["sha256"],
        online::digest(b"sample")
    );
    if env::var("WNOTE_WEB_TEST").as_deref() == Ok("1") {
        println!("browser restore requested");
        let mut answer = String::new();
        std::io::stdin()
            .read_line(&mut answer)
            .map_err(|e| e.to_string())?;
        assert_eq!(answer.trim(), "restored");
        for (root, store) in [(&a, &s), (&b, &other)] {
            sync(root, store, &c)?;
            let restored = store.load(&id)?;
            assert_eq!(restored.body, intermediate);
            assert_eq!(restored.tags, ["现场"]);
            assert_eq!(fs::read(root.join(path)).unwrap(), b"sample");
        }
    }
    // A legacy oversized attachment is still present in the local journal.
    // The corrected save must reach the other device without uploading it.
    let oversized = format!("assets/{}.txt", "a".repeat(64));
    let oversized_file = a.join(&oversized);
    fs::File::create_new(&oversized_file)
        .unwrap()
        .set_len(70 * 1024 * 1024)
        .unwrap();
    let fixed = s.create("超限后修正", &format!("[旧附件]({oversized})"), &[])?;
    let mut edited = s.load(&fixed)?;
    edited.body = "修正内容".into();
    s.save_current(&mut edited)?;
    sync(&a, &s, &c)?;
    sync(&b, &other, &c)?;
    assert_eq!(other.load(&fixed)?.body, "修正内容");
    assert_eq!(
        fs::metadata(&oversized_file).unwrap().len(),
        70 * 1024 * 1024
    );
    let history = c.json("GET", &format!("/history/{fixed}?epoch={epoch}"), None)?;
    assert_eq!(history["events"].as_array().unwrap().len(), 1);
    // A copied README link has no object in either library. Upgrade the
    // reader floor with the first committed version, then sync both ways.
    assert_eq!(c.json("GET", "/info", None)?["readSchema"], 2);
    let text = "![logo](assets/logo.png)";
    let linked = s.create("外部资源链接", text, &[])?;
    sync(&a, &s, &c)?;
    assert_eq!(c.json("GET", "/info", None)?["readSchema"], 3);
    sync(&b, &other, &c)?;
    let mut note = other.load(&linked)?;
    assert_eq!(note.body, text);
    note.title = "同步后修改标题".into();
    other.save_current(&mut note)?;
    sync(&b, &other, &c)?;
    sync(&a, &s, &c)?;
    let back = s.load(&linked)?;
    assert_eq!(back.title, note.title);
    assert_eq!(back.body, text);
    c.revoke()?;
    assert!(matches!(c.json("GET", "/info", None), Err(e) if e.starts_with("HTTP 401 ")));
    Ok(())
}

#[test]
#[ignore = "local upload throttled to about 2 Mbit/s for 36 seconds"]
fn slow_upload_survives_a_thirty_second_transfer() -> R<()> {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        time::{Duration, Instant},
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let len = 10 * 1024 * 1024;
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        let mut header = Vec::new();
        while !header.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            stream.read_exact(&mut byte).unwrap();
            header.push(byte[0]);
        }
        let mut data = [0; 65536];
        for _ in 0..len / data.len() {
            stream.read_exact(&mut data).unwrap();
            assert!(data.iter().all(|&b| b == 42));
            std::thread::sleep(Duration::from_millis(225));
        }
        stream
            .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
            .unwrap();
    });
    let start = Instant::now();
    let (status, _) = request(&origin, "PUT", "/v2/local", None, &vec![42; len], true)?;
    server.join().unwrap();
    assert_eq!(status, 204);
    assert!(start.elapsed() > Duration::from_secs(30));
    Ok(())
}
