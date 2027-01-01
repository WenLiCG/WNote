use super::*;
impl Notebook {
    fn panel_contents(&mut self, ui: &mut Ui<'_>, panel: Panel) -> R<(bool, Option<Panel>)> {
        let mut enter = false;
        let mut dismiss = ui.input().preedit.is_empty() && ui.take_key(Key::Escape);
        let mut next = None;
        let t = colors(ui);
        let heading = match &panel {
            Panel::Switcher => "切换标签页",
            Panel::TabActions(_) => "标签页",
            Panel::Format => "Markdown",
            Panel::Menu => "WNote",
            Panel::Cloud => "在线同步",
            Panel::KeepCloudCopies => "将冲突笔记保留为两份？",
            Panel::Directory(_) => "更换笔记库目录",
            Panel::Portable(_) => "从 Markdown 导出包恢复",
            Panel::WebLink(_) => "打开网页链接？",
            Panel::Busy => "正在处理笔记库",
            Panel::Conflict(_) => "磁盘和草稿都有修改",
            Panel::Recover(_) => "找回笔记文件",
            Panel::Note(_) => "笔记操作",
            Panel::Tag(_) => "标签操作",
            Panel::New => "新建笔记",
            Panel::Batch(kind, _) => kind.title(),
            Panel::Properties => "标题与标签",
            Panel::AddTag => "新建标签",
            Panel::Rename(_) => "重命名或移动标签",
            Panel::Remove(_) => "移除标签",
            Panel::Trash(_) => "移到回收站",
            Panel::Close if self.page().is_some_and(|p| p.path.is_some()) => "关闭前复制到笔记库？",
            Panel::ExitScratch => "退出前保存临时页吗？",
            Panel::Close => "保存修改吗？",
            Panel::OpenAs(_) => "选择打开方式",
            Panel::ChangeView(_) => "先保存当前修改？",
            Panel::HexJump => "转到字节偏移",
            Panel::About => concat!("WNote  ", env!("CARGO_PKG_VERSION")),
            Panel::Info(s, _) => s.as_str(),
            Panel::Error(_) => "操作未完成",
            Panel::Rescue(_) => "草稿写入失败，自动保存已暂停",
            Panel::ConfirmQuit => "放弃未写入的修改并退出？",
            Panel::Context => "编辑",
        };
        if !floating(&panel) {
            ui.row().h(28).w_fill().items_center().children(|ui| {
                ui.text(heading)
                    .text_color(t.text)
                    .font_semibold()
                    .text_size(17);
                ui.spacer();
                if !matches!(panel, Panel::Busy) && icon(ui, I::Close, "取消") {
                    dismiss = true;
                }
            });
        }
        let mut choice = |ui: &mut Ui<'_>, label: &str, i: I, tip: &str| {
            let click = item(ui, label, i, false, tip).clicked();
            if click {
                dismiss = true;
            }
            click
        };
        match &panel {
            Panel::OpenAs(path) => {
                let size = fs::metadata(path).map(|m| m.len()).unwrap_or_default();
                ui.text(path.file_name().unwrap_or_default().to_string_lossy())
                    .text_size(15)
                    .text_color(t.text)
                    .w_fill()
                    .truncate();
                caption(ui, &format!("{size} 字节 · 仅查看或编辑内容，不运行文件"));
                if files::is_image(path) && choice(ui, "图片预览", I::Image, "只读") {
                    self.open_as(path.clone(), OpenMode::Image)?;
                }
                if choice(ui, "以十六进制打开", I::Braces, "分页查看和编辑") {
                    self.open_as(path.clone(), OpenMode::Hex(0))?;
                }
                if choice(ui, "以文本打开", I::FileText, "必要时只读预览") {
                    self.open_as(path.clone(), OpenMode::Text)?;
                }
                choice(ui, "取消", I::Close, "Esc");
            }
            Panel::ChangeView(mode) => {
                caption(ui, "切换前需将修改保存到原文件，也可取消并继续编辑。");
                if choice(ui, "保存到原位置并切换", I::Save, "") {
                    self.save()?;
                    self.apply_view(*mode)?;
                }
                choice(ui, "取消", I::Close, "Esc");
            }
            Panel::HexJump => {
                enter |= ui
                    .text_input(&mut self.offset_input)
                    .placeholder("偏移量，例如 4096 或 0x1000")
                    .autofocus()
                    .w_fill()
                    .submitted();
                if let Some(f) = self.page().and_then(|p| p.file.as_ref()) {
                    caption(ui, &format!("文件大小 {} 字节，起始偏移为 0。", f.size()));
                }
                if !dismiss && (button(ui, "转到", I::ArrowRight, true) || enter) {
                    self.goto_offset()?;
                    dismiss = true;
                }
            }
            Panel::Switcher => {
                let mut activate = None;
                ui.list(self.session.pages.len())
                    .row_height(BUTTON)
                    .h((self.session.pages.len().min(10) as f32) * BUTTON)
                    .show(|ui, i| {
                        let page = &self.session.pages[i];
                        let active = i == self.session.active;
                        if item(
                            ui,
                            &page.title,
                            I::Hash,
                            active,
                            if active { "当前" } else { "" },
                        )
                        .clicked()
                        {
                            activate = Some(i);
                        }
                    });
                if let Some(i) = activate {
                    self.activate(i)?;
                    dismiss = true;
                }
            }
            Panel::TabActions(i) => {
                let i = *i;
                let page = self.session.pages.get(i).ok_or("标签页已关闭")?;
                if page.path.is_none() && !page.pinned && choice(ui, "固定为独立标签页", I::Pin, "")
                {
                    self.session.pages[i].pinned = true;
                    self.session_write()?;
                }
                if choice(ui, "关闭标签页", I::Close, "Ctrl+W") {
                    self.request_close(i)?;
                    if matches!(self.panel, Some(Panel::Close)) {
                        next = Some(Panel::Close);
                    }
                }
            }
            Panel::Format => {
                for (glyph, s, tip, cmd) in FORMATS {
                    if choice(ui, s, *glyph, tip) {
                        self.format_command(*cmd);
                    }
                }
            }
            Panel::Busy => {
                ui.text("正在核对文件和附件，请稍候。完成后会自动显示结果。")
                    .text_size(14)
                    .text_color(t.text)
                    .line_clamp(3);
                dismiss = false;
            }
            Panel::Portable(source) => {
                ui.text(source.display().to_string())
                    .text_size(14)
                    .text_color(t.text)
                    .line_clamp(3);
                ui.text("将在所选位置新建笔记库，恢复正文、标题、标签和附件。导出时包含的草稿将成为保存版。当前库和原导出包保持不变。")
                    .text_size(14).text_color(t.text).line_clamp(6);
                if choice(ui, "选择恢复位置", I::FolderOpen, "新建子目录") {
                    self.chrome.restore_source = Some(source.clone());
                    ui.show_file_dialog("restore-export", FileDialog::open_folder());
                }
                choice(ui, "取消", I::Close, "Esc");
            }
            Panel::WebLink(href) => {
                ui.text(href)
                    .text_size(14)
                    .text_color(t.text)
                    .line_clamp(7)
                    .tooltip(href);
                if choice(ui, "在浏览器打开", I::ExternalLink, "") {
                    crate::remote::open_http_link(href)?;
                }
                if choice(ui, "复制链接", I::Copy, "") {
                    ui.copy_text(href);
                }
                choice(ui, "取消", I::Close, "Esc");
            }
            Panel::Directory(dir) => {
                caption(ui, "当前目录");
                ui.text(self.root.display().to_string())
                    .text_size(14)
                    .text_color(t.text)
                    .w_fill()
                    .line_clamp(2);
                caption(
                    ui,
                    &format!(
                        "目标目录 · {} · {} 个 Markdown 文件",
                        if dir.existing {
                            "已有笔记库"
                        } else if dir.empty {
                            "空目录"
                        } else {
                            "本地目录"
                        },
                        dir.count
                    ),
                );
                ui.text(dir.path.display().to_string())
                    .text_size(14)
                    .text_color(t.text)
                    .w_fill()
                    .line_clamp(2);
                line(ui);
                if dir.empty {
                    if choice(ui, "复制整库到这里并切换", I::Copy, "含本机会话") {
                        self.change_directory(dir, directory::Operation::Copy)?;
                        next = Some(Panel::Busy);
                    }
                } else if (dir.count > 0 || dir.existing)
                    && choice(ui, "合并到当前库", I::FilePlus, "导入已保存的笔记")
                {
                    self.change_directory(dir, directory::Operation::Merge)?;
                    next = Some(Panel::Busy);
                }
                if choice(
                    ui,
                    if dir.empty {
                        "新建空库并切换"
                    } else {
                        "切换到此目录"
                    },
                    I::FolderOpen,
                    "保留原库",
                ) {
                    self.change_directory(dir, directory::Operation::Switch)?;
                    next = Some(Panel::Busy);
                }
                caption(
                    ui,
                    if self.directory.settings.is_some() {
                        "切换后，WNote 会记住新目录。"
                    } else {
                        "已指定启动目录，本次切换仅对当前会话生效。"
                    },
                );
                choice(ui, "取消", I::Close, "Esc");
            }
            Panel::Recover(id) => {
                let path = self.store.document_path(id)?;
                ui.text(path.display().to_string())
                    .text_size(14)
                    .text_color(t.text)
                    .w_fill()
                    .line_clamp(3);
                caption(ui, "文件缺失或无法读取，原有标签和草稿已保留。");
                if !files::present(&path)? {
                    if choice(ui, "恢复上次保存的正文", I::Undo, "从本地缓存恢复") {
                        self.recover_file(id, None)?;
                    }
                    if choice(ui, "从文件恢复副本", I::FolderOpen, "保留所选原件") {
                        self.directory.restore_id = Some(id.clone());
                        ui.show_file_dialog("recover", FileDialog::open_file());
                    }
                }
                if self.notes.iter().any(|n| &n.id == id && n.dirty)
                    && choice(ui, "查看保留的草稿", I::Edit, "")
                {
                    self.open_note(id.clone(), true)?;
                }
                if self.notes.iter().any(|n| &n.id == id && n.deleted) {
                    if choice(ui, "还原笔记记录", I::Undo, "保留缺失状态") {
                        self.trash(id, true)?;
                        self.scope = Scope::Missing;
                    }
                } else if choice(ui, "移到回收站", I::Trash, "保留缓存与附件") {
                    next = Some(Panel::Trash(id.clone()));
                }
                if choice(ui, "重新检查目录", I::Search, "F5") {
                    self.request_scan(ui)?;
                }
                choice(ui, "取消", I::Close, "Esc");
            }
            Panel::Conflict(id) => {
                let n = self
                    .notes
                    .iter()
                    .find(|n| &n.id == id)
                    .ok_or("找不到这篇笔记")?;
                ui.text(&n.title)
                    .text_size(15)
                    .text_color(t.text)
                    .w_fill()
                    .truncate();
                caption(ui, "磁盘文件保持原样，可将编辑中的草稿另存为新笔记。");
                if choice(ui, "保留两份", I::FilePlus, "草稿另存为新笔记") {
                    self.resolve_copy(id, true)?;
                }
                if choice(ui, "丢弃草稿，使用磁盘版本", I::Undo, "") {
                    self.resolve_copy(id, false)?;
                }
                choice(ui, "暂不处理", I::Close, "Esc");
            }
            Panel::Menu => {
                if choice(ui, "在线同步", I::Cloud, self.cloud.badge()) {
                    next = Some(Panel::Cloud);
                }
                if choice(ui, "整库备份", I::Database, "含回收站与附件") {
                    ui.show_file_dialog("backup", FileDialog::open_folder());
                }
                if choice(ui, "自动备份", I::FolderOpen, self.automatic_status()) {
                    self.open_automatic_folder()?;
                }
                if choice(ui, "查看本地库", I::HardDrive, "") {
                    reveal(&self.root.join(DB))?;
                }
                if choice(ui, "更换笔记库目录", I::FolderOpen, "") {
                    ui.show_file_dialog("library", FileDialog::open_folder());
                }
                if choice(ui, "刷新笔记库", I::Search, "F5") {
                    self.request_scan(ui)?;
                }
                line(ui);
                if choice(
                    ui,
                    "更换主题",
                    I::Palette,
                    self.session.workspace.mode.label(),
                ) {
                    self.cycle_theme(ui);
                }
                if choice(ui, "关于 WNote", I::Info, env!("CARGO_PKG_VERSION")) {
                    next = Some(Panel::About);
                }
                if choice(ui, "退出 WNote", I::LogOut, "Ctrl+Q") {
                    self.quit = true;
                }
            }
            Panel::Cloud => {
                if !dismiss {
                    let response = self.cloud_dialog(ui)?;
                    dismiss = response.0;
                    next = response.1;
                }
            }
            Panel::KeepCloudCopies => {
                caption(ui, "将所有有冲突的本机保存版另存为副本，再接收云端版本。");
                caption(ui, "未处理的草稿保持在本机。");
                if choice(ui, "保留两份", I::FilePlus, "") {
                    self.keep_cloud_copies()?;
                    next = Some(Panel::Cloud);
                }
                if choice(ui, "返回", I::ArrowRight, "Esc") {
                    next = Some(Panel::Cloud);
                }
            }
            Panel::Context => {
                if choice(ui, "复制", I::Copy, "Ctrl+C") {
                    self.editor.copy();
                }
                if !self.readonly {
                    if choice(ui, "剪切", I::Scissors, "Ctrl+X") {
                        self.editor.cut();
                    }
                    if choice(ui, "粘贴", I::Clipboard, "Ctrl+V") {
                        self.paste(ui)?;
                    }
                    if choice(ui, "撤销", I::Undo, "Ctrl+Z") {
                        self.editor.undo();
                    }
                }
                if choice(ui, "全选", I::FileText, "Ctrl+A") {
                    self.editor.select_all();
                }
            }
            Panel::Note(id) => {
                if self.cloud.connected() && choice(ui, "版本历史", I::History, "网页版") {
                    self.cloud.browse(Some(id))?;
                }
                if self.notes.iter().any(|n| &n.id == id && n.conflict)
                    && choice(ui, "处理版本冲突", I::Copy, "")
                {
                    next = Some(Panel::Conflict(id.clone()));
                }
                if choice(ui, "在新标签页中打开", I::FilePlus, "") {
                    self.open_note(id.clone(), true)?;
                }
                if choice(ui, "在资源管理器中显示", I::FileText, ".md") {
                    reveal(&self.store.document_path(id)?)?;
                }
                if choice(ui, "打开附件文件夹", I::FolderOpen, "") {
                    if self.root.join("assets").join(id).exists() {
                        let dir = files::asset_dir(&self.root, id)?;
                        explorer()?.arg(dir).spawn().map_err(|e| e.to_string())?;
                    } else {
                        next = Some(Panel::Info(
                            "附件".into(),
                            "这篇笔记还没有单独的附件文件夹。".into(),
                        ));
                    }
                }
                if self.notes.iter().any(|n| &n.id == id && n.deleted) {
                    if choice(ui, "还原笔记", I::Undo, "") {
                        self.trash(id, true)?;
                    }
                } else {
                    if choice(ui, "编辑标题与标签", I::Edit, "") {
                        self.open_note(id.clone(), false)?;
                        self.properties();
                        next = self.panel.clone();
                    }
                    if choice(ui, "移到回收站", I::Trash, "") {
                        next = Some(Panel::Trash(id.clone()));
                    }
                }
            }
            Panel::Tag(id) => {
                let t = self.tags.iter().find(|t| &t.id == id).ok_or("未找到标签")?;
                caption(ui, &t.path);
                if choice(ui, "新建子标签", I::Plus, "") {
                    self.title = format!("{}/", tag_input::escape(&t.path));
                    next = Some(Panel::AddTag);
                }
                if choice(ui, "重命名或移动", I::Edit, "") {
                    self.title = tag_input::escape(&t.path);
                    next = Some(Panel::Rename(id.clone()));
                }
                if choice(ui, "移除标签", I::Trash, "保留笔记") {
                    next = Some(Panel::Remove(id.clone()));
                }
            }
            Panel::Batch(kind, targets) => {
                dismiss |= self.batch_dialog(ui, *kind, targets, dismiss)?;
            }
            Panel::New | Panel::Properties | Panel::AddTag | Panel::Rename(_) => {
                let note = matches!(panel, Panel::New | Panel::Properties);
                if note {
                    if self.chrome.title_required && self.title.trim().is_empty() {
                        ui.text("请输入笔记标题")
                            .text_size(UI_FONT_SMALL)
                            .text_color(t.error);
                    } else {
                        caption(ui, "标题");
                    }
                } else {
                    caption(
                        ui,
                        if matches!(panel, Panel::AddTag) {
                            "用 / 分层，多个标签用分号分隔"
                        } else {
                            "完整标签路径，用 / 分层"
                        },
                    );
                    if let Panel::Rename(id) = &panel
                        && let Some(t) = self.tags.iter().find(|t| &t.id == id)
                    {
                        caption(ui, &format!("将连同子标签移动，涉及 {} 篇笔记", t.count));
                    }
                }
                let title_input = ui
                    .text_input(&mut self.title)
                    .placeholder(if note {
                        "笔记标题"
                    } else {
                        "工作/项目甲"
                    })
                    .autofocus()
                    .w_fill()
                    .response();
                enter |= title_input.submitted();
                if note {
                    caption(ui, "标签可留空，用 / 分层，多个标签用分号分隔");
                    enter |= ui
                        .text_input(&mut self.labels)
                        .placeholder("工作/项目甲; 学习/资料")
                        .w_fill()
                        .submitted();
                }
                let submit = ui.row().w_fill().gap(10).items_center().children(|ui| {
                    ui.spacer();
                    if button(ui, "取消", I::Close, false) {
                        dismiss = true;
                    }
                    button(
                        ui,
                        if matches!(panel, Panel::New | Panel::AddTag) {
                            "创建"
                        } else {
                            "确定"
                        },
                        I::Check,
                        true,
                    )
                });
                if !dismiss && (submit || enter) {
                    if note {
                        if self.title.trim().is_empty() {
                            self.chrome.title_required = true;
                            ui.focus(&title_input);
                            ui.request_repaint();
                            return Ok((false, None));
                        }
                        self.metadata(matches!(panel, Panel::New))?;
                    } else {
                        self.flush()?;
                        let paths = tag_input::parse(&self.title);
                        let ids = if let Panel::Rename(id) = &panel {
                            let [path] = paths.as_slice() else {
                                return Err("重命名时请输入一个完整标签路径".into());
                            };
                            self.store.move_tag(id, path)?;
                            vec![id.clone()]
                        } else {
                            self.store.create_tags(&paths)?
                        };
                        self.refresh()?;
                        let paths = ids
                            .iter()
                            .filter_map(|id| self.tags.iter().find(|t| &t.id == id))
                            .map(|t| t.path.clone())
                            .collect();
                        self.scope = Scope::Branch { paths, any: false };
                    }
                    dismiss = true;
                }
            }
            Panel::Remove(id) => {
                let t = self.tags.iter().find(|t| &t.id == id).ok_or("未找到标签")?;
                ui.text(format!(
                    "移除「{}」后子标签上移，{} 篇笔记仍会保留。",
                    t.path, t.count
                ))
                .text_size(14)
                .line_clamp(4);
                if choice(ui, "确认移除", I::Trash, "") {
                    self.flush()?;
                    self.store.delete_tag(id)?;
                    self.scope = Scope::All;
                    self.refresh()?;
                }
            }
            Panel::Trash(id) => {
                caption(ui, "将从所有标签下移除，可从回收站还原。");
                if choice(ui, "确认移到回收站", I::Trash, "") {
                    self.trash(id, false)?;
                }
            }
            Panel::Close if self.page().is_some_and(|p| p.path.is_some()) => {
                let page = self.page().unwrap();
                let editable_text = page.plain_text();
                let dirty = self.dirty();
                let missing = self.missing;
                ui.text(&page.title)
                    .text_size(15)
                    .text_color(t.text)
                    .w_fill()
                    .truncate();
                caption(
                    ui,
                    if missing {
                        "文件暂时无法打开。"
                    } else if dirty {
                        "有未保存的修改。直接收录不会改写原文件。"
                    } else {
                        "副本与原文件相互独立，原件保留在原位置。"
                    },
                );
                if !missing && dirty && !self.readonly {
                    if editable_text {
                        if choice(ui, "保存到原位置", I::Save, "再选择是否收录") {
                            self.save()?;
                            next = Some(Panel::Close);
                        }
                    } else if choice(ui, "保存到原位置并关闭", I::Save, "") {
                        self.save()?;
                        self.close(false)?;
                    }
                }
                if !missing
                    && editable_text
                    && choice(ui, "复制当前内容为笔记并关闭", I::FilePlus, "Markdown")
                {
                    self.collect_current()?;
                }
                if !missing
                    && !editable_text
                    && dirty
                    && choice(ui, "复制修改后的完整文件并关闭", I::Paperclip, "")
                {
                    self.collect_current()?;
                }
                if choice(
                    ui,
                    if dirty {
                        "丢弃修改，不复制并关闭"
                    } else {
                        "不复制，直接关闭"
                    },
                    I::Close,
                    "",
                ) {
                    self.close(true)?;
                }
                choice(ui, "取消", I::ArrowLeft, "Esc");
            }
            Panel::ExitScratch | Panel::Close if self.page().is_some_and(|p| p.scratch) => {
                caption(ui, &self.page().unwrap().title);
                let save = choice(ui, "保存", I::Save, "存到未分类");
                let discard = choice(ui, "不保存", I::Trash, "丢弃此页");
                choice(ui, "取消", I::ArrowLeft, "Esc");
                if save || discard {
                    if save {
                        self.save()?;
                    }
                    self.close(discard)?;
                    self.quit = matches!(panel, Panel::ExitScratch);
                }
            }
            Panel::ExitScratch => dismiss = true,
            Panel::Close => {
                if let Some(p) = self.page() {
                    caption(ui, &p.title);
                }
                if choice(ui, "保存并关闭", I::Save, "") {
                    self.save()?;
                    self.close(false)?;
                }
                if choice(ui, "不保存，丢弃本次修改", I::Trash, "") {
                    self.close(true)?;
                }
                choice(ui, "取消", I::Close, "Esc");
            }
            Panel::Rescue(s) => {
                ui.text(s).text_size(14).text_color(t.text).line_clamp(5);
                if choice(ui, "重试保存草稿", I::Save, "") {
                    self.flush()?;
                    self.notice("草稿已写入，自动保存已恢复");
                }
                if choice(ui, "复制当前正文", I::Copy, "") {
                    ui.copy_text(self.editor.text());
                    next = Some(Panel::Rescue(
                        "已请求复制，请粘贴到其他位置确认内容完整。".into(),
                    ));
                }
                if choice(ui, "导出当前正文副本", I::FolderOpen, "Markdown") {
                    ui.show_file_dialog("rescue", FileDialog::open_folder());
                }
                choice(ui, "继续编辑", I::Close, "Esc");
                if choice(ui, "仍要退出…", I::LogOut, "") {
                    next = Some(Panel::ConfirmQuit);
                }
            }
            Panel::ConfirmQuit => {
                ui.text("退出会丢失尚未写入磁盘的修改。请确认已复制或导出需要的内容。")
                    .text_size(14)
                    .text_color(t.text)
                    .line_clamp(4);
                if choice(ui, "返回抢救草稿", I::Undo, "") {
                    next = Some(Panel::Rescue("请先复制正文或导出副本。".into()));
                }
                if choice(ui, "放弃未写入的修改并退出", I::LogOut, "") {
                    ui.quit();
                }
            }
            Panel::About => {
                ui.text("本地 Markdown 笔记")
                    .text_size(14)
                    .text_color(t.text)
                    .tooltip(format_args!(
                        "Antheia 编辑器 · CPUI 窗口 · Winc {}",
                        &REVISION[..8]
                    ));
                if ui
                    .button(crate::remote::REPOSITORY)
                    .link()
                    .icon_end(I::ExternalLink)
                    .tooltip("在默认浏览器中打开 GitHub 仓库")
                    .clicked()
                {
                    crate::remote::open_repository()?;
                }
                ui.text(format_args!("当前库\n{}", self.root.display()))
                    .text_size(14)
                    .text_color(t.text)
                    .line_clamp(8);
                if button(ui, "知道了", I::Check, true) {
                    dismiss = true;
                }
            }
            Panel::Info(_, s) | Panel::Error(s) => {
                ui.text(s).text_size(14).text_color(t.text).line_clamp(12);
                if button(ui, "知道了", I::Check, true) {
                    dismiss = true;
                }
            }
        }
        Ok((dismiss, next))
    }

    pub(super) fn dialog(&mut self, ui: &mut Ui<'_>, panel: Panel) -> R {
        let t = colors(ui);
        let menu = floating(&panel);
        let width = if menu { 248. } else { 416. };
        let rows = match &panel {
            Panel::Format => 9,
            Panel::Menu => 9,
            Panel::Tag(_) => 4,
            Panel::Note(_) => 7,
            Panel::Switcher => self.session.pages.len().min(10),
            Panel::TabActions(_) => 2,
            _ => 5,
        };
        let (w, h) = ui.window_size();
        let (x, y) = match panel {
            Panel::Menu => (
                if self.session.workspace.hidden {
                    ISLAND_MARGIN * 2. + BUTTON
                } else {
                    ISLAND_MARGIN + self.session.workspace.width - SIDEBAR_GAP - width
                },
                ISLAND_MARGIN + TOP_BAR - 5.,
            ),
            Panel::Switcher => (
                self.chrome.anchor.0 + BUTTON / 2. - width,
                ISLAND_MARGIN + TOP_BAR - 5.,
            ),
            Panel::Format => (
                self.chrome.anchor.0 + BUTTON_SMALL / 2. - width,
                ISLAND_MARGIN + TOP_BAR + SIDEBAR_HEADER - 5.,
            ),
            _ => self.chrome.anchor,
        };
        let x = x.min(w - width - 6.).max(6.);
        let y = (y + 3.).min(h - (BUTTON + 2.) * rows as f32 - 26.).max(6.);
        let ((res, rect), scrim) = ui
            .overlay(Place::Fill)
            .fill()
            .when(menu, |s| s.pl(x).pt(y))
            .when(!menu, |s| s.center())
            .bg(t.text.alpha(if menu { 0.001 } else { 0.2 }))
            .children_with_response(|ui| {
                let (res, card) = ui
                    .column()
                    .w(width)
                    .p(if menu { 5 } else { 18 })
                    .gap(if menu { 2 } else { 10 })
                    .rounded(RADIUS_POPUP)
                    .bg(t.popup)
                    .border(1, t.edge)
                    .shadow_lg()
                    .children_with_response(|ui| self.panel_contents(ui, panel));
                (res, card.rect())
            });
        let (mut dismiss, next) = res?;
        if !self.busy()
            && scrim.clicked()
            && ui.pointer().is_some_and(|(x, y)| !rect.contains(x, y))
        {
            dismiss = true;
        }
        if dismiss {
            if matches!(self.panel, Some(Panel::Cloud)) {
                self.cloud.dismiss_login();
            }
            self.panel = next;
            if self.panel.is_none() && !self.chrome.focus_search {
                self.editor.focus();
            }
            ui.request_repaint();
        }
        Ok(())
    }
}
fn floating(p: &Panel) -> bool {
    matches!(
        p,
        Panel::Menu
            | Panel::Tag(_)
            | Panel::Note(_)
            | Panel::Context
            | Panel::TabActions(_)
            | Panel::Switcher
            | Panel::Format
    )
}
