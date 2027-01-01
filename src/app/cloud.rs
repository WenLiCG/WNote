//! Background device login and sync. Only the UI thread can enable a library.
use super::*;
use crate::{
    online,
    remote::{self, Client, Password},
    winc::{colors, controls::*},
};
use cpui::{IconName as I, Ui};
use std::thread::JoinHandle;

enum Reply {
    Login,
    Enabled(Client, Option<String>),
    Synced(online::Round),
}

// Closing the dialog drops the decision sender. The network thread then
// revokes its own grant, including responses that arrive after cancellation.
struct Login {
    incoming: mpsc::Receiver<Client>,
    confirm: mpsc::Sender<Option<Client>>,
    grant: Option<Client>,
}

pub(super) struct Cloud {
    client: Option<Client>,
    address: String,
    username: String,
    password: Password,
    relogin: bool,
    login: Option<Login>,
    account_job: bool,
    job: Option<JoinHandle<R<Reply>>>,
    applying: Option<crate::store::cloud::Applying>,
    next: Instant,
    paused: bool,
    error: bool,
    pending: usize,
    status: String,
}

impl Drop for Cloud {
    fn drop(&mut self) {
        self.login.take();
        if self.account_job
            && let Some(job) = self.job.take()
        {
            let _ = job.join();
        }
    }
}

impl Cloud {
    pub(super) fn open(root: &Path) -> Self {
        let saved = remote::load(root);
        let err = saved.as_ref().err().cloned();
        let (client, paused) = saved
            .ok()
            .flatten()
            .map_or((None, false), |(c, p)| (Some(c), p));
        let address = client
            .as_ref()
            .map(|c| c.origin.clone())
            .unwrap_or_default();
        Self {
            client,
            address,
            paused,
            username: String::new(),
            password: Password::default(),
            relogin: false,
            login: None,
            account_job: false,
            job: None,
            applying: None,
            next: Instant::now() + Duration::from_secs(3),
            pending: 0,
            error: err.is_some(),
            status: err.unwrap_or_default(),
        }
    }
    pub(super) fn badge(&self) -> &str {
        if self.grant().is_some() {
            "待确认"
        } else if self.applying.is_some() {
            "接收中"
        } else if self.job.is_some() {
            "连接中"
        } else if self.error {
            "需处理"
        } else if self.paused {
            "已暂停"
        } else if self.client.is_none() {
            "未开启"
        } else if self.pending > 0 {
            "待同步"
        } else {
            "已开启"
        }
    }
    pub(super) fn syncing(&self) -> bool {
        self.job.is_some() || self.applying.is_some()
    }
    pub(super) fn connected(&self) -> bool {
        self.client.is_some()
    }
    pub(super) fn soon(&mut self) {
        if self.connected() {
            self.next = Instant::now() + Duration::from_secs(1);
        }
    }
    pub(super) fn browse(&self, note: Option<&str>) -> R {
        let client = self.client.as_ref().ok_or("请先登录")?;
        remote::browse(&client.origin, note)
    }
    fn start(&mut self, task: impl FnOnce() -> R<Reply> + Send + 'static) -> R {
        if self.job.is_some() {
            return Err("已有同步任务在运行".into());
        }
        self.job = Some(
            std::thread::Builder::new()
                .name("wnote-network".into())
                .spawn(task)
                .map_err(|e| e.to_string())?,
        );
        self.error = false;
        Ok(())
    }
    fn grant(&self) -> Option<&Client> {
        self.login.as_ref()?.grant.as_ref()
    }

    pub(super) fn dismiss_login(&mut self) {
        if self.login.is_none()
            && self.username.is_empty()
            && self.password.0.capacity() == 0
            && !self.relogin
        {
            return;
        }
        self.password = Password::default();
        self.username.clear();
        self.relogin = false;
        if self.login.take().is_some() {
            self.status.clear();
        }
        if let Some(client) = &self.client {
            self.address.clone_from(&client.origin);
        }
    }

