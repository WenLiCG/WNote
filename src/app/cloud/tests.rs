use super::*;

struct PairDialog(Cloud);

impl cpui::App for PairDialog {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.column().w(380).gap(10).children(|ui| {
            self.0.pair_controls(ui).unwrap();
        });
    }
}

fn pending() -> PairDialog {
    let mut cloud = Cloud::open(&env::temp_dir().join(ulid::Ulid::new().to_string()));
    cloud.pair = Some(
        serde_json::from_value(serde_json::json!({
            "userCode":"012345ABCD", "deviceCode":"0".repeat(64),
            "intervalSec":2, "expiresAt":u64::MAX
        }))
        .unwrap(),
    );
    cloud.polled(Ok(None)).unwrap();
    PairDialog(cloud)
}

#[test]
fn pending_dialog_is_stable_in_the_workspace() -> R {
    use crate::app::tests::{Sandbox, snapshot};
    let d = Sandbox::new();
    let mut nb = d.open();
    // No blinking text caret behind the dialog when comparing the whole frame.
    nb.close(false)?;
    nb.cloud = pending().0;
    nb.cloud.next = Instant::now() + Duration::from_secs(120);
    nb.panel = Some(Panel::Cloud);
    let mut target = cpui::Offscreen::with_fonts(840., 560., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    snapshot(&target, "pairing.png");
    let before = target.snapshot().pixels.clone();
    let (send, recv) = mpsc::channel();
    nb.cloud.start(move || {
        let _ = recv.recv();
        Ok(Reply::Polled(Ok(None)))
    })?;
    target.invalidate();
    ctx.frame(&mut target, &mut nb);
    snapshot(&target, "pairing-poll.png");
    assert!(before == target.snapshot().pixels);
    send.send(()).unwrap();
    nb.cloud.job.take().unwrap().join().unwrap()?;
    Ok(())
}

#[test]
fn polling_keeps_controls_visible_and_cancellation_rejects_late_approval() -> R {
    let mut dialog = pending();
    let mut target = cpui::Offscreen::with_fonts(390., 100., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    for _ in 0..3 {
        ctx.frame(&mut target, &mut dialog);
    }
    let waiting = target.snapshot().pixels.clone();
    let (release, pending) = mpsc::channel();
    dialog.0.start(move || {
        let grant = pending.recv().unwrap();
        Ok(Reply::Polled(Ok(Some(grant))))
    })?;
    target.invalidate();
    ctx.frame(&mut target, &mut dialog);
    assert!(waiting == target.snapshot().pixels);
    assert_eq!(dialog.0.badge(), "待批准");
    let mut click = |dialog: &mut PairDialog, y| {
        ctx.input.pointer = Some((330., y));
        ctx.frame(&mut target, dialog);
        ctx.input.pressed = true;
        ctx.input.down = true;
        ctx.frame(&mut target, dialog);
        ctx.input.released = true;
        ctx.input.down = false;
        ctx.frame(&mut target, dialog).clipboard
    };
    // Offscreen frames expose the clipboard request without writing to Windows.
    assert_eq!(click(&mut dialog, 20.).as_deref(), Some("012345ABCD"));
    assert!(dialog.0.copied_until.is_some());
    assert!(click(&mut dialog, 65.).is_none());
    assert!(dialog.0.pair.is_none() && dialog.0.syncing());
    let grant = serde_json::from_value(serde_json::json!({
        "origin":"https://example.invalid","library":"0".repeat(26),"token":""
    }))
    .unwrap();
    release.send(grant).unwrap();
    let Reply::Polled(result) = dialog.0.job.take().unwrap().join().unwrap()? else {
        panic!("expected a pairing reply")
    };
    dialog.0.polled(result)?;
    dialog.0.polled(Err("HTTP 410 pair_expired".into()))?;
    assert!(dialog.0.approved.is_none() && !dialog.0.paired() && dialog.0.pair.is_none());
    Ok(())
}

#[test]
fn server_expiry_ends_pairing_without_another_retry() {
    let mut dialog = pending();
    assert!(
        dialog
            .0
            .polled(Err("HTTP 410 pair_expired".into()))
            .is_err()
    );
    assert!(dialog.0.pair.is_none());
}
