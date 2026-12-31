use super::*;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq)]
pub(in crate::app) enum Batch {
    Tag,
    Export,
    Trash,
    Restore,
}

impl Batch {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Tag => "批量添加标签",
            Self::Export => "导出所选笔记",
            Self::Trash => "批量移到回收站",
            Self::Restore => "批量还原笔记",
        }
    }

    fn action(self) -> (I, &'static str) {
        match self {
            Self::Tag => (I::Tag, "加标签"),
            Self::Export => (I::Download, "导出"),
            Self::Trash => (I::Trash, "移入"),
            Self::Restore => (I::Undo, "还原"),
        }
    }

    pub(super) fn tool(self, ui: &mut Ui<'_>, width: f32) -> bool {
        let (glyph, label) = self.action();
        if width < 276. || self == Self::Trash {
            return icon(ui, glyph, self.title());
        }
        let t = colors(ui);
        let (_, r) = ui
            .row()
            .h(BUTTON_SMALL)
            .px(5)
            .gap(4)
            .items_center()
            .rounded(RADIUS_ROW)
            .hover(move |s| s.bg(t.hover))
            .children_with_response(|ui| {
                ui.glyph(glyph, 14., t.accent);
                ui.text(label).text_size(UI_FONT_SMALL).text_color(t.accent);
            });
        ui.tooltip(&r, self.title());
        r.clicked()
    }
}

impl Notebook {
    pub(super) fn begin_batch(&mut self, kind: Batch, ids: &[String]) -> R {
        // Freeze the displayed order before flush can reorder the list. Capture
        // metadata after the active editor's unsaved input has become a draft.
        self.flush()?;
        let by_id: HashMap<_, _> = self.notes.iter().map(|n| (&n.id, n)).collect();
        let targets: Rc<[Summary]> = ids
            .iter()
            .filter_map(|id| by_id.get(id).copied())
            .filter(|n| self.scope.includes(n) && n.deleted == (kind == Batch::Restore))
            .cloned()
            .collect();
        if targets.is_empty() || targets.len() != ids.len() {
            return Err("选择范围已变化，请重新选择笔记。".into());
        }
        if matches!(kind, Batch::Tag | Batch::Export)
            && let Some(note) = targets.iter().find(|n| n.unavailable || n.conflict)
        {
            return Err(format!(
                "请先找回《{}》的文件或处理冲突，再执行批量操作。",
                note.title
            ));
        }
        self.labels.clear();
        self.panel = Some(Panel::Batch(kind, targets));
        Ok(())
    }

