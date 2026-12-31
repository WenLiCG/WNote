//! File controls stay separate from Markdown formatting. The grid is a view of
//! one page. Byte editing reuses the same draft and undo support as plain text.
use super::*;

fn mode_button(ui: &mut Ui<'_>, label: &str, active: bool, tip: &str) -> bool {
    let t = colors(ui);
    let (_, r) = ui
        .row()
        .h(BUTTON_SMALL)
        .px(8)
        .rounded(RADIUS_ROW)
        .center()
        .when(active, |s| s.bg(t.tab))
        .hover(move |s| s.bg(if active { t.row } else { t.hover }))
        .children_with_response(|ui| {
            ui.text(label)
                .text_color(if active { t.accent } else { t.muted })
                .text_size(UI_FONT_SMALL);
        });
    ui.tooltip(&r, tip);
    r.clicked()
}

impl Notebook {
    pub(super) fn external_bar(&mut self, ui: &mut Ui<'_>, width: f32) -> R {
        let p = self.page().ok_or("没有打开的文件")?;
        let path = p.path.as_deref().ok_or("没有外部路径")?;
        let mode = p.mode;
        let t = colors(ui);
        if icon(ui, I::FolderOpen, "在资源管理器中显示") {
            reveal(path)?;
        }
        let mut switch = None;
        let mut jump = false;
        let mut grid = self.chrome.hex_grid;
        let hex = p.file.as_ref().filter(|f| f.is_hex());
        if let Some(f) = hex {
            let i = f.page();
            if i > 0 && icon(ui, I::ChevronLeft, "上一页") {
                switch = Some(OpenMode::Hex(i - 1));
            }
            if mode_button(
                ui,
                &format!("{} / {}", i + 1, f.pages()),
                false,
                "转到字节偏移  Ctrl+G",
            ) {
                jump = true;
            }
            if i + 1 < f.pages() && icon(ui, I::ChevronRight, "下一页") {
                switch = Some(OpenMode::Hex(i + 1));
            }
            if width > 710. {
                caption(
                    ui,
                    if grid {
                        "单击字节定位"
                    } else {
                        "每字节两位，保持页长度"
                    },
                );
            }
            ui.spacer();
            if icon(
                ui,
                if grid { I::Edit } else { I::Eye },
                if grid {
                    "查看或编辑十六进制字节"
                } else {
                    "查看偏移与 ASCII 对照"
                },
            ) {
                if !grid && self.dirty() {
                    return Err("请先保存修改，再切回字节表。".into());
                }
                grid = !grid;
            }
        } else {
            let name = path.to_string_lossy();
            let (_, r) = ui
                .row()
                .h(BUTTON_SMALL)
                .items_center()
                .w_fill()
                .children_with_response(|ui| {
                    ui.text(&name)
                        .w_fill()
                        .text_size(UI_FONT_SMALL)
                        .text_color(t.muted)
                        .truncate();
                });
            ui.tooltip(&r, &name);
        }
        if files::is_image(path)
            && mode_button(ui, "图片", mode == Some(OpenMode::Image), "预览本地图片")
        {
            switch = Some(OpenMode::Image);
        }
        if mode_button(
            ui,
            "文本",
            mode == Some(OpenMode::Text),
            "以文本打开，无法无损解码时仅预览",
        ) {
            switch = Some(OpenMode::Text);
        }
        if mode_button(
            ui,
            "十六进制",
            hex.is_some(),
            "以十六进制查看或编辑文件字节",
        ) && hex.is_none()
        {
            switch = Some(OpenMode::Hex(0));
        }
        divider(ui);
        let searchable = self.supports_outline();
        let md = p.can_render_markdown();
        let source = p.view.source;
        if md
            && icon(
                ui,
                if source { I::Eye } else { I::Markdown },
                "切换 Markdown 编辑模式  Ctrl+E",
            )
        {
            self.toggle_source();
        }
        if searchable
            && glyph_button(
                ui,
                I::Search,
                "在文中查找  Ctrl+F",
                self.chrome.find.open,
                BUTTON_SMALL,
            )
            .clicked()
        {
            self.open_find();
        }
        if !self.readonly && icon(ui, I::Save, "保存到原位置  Ctrl+S") {
            self.chrome.save_requested = true;
        }
        if self.chrome.hex_grid != grid {
            if grid {
                // Render a normalized page even after the user pasted contiguous hex.
                if let Some(current) = mode {
                    self.apply_view(current)?;
                }
            } else {
                self.chrome.hex_grid = false;
                self.editor.focus();
            }
            ui.request_repaint();
        }
        if let Some(next) = switch {
            self.change_view(next)?;
        }
        if jump {
            self.offset_input.clear();
            self.panel = Some(Panel::HexJump);
        }
        if switch.is_some() || jump {
            ui.request_repaint();
        }
        Ok(())
    }

