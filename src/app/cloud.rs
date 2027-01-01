//! Background device pairing and sync. All editor and note changes run on the UI thread.
use super::*;
use crate::{
    online,
    remote::{self, Client, Pair},
    winc::{colors, controls::*},
};
use cpui::{IconName as I, Ui};
use std::{
    thread::JoinHandle,
    time::{SystemTime, UNIX_EPOCH},
};

enum Reply {
    Requested(Pair),
    Polled(R<Option<Client>>),
    Synced(online::Round),
}

pub(super) struct Cloud {
    client: Option<Client>,
    address: String,
    pair: Option<Pair>,
    copied_until: Option<Instant>,
    approved: Option<Client>,
    job: Option<JoinHandle<R<Reply>>>,
    next: Instant,
    paused: bool,
    error: bool,
    pending: usize,
    status: String,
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
            pair: None,
            copied_until: None,
            approved: None,
            job: None,
            next: Instant::now() + Duration::from_secs(3),
            pending: 0,
            error: err.is_some(),
            status: err.unwrap_or_default(),
        }
    }
    pub(super) fn badge(&self) -> &str {
        if self.pair.is_some() {
            "待批准"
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
    pub(super) fn paired(&self) -> bool {
        self.client.is_some()
    }
    pub(super) fn soon(&mut self) {
        if self.paired() {
            self.next = Instant::now() + Duration::from_secs(1);
        }
    }
    pub(super) fn browse(&self, note: Option<&str>) -> R {
        remote::browse(&self.address, note, self.pair.is_some())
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
    fn polled(&mut self, result: R<Option<Client>>) -> R {
        // A cancelled poll can still finish on the network thread. Its handle
        // stays occupied until joined, so a new request cannot inherit its reply.
        let Some(pair) = &self.pair else {
            return Ok(());
        };
        match result {
            Ok(None) => {
                self.next = Instant::now() + Duration::from_secs(pair.interval_sec.clamp(1, 60));
                self.status = "等待网页批准配对…".into();
            }
            Ok(Some(client)) => {
                self.pair = None;
                self.approved = Some(client);
                self.status = "设备已获授权，请核对笔记库后再开始同步。".into();
            }
            Err(err) if err.starts_with("HTTP 410 ") => {
                self.pair = None;
                return Err("配对申请已失效，请重新获取配对码。".into());
            }
            Err(err) => return Err(err),
        }
        Ok(())
    }
    fn pair_controls(&mut self, ui: &mut Ui<'_>) -> R {
        let Some(pair) = &self.pair else {
            return Ok(());
        };
        let t = colors(ui);
        ui.row().h(40).w_fill().items_center().children(|ui| {
            ui.text(&pair.user_code)
                .text_size(26)
                .font_semibold()
                .text_color(t.text);
            ui.spacer();
            let copied = self
                .copied_until
                .is_some_and(|until| Instant::now() < until);
            let (label, icon) = if copied {
                ("已复制配对码", I::Check)
            } else {
                ("复制配对码", I::Copy)
            };
            if button(ui, label, icon, false) {
                ui.copy_text(&pair.user_code);
                let delay = Duration::from_secs(3);
                self.copied_until = Some(Instant::now() + delay);
                ui.request_repaint();
                ui.request_repaint_after(delay);
            }
        });
        ui.row().w_fill().items_center().children(|ui| {
            if button(ui, "打开网页版", I::ExternalLink, true) {
                self.browse(None)?;
            }
            ui.spacer();
            if button(ui, "取消配对", I::Close, false) {
                self.pair = None;
                self.error = false;
                self.status = "本机已取消配对，请勿批准原配对码。".into();
                ui.request_repaint();
            }
            Ok(())
        })
    }
    fn trouble(&mut self, err: String) {
        if self.client.is_some() && (err.starts_with("HTTP 401") || err.starts_with("HTTP 403")) {
            self.paused = true;
            self.status = "设备授权已失效，请重新配对。".into();
        } else {
            self.status = err;
        }
        self.error = true;
        self.next = Instant::now() + Duration::from_secs(60);
    }
}

impl Notebook {
    pub(super) fn cloud_frame(&mut self, ui: &mut Ui<'_>) {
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
        if c.job.is_some() {
            ui.request_repaint_after(Duration::from_millis(180));
        } else if c.pair.is_some() || (c.paired() && !c.paused) {
            ui.request_repaint_after(
                c.next
                    .saturating_duration_since(Instant::now())
                    .max(Duration::from_millis(300)),
            );
        }
    }

    fn cloud_step(&mut self) -> R {
        if let Some(job) = &self.cloud.job {
            if !job.is_finished() {
                return Ok(());
            }
            let job = self.cloud.job.take().unwrap();
            let reply = job.join().map_err(|_| "同步线程意外停止")??;
            match reply {
                Reply::Requested(p) => {
                    self.cloud.copied_until = None;
                    self.cloud.pair = Some(p);
                    self.cloud.polled(Ok(None))?;
                }
                Reply::Polled(result) => {
                    self.cloud.polled(result)?;
                    if self.cloud.approved.is_some() && self.panel.is_none() {
                        self.notice("配对已获批准，请在在线同步中确认启用");
                    }
                }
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
        if let Some(p) = self.cloud.pair.clone() {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            if now >= u128::from(p.expires_at) {
                self.cloud.pair = None;
                return Err("配对码已过期，请重新申请。".into());
            }
            let origin = self.cloud.address.clone();
            self.cloud
                .start(move || Ok(Reply::Polled(remote::poll(&origin, &p))))?;
        } else if !self.cloud.paused
            && !self.directory.checking
            && self.cloud.approved.is_none()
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
        if let Some(client) = c.approved.as_ref() {
            caption(ui, &client.origin);
            caption(ui, &format!("本机 {} 篇记录，含回收站。", self.notes.len()));
            caption(ui, "将与这个私人服务双向同步保存版、标签和附件。");
            caption(ui, "草稿仅在本机。首次使用建议先做整库备份。");
            if button(ui, "确认启用同步", I::Check, true) {
                self.flush()?;
                let client = self.cloud.approved.as_ref().unwrap();
                self.store.enable_sync(&client.library)?;
                remote::remember(&self.root, client, false)?;
                self.cloud.client = self.cloud.approved.take();
                self.cloud.paused = false;
                self.cloud.status = "正在核对笔记…".into();
                self.cloud.next = Instant::now();
                ui.request_repaint();
            } else if button(ui, "取消", I::Close, false) {
                self.cloud.approved = None;
                self.cloud.status.clear();
            }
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
                if c.paused && button(ui, "重新配对", I::Refresh, false) {
                    // Keep existing credentials paused on disk until the new grant is confirmed.
                    c.client = None;
                    c.status.clear();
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
        } else if c.pair.is_some() {
            caption(ui, "请用部署时设置的网页访问密钥（OWNER_KEY）登录。");
            caption(ui, "登录后，在「设备与配对」中核对并批准下方配对码。");
            c.pair_controls(ui)?;
        } else if c.job.is_some() {
            if c.status.is_empty() {
                caption(ui, "正在连接服务…");
            }
        } else {
            caption(ui, "填写自己部署的 WNote 网页地址");
            let enter = ui
                .text_input(&mut c.address)
                .placeholder("https://wnote.example.com")
                .autofocus()
                .w_fill()
                .submitted();
            caption(ui, "在网页中批准这台设备后，还需在本机确认开启同步。");
            if button(ui, "获取配对码", I::Cloud, true) || enter {
                c.address = c.address.trim().trim_end_matches('/').to_lowercase();
                let origin = c.address.clone();
                c.status.clear();
                c.start(move || remote::begin(&origin).map(Reply::Requested))?;
                ui.request_repaint();
            }
        }
        Ok(keep)
    }
}

#[cfg(test)]
mod tests;