    pub(super) fn batch_dialog(
        &mut self,
        ui: &mut Ui<'_>,
        kind: Batch,
        targets: &Rc<[Summary]>,
        mut dismiss: bool,
    ) -> R<bool> {
        let total = targets.len();
        let names = targets
            .iter()
            .take(3)
            .map(|n| n.title.as_str())
            .collect::<Vec<_>>()
            .join("、");
        let suffix = if total > 3 { "…" } else { "" };
        ui.text(format!("已选 {total} 篇　{names}{suffix}"))
            .text_size(UI_FONT)
            .w_fill()
            .truncate();
        let mut submit = false;
        let (glyph, label) = kind.action();
        let confirm = match kind {
            Batch::Tag => {
                caption(ui, "保留原标签。用 / 分层，多个标签用分号分隔。");
                let field = ui
                    .text_input(&mut self.labels)
                    .placeholder("工作/项目甲; 待跟进")
                    .autofocus()
                    .w_fill()
                    .response();
                submit = field.submitted();
                if !self.tags.is_empty() {
                    let mut paths = tag_input::parse(&self.labels);
                    ui.list(self.tags.len())
                        .row_height(BUTTON)
                        .h(self.tags.len().min(5) as f32 * BUTTON)
                        .show(|ui, i| {
                            let path = &self.tags[i].path;
                            let on = paths.contains(path);
                            if item(ui, path, if on { I::Check } else { I::Tag }, on, "").clicked()
                            {
                                if on {
                                    paths.retain(|p| p != path);
                                } else {
                                    paths.push(path.clone());
                                }
                                self.labels = tag_input::format(&paths);
                                ui.focus(&field);
                                ui.select_text(&field, self.labels.len()..self.labels.len());
                                ui.request_repaint();
                            }
                        });
                }
                if targets.iter().any(|n| n.dirty) {
                    caption(ui, "有草稿的笔记只给草稿加标签，保存后生效。");
                }
                "添加标签"
            }
            Batch::Export => {
                let drafts = targets.iter().filter(|n| n.dirty).count();
                caption(ui, "只导出已保存的 Markdown 和对应附件。");
                if drafts > 0 {
                    caption(
                        ui,
                        &format!("其中 {drafts} 篇有草稿，草稿中的修改不会导出。"),
                    );
                }
                "选择文件夹"
            }
            Batch::Trash => {
                caption(ui, "将从所有标签下移除，保留草稿，可从回收站还原。");
                "移到回收站"
            }
            Batch::Restore => {
                caption(ui, "还原后保留原有标签和草稿。");
                label
            }
        };
        submit |= ui.row().w_fill().gap(10).items_center().children(|ui| {
            ui.spacer();
            dismiss |= button(ui, "取消", I::Close, false);
            button(ui, confirm, glyph, true)
        });
        if dismiss || !submit || !ui.input().preedit.is_empty() {
            return Ok(dismiss);
        }
        match kind {
            Batch::Export => {
                self.chrome.pending_export = Some(targets.clone());
                ui.show_file_dialog("export-selection", FileDialog::open_folder());
            }
            Batch::Tag => {
                let paths = tag_input::parse(&self.labels);
                if paths.is_empty() {
                    self.notice("请输入或选择标签");
                    return Ok(false);
                }
                self.apply_batch(kind, targets, &paths)?;
            }
            Batch::Trash | Batch::Restore => self.apply_batch(kind, targets, &[])?,
        }
        Ok(true)
    }

    fn apply_batch(&mut self, kind: Batch, targets: &[Summary], paths: &[String]) -> R {
        let active = self
            .note
            .as_ref()
            .is_some_and(|n| targets.iter().any(|t| n.id == t.id));
        let message = if kind == Batch::Tag {
            let added = self.store.batch_add_tags(targets, paths)?;
            format!(
                "已添加标签 {added} 篇，{} 篇已有标签",
                targets.len() - added
            )
        } else {
            let restore = kind == Batch::Restore;
            let n = self.store.batch_trash(targets, restore)?;
            if restore {
                format!("已还原 {n} 篇笔记")
            } else {
                format!("已将 {n} 篇笔记移到回收站")
            }
        };
        self.chrome.note_selection.clear();
        self.refresh()?;
        if active {
            if kind == Batch::Tag {
                // refresh updated tags. Retain undo history and the original
                // disk digest so that an outside edit stays detectable.
                if let Some(note) = &mut self.note
                    && let Some(n) = self.notes.iter().find(|n| n.id == note.id)
                {
                    note.rev = n.rev;
                }
            } else {
                self.load_current();
            }
        }
        self.notice(&message);
        Ok(())
    }

    pub(super) fn batch_export_result(&mut self, ui: &Ui<'_>) -> R {
        if let Some(result) = ui.file_dialog_outcome("export-selection")
            && let Some(targets) = self.chrome.pending_export.take()
        {
            match result {
                cpui::FileDialogOutcome::Chosen([folder]) => {
                    self.export_selected(folder, &targets)?;
                    self.chrome.note_selection.clear();
                }
                cpui::FileDialogOutcome::Cancelled => {}
                _ => return Err("无法选择导出文件夹。".into()),
            }
        }
        Ok(())
    }
}