    fn sign_in(&mut self, root: PathBuf) -> R {
        let password = std::mem::take(&mut self.password);
        self.address = self
            .address
            .trim()
            .trim_end_matches('/')
            .to_ascii_lowercase();
        let origin = self.address.clone();
        let username = self.username.trim().to_owned();
        if username.is_empty() || password.0.is_empty() {
            return Err("请填写账户和密码。".into());
        }
        if self.client.as_ref().is_some_and(|c| c.origin != origin) {
            return Err("请使用此笔记库原来的服务网址。".into());
        }
        let (send, incoming) = mpsc::channel();
        let (confirm, decision) = mpsc::channel::<Option<Client>>();
        self.start(move || {
            let grant = remote::login(&origin, &username, password)?;
            if send.send(grant.clone()).is_err() {
                grant.revoke()?;
            } else {
                match decision.recv() {
                    Ok(previous) => {
                        // Initial indexing and queue construction can cover the
                        // whole library. The old grant remains active until both
                        // the binding and this device's credentials are durable.
                        let file = root.join(DB);
                        if let Err(e) = files::regular(&file, false)
                            .and_then(|_| Store::open_deferred(&file))
                            .and_then(|db| db.enable_sync(&grant.library))
                            .and_then(|_| remote::remember(&root, &grant, false))
                        {
                            let _ = grant.revoke();
                            return Err(e);
                        }
                        let warning = previous
                            .filter(|old| !grant.same_device(old))
                            .and_then(|old| old.revoke().err());
                        return Ok(Reply::Enabled(grant, warning));
                    }
                    Err(_) => grant.revoke()?,
                }
            }
            Ok(Reply::Login)
        })?;
        self.login = Some(Login {
            incoming,
            confirm,
            grant: None,
        });
        self.account_job = true;
        self.status = "正在登录…".into();
        Ok(())
    }

    fn receive_login(&mut self) -> R {
        if let Some(login) = &mut self.login
            && login.grant.is_none()
            && let Ok(grant) = login.incoming.try_recv()
        {
            if self
                .client
                .as_ref()
                .is_some_and(|c| c.library != grant.library || c.origin != grant.origin)
            {
                self.dismiss_login();
                return Err("此账户对应另一笔记库，已保留原有连接，未上传内容。".into());
            }
            login.grant = Some(grant);
            self.status = "登录成功，请确认要同步的笔记库。".into();
        }
        Ok(())
    }

    fn login_form(&mut self, ui: &mut Ui<'_>, root: &Path) {
        caption(ui, "网址");
        ui.text_input(&mut self.address)
            .placeholder("https://wnote.example.com")
            .autofocus()
            .w_fill();
        caption(ui, "账户");
        ui.text_input(&mut self.username)
            .placeholder("与网页版相同")
            .w_fill();
        caption(ui, "密码");
        let enter = ui
            .text_input(&mut self.password.0)
            .password()
            .placeholder("密码仅用于本次登录")
            .w_fill()
            .submitted();
        ui.row().w_fill().items_center().children(|ui| {
            if button(ui, "登录", I::Cloud, true) || enter {
                if let Err(e) = self.sign_in(root.to_owned()) {
                    self.trouble(e);
                }
                ui.request_repaint();
            }
            if self.relogin && button(ui, "返回", I::Close, false) {
                self.dismiss_login();
                self.status.clear();
                self.error = false;
                ui.request_repaint();
            }
        });
    }
    fn trouble(&mut self, err: String) {
        if self.client.is_some() && (err.starts_with("HTTP 401") || err.starts_with("HTTP 403")) {
            self.paused = true;
            self.status = "设备授权已失效，请重新登录。".into();
        } else {
            self.status = err;
        }
        self.error = true;
        self.next = Instant::now() + Duration::from_secs(60);
    }
}

impl Notebook {
    pub(super) fn cloud_frame(&mut self, ui: &mut Ui<'_>) {
        if !matches!(self.panel, Some(Panel::Cloud)) {
            self.cloud.dismiss_login();
        }
        // A form edits the state the user saw when it opened. Do not apply a
        // newer cloud snapshot behind it, even if the network job has finished.
        if self.busy()
            || self.save_failed
            || self.editor.composing()
            || matches!(
                self.panel,
                Some(
                    Panel::Properties
                        | Panel::New
                        | Panel::Rename(_)
                        | Panel::Remove(_)
                        | Panel::AddTag
                        | Panel::Trash(_)
                        | Panel::Batch(..)
                        | Panel::Conflict(_)
                )
            )
        {
            return;
        }
        if let Err(err) = self.cloud_step() {
            let warn = !self.cloud.error;
            self.cloud.trouble(err);
            if warn {
                self.notice("同步未完成，请查看「在线同步」");
            }
        }
        let c = &self.cloud;
        if c.applying.is_some() {
            ui.request_repaint();
        } else if c.job.is_some() && c.grant().is_none() {
            ui.request_repaint_after(Duration::from_millis(180));
        } else if c.connected() && !c.paused {
            ui.request_repaint_after(
                c.next
                    .saturating_duration_since(Instant::now())
                    .max(Duration::from_millis(300)),
            );
        }
    }

