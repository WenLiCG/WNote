use super::*;

impl Notebook {
    pub(super) fn export_selected(&mut self, folder: &Path, targets: &[Summary]) -> R {
        self.ready()?;
        files::local(folder)?;
        if targets.is_empty() {
            return Err("请先选择要导出的笔记。".into());
        }
        let mut ids = HashSet::with_capacity(targets.len());
        for target in targets {
            if !ids.insert(&target.id) {
                return Err("所选笔记有重复，请重新选择。".into());
            }
            if target.deleted || target.unavailable || target.conflict {
                return Err("所选笔记中有已删除、不可用或冲突的笔记，未导出。".into());
            }
        }

        // The regular export follows the visible draft. A selection explicitly
        // requests saved revisions, without changing the editor or its drafts.
        let docs = targets.iter().map(|target| {
            let saved = self
                .store
                .load_saved(&target.id)
                .map_err(|e| format!("无法导出《{}》的保存版，{e}", target.title))?;
            if saved.deleted
                || saved.rev != target.rev
                || (!target.dirty && (target.title != saved.title || target.tags != saved.tags))
            {
                return Err(format!("《{}》已更改，请重新选择后导出。", target.title));
            }
            Ok(files::ExportNote {
                id: saved.id,
                title: saved.title,
                text: saved.body,
                tags: saved.tags,
                draft: false,
            })
        });
        let dest = folder.join(format!("WNote-所选-{}", ulid::Ulid::new()));
        files::export_iter(&self.root, &dest, docs)?;

        let message = match targets.iter().filter(|n| n.dirty).count() {
            0 => dest.display().to_string(),
            drafts => format!("未包含 {drafts} 篇草稿。\n\n{}", dest.display()),
        };
        self.panel = Some(Panel::Info(
            format!("已导出 {} 篇笔记的保存版", targets.len()),
            message,
        ));
        Ok(())
    }
}
