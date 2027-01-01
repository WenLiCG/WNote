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
            next: Instant::now() + Duration::from_secs(3),
            pending: 0,
            error: err.is_some(),
            status: err.unwrap_or_default(),
        }
    }
    pub(super) fn badge(&self) -> &str {
        if self.grant().is_some() {
            "待确认"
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
        self.job.is_some()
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

    fn sign_in(&mut self) -> R {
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
                    Ok(Some(old)) if !grant.same_device(&old) => old.revoke()?,
                    Ok(_) => {}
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

    fn login_form(&mut self, ui: &mut Ui<'_>) {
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
                if let Err(e) = self.sign_in() {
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
        if c.job.is_some() && c.grant().is_none() {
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
        if let Some(job) = &self.cloud.job {
            if !job.is_finished() {
                return Ok(());
            }
            let job = self.cloud.job.take().unwrap();
            self.cloud.account_job = false;
            self.cloud.login.take();
            let reply = job.join().map_err(|_| "同步线程意外停止")??;
            match reply {
                Reply::Login => {}
                Reply::Synced(round) => {
                    self.before_switch()?;
                    let result = self.store.apply_sync(round);
                    if self.store.sync_changed() {
                        self.refresh()?;
                        if !self.dirty() && self.note.is_some() {
                            self.load_page(false);
                        }
                    }
                    self.cloud.pending = self.store.sync_pending()?;
                    let message = result?;
                    self.cloud.status = message;
                    self.cloud.next = Instant::now()
                        + Duration::from_secs(if self.cloud.pending > 0 { 4 } else { 30 });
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
        let grant = self.cloud.grant().ok_or("请先登录")?;
        self.store.enable_sync(&grant.library)?;
        remote::remember(&self.root, grant, false)?;
        let login = self.cloud.login.take().unwrap();
        let previous = self.cloud.client.replace(login.grant.unwrap());
        let _ = login.confirm.send(previous);
        self.cloud.username.clear();
        self.cloud.relogin = false;
        self.cloud.paused = false;
        self.cloud.status = "正在核对笔记…".into();
        self.cloud.next = Instant::now();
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
            c.login_form(ui);
            return Ok(keep);
        }
        if let Some(client) = c.client.as_ref() {
            caption(ui, &client.origin);
            let count = self.store.sync_pending()?;
            caption(ui, &format!("{}   ·   {} 项待同步", c.badge(), count));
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
                    c.next = Instant::now();
                    ui.request_repaint();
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
