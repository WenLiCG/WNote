use super::*;
use crate::app::tests::{Sandbox, snapshot};

fn device(library: &str) -> Client {
    serde_json::from_value(serde_json::json!({
        "origin":"https://example.invalid","library":library,"token":"a".repeat(64)
    }))
    .unwrap()
}

fn offer(cloud: &mut Cloud, client: Client) -> mpsc::Receiver<Option<Client>> {
    let (send, incoming) = mpsc::channel();
    let (confirm, decision) = mpsc::channel();
    send.send(client).ok().unwrap();
    cloud.login = Some(Login {
        incoming,
        confirm,
        grant: None,
    });
    decision
}

#[test]
fn credentials_are_dismissed_and_replacing_a_device_cannot_change_libraries() -> R {
    let sandbox = Sandbox::new();
    let mut nb = sandbox.open();
    let c = &mut nb.cloud;
    c.username = "admin".into();
    c.password.0 = " sample ".into();
    c.dismiss_login();
    assert!(c.password.0.is_empty() && c.username.is_empty());
    let grant = offer(c, device(&"0".repeat(26)));
    c.receive_login()?;
    assert!(c.grant().is_some() && !c.connected());
    c.dismiss_login();
    assert!(grant.recv().is_err() && c.grant().is_none());
    c.client = Some(device(&"0".repeat(26)));
    c.paused = true;
    c.relogin = true;
    let refused = offer(c, device(&"1".repeat(26)));
    assert!(c.receive_login().is_err());
    assert!(refused.recv().is_err());
    assert!(c.paused && !c.relogin && c.connected());
    assert_eq!(c.client.as_ref().unwrap().library, "0".repeat(26));
    assert!(!c.syncing());
    Ok(())
}

#[test]
fn escape_clears_login_and_never_enables_a_pending_grant() -> R {
    let sandbox = Sandbox::new();
    let mut nb = sandbox.open();
    nb.close(false)?;
    nb.panel = Some(Panel::Cloud);
    nb.cloud.address = "https://example.invalid".into();
    nb.cloud.username = "admin".into();
    nb.cloud.password.0 = "测试密码".into();
    let mut target = cpui::Offscreen::with_fonts(840., 560., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    snapshot(&target, "cloud-login.png");
    ctx.input.keys.push(cpui::Key::Escape);
    ctx.frame(&mut target, &mut nb);
    assert!(nb.panel.is_none() && nb.cloud.password.0.is_empty());

    nb.panel = Some(Panel::Cloud);
    nb.cloud.username = "admin".into();
    let revoked = offer(&mut nb.cloud, device(&"0".repeat(26)));
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert!(nb.cloud.grant().is_some());
    snapshot(&target, "cloud-confirm.png");
    ctx.input.keys.push(cpui::Key::Escape);
    ctx.frame(&mut target, &mut nb);
    assert!(revoked.recv().is_err() && !nb.cloud.connected());
    assert_eq!(nb.store.sync_pending()?, 0);
    Ok(())
}

#[test]
fn password_edits_cannot_be_copied_or_recovered_by_undo() {
    struct Field(String);
    impl cpui::App for Field {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            ui.text_input(&mut self.0).autofocus().password().w_fill();
        }
    }
    let mut field = Field(String::new());
    let mut target = cpui::Offscreen::with_fonts(390., 100., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    for _ in 0..3 {
        ctx.frame(&mut target, &mut field);
    }
    ctx.input.text.push_str(" 口令 ");
    ctx.frame(&mut target, &mut field);
    assert!(field.0 == " 口令 ");
    for key in [
        cpui::Key::SelectAll,
        cpui::Key::Copy,
        cpui::Key::Backspace,
        cpui::Key::Undo,
    ] {
        ctx.input.keys.push(key);
        assert!(ctx.frame(&mut target, &mut field).clipboard.is_none());
    }
    assert!(field.0.is_empty());
}