    fn cloud_step(&mut self) -> R {
        self.cloud.receive_login()?;
        if let Some(mut pending) = self.cloud.applying.take() {
            self.before_switch()?;
            let active = self.note.as_ref().map(|n| n.id.as_str());
            let (done, refresh) = self.store.apply_slice(&mut pending, active)?;
            if self.store.sync_changed() && (done || refresh) {
                self.refresh()?;
                if !self.dirty() && self.note.is_some() {
                    self.load_page(false);
                }
            }
            if done {
                self.cloud.pending = self.store.sync_pending()?;
                self.cloud.status = self.store.finish_apply(pending)?;
                self.cloud.next = Instant::now()
                    + Duration::from_secs(if self.cloud.pending > 0 { 4 } else { 30 });
            } else {
                self.cloud.applying = Some(pending);
            }
            return Ok(());
        }
        if let Some(job) = &self.cloud.job {
            if !job.is_finished() {
                return Ok(());
            }
            let job = self.cloud.job.take().unwrap();
            self.cloud.account_job = false;
            self.cloud.login.take();
            let reply = job.join().map_err(|_| "同步线程意外停止")?;
            if self.cloud.paused && reply.as_ref().err().is_some_and(|e| e == remote::PAUSED) {
                self.cloud.status = remote::PAUSED.into();
                return Ok(());
            }
            let reply = reply?;
            match reply {
                Reply::Login => {}
                Reply::Enabled(client, warning) => {
                    self.cloud.client = Some(client);
                    self.cloud.paused = false;
                    self.cloud.next = Instant::now();
                    self.cloud.status = "正在核对笔记…".into();
                    self.refresh()?;
                    if let Some(reason) = warning {
                        return Err(reason);
                    }
                }
                Reply::Synced(round) => {
                    self.before_switch()?;
                    self.cloud.applying = Some(self.store.start_apply(round)?);
                    if self.store.sync_changed() {
                        self.refresh()?;
                    }
                }
            }
            return Ok(());
        }
        if Instant::now() < self.cloud.next {
            return Ok(());
        }
        if !self.cloud.paused
            && !self.directory.checking
            && let Some(c) = self.cloud.client.clone()
        {
            let db = self.root.join(DB);
            self.cloud.pending = self.store.sync_pending()?;
            self.cloud
                .start(move || online::run(&db, &c).map(Reply::Synced))?;
        }
        Ok(())
    }
    pub(super) fn keep_cloud_copies(&mut self) -> R {
        if self.cloud.syncing() {
            return Err("请等待本轮同步结束".into());
        }
        self.before_switch()?;
        let count = self.store.keep_sync_copies()?;
        self.refresh()?;
        self.cloud.status = format!("已另存 {count} 篇本机副本");
        self.cloud.next = Instant::now();
        Ok(())
    }

    fn enable_login(&mut self) -> R {
        self.flush()?;
        let login = self
            .cloud
            .login
            .take()
            .filter(|l| l.grant.is_some())
            .ok_or("请先登录")?;
        login
            .confirm
            .send(self.cloud.client.clone())
            .map_err(|_| "登录任务已结束，请重试。")?;
        self.cloud.username.clear();
        self.cloud.relogin = false;
        self.cloud.status = "正在后台核对笔记并启用同步…".into();
        Ok(())
    }

