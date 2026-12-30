//! An external page belongs to its original path until a separate, explicit
//! collection operation succeeds. A checkpoint is never an in-place save.
use super::*;
use ulid::Ulid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum OpenMode {
    Text,
    Hex(u64),
    Image,
}

fn canonical(path: &Path) -> R<PathBuf> {
    files::local(path)?;
    let resolved =
        fs::canonicalize(path).map_err(|e| format!("无法访问 {}，{e}", path.display()))?;
    files::local(&resolved)?;
    Ok(antheia_io::plain_path(&resolved))
}

fn reserved(root: &Path, path: &Path) -> R<bool> {
    let base = canonical(root)?;
    let Ok(relative) = path.strip_prefix(&base) else {
        return Ok(false);
    };
    let first = relative
        .iter()
        .next()
        .ok_or("请选择文件")?
        .to_string_lossy()
        .to_ascii_lowercase();
    Ok(first == "assets"
        || first == ".qinote.lock"
        || first.starts_with("library.sqlite")
        || first.starts_with("library.v1-")
        || first.starts_with(".qinote-"))
}

pub(super) fn check_writable(root: &Path, store: &Store, path: &Path, file: &files::External) -> R {
    let actual = canonical(path)?;
    if actual != file.path || reserved(root, &actual)? || store.document_id(&actual)?.is_some() {
        return Err("文件位置已改变或由笔记库管理，未写入原文件。".into());
    }
    Ok(())
}

impl Page {
    pub(super) fn can_render_markdown(&self) -> bool {
        self.path.as_deref().is_none_or(|p| {
            files::is_markdown(p)
                && self.mode == Some(OpenMode::Text)
                && self.file.as_ref().is_some_and(|f| !f.is_preview())
        })
    }
    pub(super) fn force_source(&self) -> bool {
        !self.can_render_markdown() && self.mode != Some(OpenMode::Image)
    }
    pub(super) fn font_size(&self, zoom: u8) -> f32 {
        if matches!(self.mode, Some(OpenMode::Hex(_))) {
            zoom.min(14) as f32
        } else {
            zoom as f32
        }
    }
    pub(super) fn plain_text(&self) -> bool {
        self.mode == Some(OpenMode::Text) && self.file.as_ref().is_some_and(|f| !f.is_preview())
    }
    pub(super) fn external_contents(&mut self, root: &Path) -> R<(String, bool)> {
        let path = self.path.as_deref().ok_or("没有外部路径")?;
        // Retain the exact fingerprint and page associated with an unsaved edit.
        let mode = *self.mode.get_or_insert_with(|| {
            if self.draft.is_some() || files::is_text(path) {
                OpenMode::Text
            } else if files::is_image(path) {
                OpenMode::Image
            } else {
                OpenMode::Hex(0)
            }
        });
        if let Some(draft) = &self.draft {
            return Ok((draft.clone(), self.file.is_none()));
        }
        let actual = canonical(path)?;
        let (text, info) = match mode {
            OpenMode::Text => {
                files::open_external(&actual).or_else(|_| files::open_text_view(&actual))?
            }
            OpenMode::Hex(page) => files::open_hex(&actual, page)?,
            OpenMode::Image => {
                let name = actual.file_name().unwrap_or_default().to_string_lossy();
                if !files::is_image(&actual) || name.contains(['<', '>', '\n', '\r']) {
                    return Err("无法预览该图片，请改用十六进制或文本打开".into());
                }
                self.file = None;
                return Ok((
                    format!(
                        "![图片](<{}>)",
                        name.replace('%', "%25").replace('#', "%23")
                    ),
                    true,
                ));
            }
        };
        let readonly = info.is_read_only() || reserved(root, &actual)?;
        if info.is_hex() {
            self.mode = Some(OpenMode::Hex(info.page()));
        }
        self.file = Some(info);
        Ok((text, readonly))
    }
}

