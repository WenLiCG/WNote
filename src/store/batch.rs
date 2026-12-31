//! Batch actions change only metadata. Validate the selection inside the same
//! write transaction as the changes so any stale item cancels the whole batch.

use super::*;
use std::collections::HashSet;

impl Store {
    /// Append direct links to each visible version. Keep the saved links of a
    /// draft intact, including when the draft is later discarded.
    pub fn batch_add_tags(&self, notes: &[Summary], paths: &[String]) -> Result<usize> {
        write(&self.library, |tx| {
            let tags = ensure_paths(tx, paths)?;
            let mut append = tx
                .prepare(
                    "INSERT INTO links(note_id,draft,tag_id,position)
                     SELECT ?1,?2,?3,coalesce(max(position),-1)+1 FROM links
                     WHERE note_id=?1 AND draft=?2
                     ON CONFLICT(note_id,draft,tag_id) DO NOTHING",
                )
                .map_err(db_error)?;
            let mut advance = tx
                .prepare("UPDATE notes SET rev=rev+1 WHERE id=?1")
                .map_err(db_error)?;
            self.apply_selected(tx, notes, |n| {
                if n.deleted || n.unavailable || n.conflict {
                    return Err("所选笔记在回收站、文件缺失或有冲突，未添加标签。".into());
                }
                let mut changed = false;
                for tag in &tags {
                    changed |= append
                        .execute(params![n.id, n.dirty, tag])
                        .map_err(db_error)?
                        != 0;
                }
                if changed {
                    // Even a draft must reject a stale editor's old tag list.
                    advance.execute([&n.id]).map_err(db_error)?;
                }
                Ok(changed)
            })
        })
    }

    /// Soft deletion and restoration also work for missing or conflicted
    /// notes. They leave both versions and the conflict markers untouched.
    pub fn batch_trash(&self, notes: &[Summary], restore: bool) -> Result<usize> {
        let deleted_at = (!restore).then(now);
        write(&self.library, |tx| {
            self.apply_selected(tx, notes, |n| {
                set_deleted(tx, &n.id, deleted_at)?;
                Ok(true)
            })
        })
    }

    fn apply_selected(
        &self,
        tx: &Connection,
        notes: &[Summary],
        mut apply: impl FnMut(&Summary) -> Result<bool>,
    ) -> Result<usize> {
        if notes.is_empty() {
            return Err("请先选择笔记。".into());
        }
        // Scans and automatic draft writes need not advance notes.rev.
        let mut current = tx
            .prepare(
                "SELECT 1 FROM effective e LEFT JOIN markdown m ON m.note_id=e.id
                 WHERE e.id=?1 AND e.rev=?2 AND e.draft=?3 AND (e.deleted_at IS NOT NULL)=?4
                 AND e.title=?5 AND e.updated=?6 AND coalesce(m.unavailable,0)=?7
                 AND coalesce(m.draft_base<>m.digest,0)=?8 AND (?9 OR m.note_id IS NOT NULL)",
            )
            .map_err(db_error)?;
        let mut seen = HashSet::with_capacity(notes.len());
        let mut changed = 0;
        for n in notes {
            if !seen.insert(&n.id) {
                continue;
            }
            if !current
                .exists(params![
                    n.id,
                    n.rev,
                    n.dirty,
                    n.deleted,
                    n.title,
                    n.updated,
                    n.unavailable,
                    n.conflict,
                    self.root.is_none(),
                ])
                .map_err(db_error)?
            {
                return Err("所选笔记已变化，未执行批量操作。请刷新后重新选择。".into());
            }
            if apply(n)? {
                changed += 1;
            }
        }
        Ok(changed)
    }
}