    pub(super) fn hex_table(&mut self, ui: &mut Ui<'_>, width: f32) -> R {
        let page = self.page().ok_or("没有活动页")?;
        let info = page.file.as_ref().ok_or("无法读取字节页")?;
        let offset = info.page() * files::External::HEX_PAGE_BYTES;
        let text = self.editor.text();
        let bytes: Vec<&str> = text.split_ascii_whitespace().collect();
        let t = colors(ui);
        let show_ascii = width >= 616.;
        let step = ((width - 116. - if show_ascii { 148. } else { 0. }) / 16.)
            .floor()
            .clamp(18., 31.);
        let font = if width < 540. { 12. } else { 13. };
        let mut selected = None;
        let offset_w = if info.size() > u32::MAX as u64 {
            104.
        } else {
            81.
        };
        let row_width = offset_w + 16. * step + if show_ascii { 147. } else { 14. };
        let draw_row = |ui: &mut Ui<'_>, row: Option<usize>| {
            let mut clicked = None;
            let base = row.unwrap_or(0) * 16;
            ui.row()
                .w(row_width)
                .h(TREE_ROW)
                .items_center()
                .px(4)
                .when(row.is_none(), |s| s.bg(t.hover))
                .hover(move |s| s.bg(t.hover))
                .children(|ui| {
                    let addr = row
                        .map(|_| format!("{:08X}", offset + base as u64))
                        .unwrap_or_else(|| "偏移量".into());
                    ui.text(addr)
                        .w(offset_w)
                        .mono()
                        .text_size(UI_FONT_SMALL)
                        .text_color(t.muted);
                    let mut ascii = String::with_capacity(16);
                    for col in 0..16 {
                        if col == 8 {
                            ui.row().w(6).children(|_| {});
                        }
                        let entry = bytes.get(base + col).copied();
                        let label = if row.is_none() {
                            format!("{col:02X}")
                        } else {
                            entry.unwrap_or("").to_owned()
                        };
                        let byte = entry.and_then(|s| u8::from_str_radix(s, 16).ok());
                        if let Some(b) = byte {
                            ascii.push(if b.is_ascii_graphic() || b == 32 {
                                b as char
                            } else {
                                '.'
                            });
                        }
                        let fg = if row.is_none() {
                            t.accent
                        } else if byte == Some(0) {
                            t.dim
                        } else {
                            t.text
                        };
                        let (_, r) = ui
                            .row()
                            .w(step)
                            .h(TREE_ROW)
                            .center()
                            .rounded(3)
                            .when(row.is_some() && entry.is_some(), |s| {
                                s.hover(move |s| s.bg(t.row))
                            })
                            .children_with_response(|ui| {
                                ui.text(label).text_size(font).mono().text_color(fg);
                            });
                        if r.clicked() && row.is_some() && entry.is_some() {
                            clicked = Some(base + col);
                        }
                    }
                    if show_ascii {
                        ui.row().w(9).children(|_| {});
                        ui.text(if row.is_some() {
                            ascii.as_str()
                        } else {
                            "ASCII"
                        })
                        .text_size(12)
                        .mono()
                        .text_color(t.muted);
                    }
                });
            clicked
        };
        ui.column().fill().px(10).pt(6).children(|ui| {
            draw_row(ui, None);
            if bytes.is_empty() {
                ui.column()
                    .fill()
                    .center()
                    .children(|ui| caption(ui, "空文件 · 0 字节"));
                return;
            }
            ui.key((&page.id, offset), |ui| {
                ui.list(bytes.len().div_ceil(16))
                    .row_height(TREE_ROW)
                    .fill()
                    .show(|ui, i| {
                        if let Some(at) = draw_row(ui, Some(i)) {
                            selected = Some(at);
                        }
                    });
            });
        });
        if let Some(at) = selected {
            self.select_hex_byte(at)?;
            ui.request_repaint();
        }
        Ok(())
    }
}