impl Notebook {
    pub(super) fn advance_queue(&mut self) -> R {
        while self.panel.is_none()
            && let Some(path) = self.queue.pop_front()
        {
            self.external(path)?;
        }
        Ok(())
    }
    pub(super) fn external(&mut self, path: PathBuf) -> R {
        self.ready()?;
        let full = canonical(&path)?;
        if !full.is_file() {
            return Err("请拖入本地普通文件。".into());
        }
        if let Some(id) = self.store.document_id(&full)? {
            return self.open_note(id, true);
        }
        let id = external_key(&full)?;
        if let Some(i) = self.session.pages.iter().position(|p| p.id == id) {
            return self.activate(i);
        }
        if files::is_text(&full) && files::suggest_text(&full) {
            self.open_as(full, OpenMode::Text)
        } else {
            self.panel = Some(Panel::OpenAs(full));
            Ok(())
        }
    }
    pub(super) fn open_as(&mut self, path: PathBuf, mode: OpenMode) -> R {
        let full = canonical(&path)?;
        if let Some(id) = self.store.document_id(&full)? {
            return self.open_note(id, true);
        }
        let title = full
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.open_page(Page {
            id: external_key(&full)?,
            title,
            path: Some(full),
            mode: Some(mode),
            pinned: true,
            ..Default::default()
        })
    }
    pub(super) fn change_view(&mut self, mode: OpenMode) -> R {
        self.ready()?;
        let page = self.page().ok_or("没有活动文档")?;
        if page.path.is_none() || page.mode == Some(mode) && !self.missing {
            return Ok(());
        }
        if self.dirty() && !self.missing {
            self.panel = Some(Panel::ChangeView(mode));
            return Ok(());
        }
        self.apply_view(mode)
    }
    pub(super) fn apply_view(&mut self, mode: OpenMode) -> R {
        self.ready()?;
        if self.dirty() && !self.missing {
            return Err("请先保存当前页的修改".into());
        }
        let page = self
            .session
            .pages
            .get_mut(self.session.active)
            .ok_or("没有活动文档")?;
        let old = page.mode;
        let view = std::mem::take(&mut page.view);
        page.mode = Some(mode);
        // A bad offset or a file disappearing should not blank the previous page.
        let (text, readonly) = match page.external_contents(&self.root) {
            Ok(v) => v,
            Err(e) => {
                page.mode = old;
                page.view = view;
                return Err(e);
            }
        };
        self.readonly = readonly;
        self.chrome.hex_grid = matches!(mode, OpenMode::Hex(_));
        self.missing = false;
        self.pending = None;
        let mut editor = Editor::new(&text, page.path.clone());
        editor.set_source_mode(page.force_source());
        editor.set_readonly(readonly);
        editor.set_font_size(page.font_size(self.session.zoom));
        editor.mark_saved();
        editor.focus();
        self.editor = editor;
        self.session_write()
    }
    pub(super) fn goto_offset(&mut self) -> R {
        let input = self.offset_input.trim();
        let byte = if let Some(hex) = input
            .strip_prefix("0x")
            .or_else(|| input.strip_prefix("0X"))
        {
            u64::from_str_radix(hex, 16)
        } else {
            input.parse::<u64>()
        }
        .map_err(|_| "请输入十进制数字或带 0x 的十六进制偏移量")?;
        let size = self
            .page()
            .and_then(|p| p.file.as_ref())
            .filter(|e| e.is_hex())
            .ok_or("请先打开十六进制视图")?
            .size();
        if byte >= size {
            return Err("偏移量超出文件范围。".into());
        }
        if self.dirty() {
            return Err("请先保存当前页的修改再跳转。".into());
        }
        self.apply_view(OpenMode::Hex(byte / files::External::HEX_PAGE_BYTES))?;
        self.select_hex_byte((byte % files::External::HEX_PAGE_BYTES) as usize)
    }
    pub(super) fn select_hex_byte(&mut self, index: usize) -> R {
        let text = self.editor.text();
        let mut chars = text
            .bytes()
            .enumerate()
            .filter(|(_, b)| b.is_ascii_hexdigit());
        let (start, _) = chars.nth(index * 2).ok_or("没有这个字节")?;
        if !text
            .as_bytes()
            .get(start + 1)
            .is_some_and(u8::is_ascii_hexdigit)
        {
            return Err("字节格式无效".into());
        }
        self.chrome.hex_grid = false;
        self.editor.select_range(start..start + 2);
        self.editor.focus();
        Ok(())
    }

    /// Create an independent note first. If any copy fails the external tab
    /// and its saved working copy are still available for a retry.
    pub(super) fn collect_current(&mut self, as_file: bool) -> R<String> {
        self.flush()?;
        let p = self.page().ok_or("没有活动文档")?;
        let path = p.path.as_ref().ok_or("仅限外部文件")?;
        if self.missing {
            return Err("外部文件暂时无法打开，未复制。".into());
        }
        let id = Ulid::new().to_string().to_ascii_lowercase();
        let tags = match &self.scope {
            Scope::Branch { paths, .. } => paths.clone(),
            _ => vec![],
        };
        let (title, body) = if p.plain_text() && !as_file {
            let stem = if files::is_markdown(path) {
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&p.title)
            } else {
                &p.title
            };
            // Keep the exact visible text, including unsaved edits. Imported Markdown
            // never causes arbitrary linked files on the machine to be harvested.
            (stem.to_owned(), self.editor.text())
        } else {
            let link = if let Some(draft) = p.draft.as_deref() {
                let file = p
                    .file
                    .as_ref()
                    .filter(|f| f.is_hex())
                    .ok_or("请先保存原文件或将当前内容收录为笔记。")?;
                copy_hex(&self.root, &id, path, file, draft)?
            } else {
                files::attach(&self.root, &id, path)?
            };
            (p.title.clone(), format!("{link}\n"))
        };
        self.store.create_with_id(&id, &title, &body, &tags)?;
        self.close(false)?;
        if !matches!(self.scope, Scope::Branch { .. } | Scope::Empty) {
            self.scope = Scope::All;
        }
        self.notice(&format!("已收录「{title}」"));
        Ok(id)
    }
}

fn external_key(path: &Path) -> R<String> {
    Ok(fs::canonicalize(path)
        .map_err(|e| e.to_string())?
        .to_str()
        .ok_or("文件路径无法转换")?
        .to_lowercase())
}

fn copy_hex(root: &Path, id: &str, path: &Path, file: &files::External, draft: &str) -> R<String> {
    // A fresh directory preserves the original filename used in the Markdown link.
    let dir = root.join(format!(".qinote-{}.partial", Ulid::new()));
    let target = dir.join(path.file_name().ok_or("文件名为空")?);
    fs::create_dir(&dir).map_err(|e| format!("无法准备副本，{e}"))?;
    let result = file
        .copy_edited_hex(draft, &target)
        .and_then(|_| files::attach(root, id, &target));
    if target.exists() {
        fs::remove_file(&target).map_err(|e| format!("临时副本清理失败，{e}"))?;
    }
    fs::remove_dir(dir).map_err(|e| format!("临时目录清理失败，{e}"))?;
    result
}