    pub(super) fn cloud_dialog(&mut self, ui: &mut Ui<'_>) -> R<(bool, Option<Panel>)> {
        let c = &mut self.cloud;
        let t = colors(ui);
        let keep = (false, None);
        if !c.status.is_empty() {
            ui.text(&c.status)
                .text_size(14)
                .text_color(if c.error { t.error } else { t.text })
                .w_fill();
        }
        if let Some(client) = c.grant() {
            caption(ui, &client.origin);
            caption(ui, &format!("账户 · {}", c.username.trim()));
            caption(ui, &format!("本机 {} 篇记录，含回收站。", self.notes.len()));
            caption(ui, "将与以上账户双向同步保存版、标签和附件。");
            caption(ui, "草稿仅在本机。首次使用建议先做整库备份。");
            if button(ui, "确认启用同步", I::Check, true) {
                self.enable_login()?;
                ui.request_repaint();
            } else if button(ui, "取消", I::Close, false) {
                c.dismiss_login();
                ui.request_repaint();
            }
            return Ok(keep);
        }
        if c.account_job {
            if c.login.is_some() && button(ui, "取消登录", I::Close, false) {
                c.dismiss_login();
                ui.request_repaint();
            } else if c.login.is_none() && c.status.is_empty() {
                caption(ui, "正在结束登录…");
            }
            return Ok(keep);
        }
        if c.relogin || !c.connected() {
            c.login_form(ui, &self.root);
            return Ok(keep);
        }
        if let Some(client) = c.client.as_ref() {
            caption(ui, &client.origin);
            let count = self.store.sync_pending()?;
            caption(ui, &format!("{}   ·   {} 项待同步", c.badge(), count));
            if c.job.is_some() && !c.paused && button(ui, "暂停后续同步", I::Pause, false) {
                remote::remember(&self.root, client, true)?;
                client.set_paused(true);
                c.paused = true;
                c.status = "当前请求结束后暂停，已保存内容保留在本机。".into();
                ui.request_repaint();
            }
            if !c.syncing() {
                if !c.paused && button(ui, "立即同步", I::Refresh, true) {
                    c.next = Instant::now();
                    c.status = "正在核对笔记…".into();
                    ui.request_repaint();
                }
                if button(
                    ui,
                    if c.paused {
                        "继续自动同步"
                    } else {
                        "暂停自动同步"
                    },
                    if c.paused { I::Play } else { I::Pause },
                    false,
                ) {
                    remote::remember(&self.root, client, !c.paused)?;
                    c.paused = !c.paused;
                    client.set_paused(c.paused);
                    c.next = Instant::now();
                    ui.request_repaint();
                }
                if self.store.has_tag_conflict()? {
                    caption(
                        ui,
                        "两端都改了标签。以下选择只针对冲突标签的名称、位置和删除状态。",
                    );
                    let local = button(ui, "保留本机冲突标签", I::HardDrive, false);
                    if local || button(ui, "采用云端冲突标签", I::Cloud, false) {
                        self.before_switch()?;
                        self.store.resolve_sync_tags(local)?;
                        self.refresh()?;
                        self.cloud.next = Instant::now();
                        self.cloud.error = false;
                        self.cloud.status = "已处理标签冲突，等待同步。".into();
                        ui.request_repaint();
                        return Ok(keep);
                    }
                } else if let Some((generation, id, reason)) = self.store.refused_save()? {
                    caption(ui, &reason);
                    if id != crate::store::cloud::TREE {
                        caption(ui, "修改并保存后会上传新版，原版留在本机。");
                        if button(ui, "查看这篇笔记", I::FileText, false) {
                            self.open_note(id, true)?;
                            return Ok((true, None));
                        }
                        if button(ui, "跳过此版，仅留本机", I::Pause, false) {
                            self.store.skip_refused_save(generation)?;
                            c.status = "已跳过此版，修改并重新保存后继续上传。".into();
                            c.error = false;
                            c.next = Instant::now();
                            ui.request_repaint();
                        }
                    }
                }
                if count > 0 && button(ui, "处理冲突，保留两份", I::FilePlus, false) {
                    return Ok((true, Some(Panel::KeepCloudCopies)));
                }
                if c.paused && button(ui, "重新登录", I::Refresh, false) {
                    // Keep the existing token available until its replacement is saved.
                    c.relogin = true;
                    c.status.clear();
                    c.error = false;
                    ui.request_repaint();
                    return Ok(keep);
                }
            }
            if button(ui, "打开网页版", I::ExternalLink, false) {
                c.browse(None)?;
            }
            if let Some(n) = self.note.as_ref()
                && button(ui, "查看当前笔记的版本历史", I::History, false)
            {
                c.browse(Some(&n.id))?;
            }
        }
        Ok(keep)
    }
}

#[cfg(test)]
mod tests;
