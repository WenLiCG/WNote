//! Modified by WNote 2026-12-31. Replace a single provisional edit on each
//! composition update, so undo and redo never expose intermediate syllables.
//! 输入法组字的状态机（可按 Windows 的消息顺序无头回放测试）。
//!
//! 组字串暂时写进正文，上屏时一次替换原选区，取消时恢复原文和选区。
//!
//! Windows 输入法上屏有三种顺序，都要得到「只有上屏文字、没有拼音」：
//! 1. `WM_IME_COMPOSITION(GCS_RESULTSTR)` → 结束：上屏文字替换组字区。
//! 2. 组字串置空失败、交回系统后逐字发 `WM_CHAR`：第一个字替换组字区，其余接在后面。
//! 3. 先 `WM_IME_ENDCOMPOSITION`（取消组字区），紧接着才发上屏文字（微信、微软拼音等 TSF
//!    输入法）：结束时记下组字串，紧接着（60 毫秒内、正文未改）到来的上屏文字替换它。
//!
//! 回车上屏字母（「world」）时输入法要么发上屏文字 `world`（替换同样的字母），要么不发（组字串
//! 原样留下）；之后的按键、点击、新的组字都让记下的组字串作罢，不会误删。

use std::ops::Range;
use std::time::{Duration, Instant};

use antheia_text::{Edit, EditKind, RedoBranch, Selection, Transaction};

use crate::engine::PendingParagraph;
use crate::{Engine, Typing};

/// 结束后还能被上屏文字替换的时间窗：远短于人的两次按键间隔。
const ENDED_WINDOW: Duration = Duration::from_millis(60);

/// 刚结束的组字串。
#[derive(Debug, Clone)]
struct Ended {
    range: Range<usize>,
    text: String,
    generation: u64,
    at: Instant,
}

/// A preview is exactly one isolated edit, even when typing into a blank
/// paragraph also inserts surrounding newlines.
#[derive(Debug)]
struct Preview {
    selection: Selection,
    pending: Option<PendingParagraph>,
    phantom: Option<usize>,
    range: Option<Range<usize>>,
    redo: RedoBranch,
    state: u64,
}

/// 组字状态。
#[derive(Debug, Default)]
pub struct Ime {
    marked: Option<Range<usize>>,
    ended: Option<Ended>,
    preview: Option<Preview>,
}

impl Ime {
    /// 当前组字区（字节）。
    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    /// 用户做了别的事（按键、点击）：记下的组字串作罢。
    pub fn forget(&mut self) {
        if self.ended.take().is_some() {
            self.preview = None;
        }
    }

    fn take_fresh_ended(&mut self, engine: &Engine) -> Option<Range<usize>> {
        let e = self.ended.take()?;
        let b = engine.buffer();
        let ok = b.generation() == e.generation
            && e.at.elapsed() < ENDED_WINDOW
            && e.range.end <= b.len()
            && b.slice(e.range.clone()) == e.text;
        ok.then_some(e.range)
    }

    /// An intervening edit invalidates our range. Never undo someone else's edit.
    fn rollback(&mut self, engine: &mut Engine) -> Option<Preview> {
        let preview = self.preview.take()?;
        if engine.history().state_id() != preview.state {
            return None;
        }
        engine.undo()?;
        engine.restore_ime_transient(preview.selection, preview.pending, preview.phantom);
        Some(preview)
    }

    fn replace(
        engine: &mut Engine,
        range: Option<Range<usize>>,
        text: &str,
    ) -> Option<Range<usize>> {
        if range.is_none() {
            if let Some(r) = engine.type_into_phantom(text) {
                return Some(r);
            }
            if let Some(r) = engine.insert_pending_paragraph(text, text.len()) {
                return Some(r);
            }
        }
        let range = range.unwrap_or_else(|| engine.buffer().selection().range());
        let start = range.start;
        let tx = Transaction::single(Edit::replace(range, text))
            .with_selection(Selection::caret(start + text.len()));
        engine.apply(tx, EditKind::Other)?;
        Some(start..start + text.len())
    }

    /// 组字更新：`range`（字节）为空时替换组字区（没有时替换选区）；`selected` 是组字串内的
    /// 光标或选区（字节，相对组字串）。
    pub fn set_marked(
        &mut self,
        engine: &mut Engine,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
    ) {
        self.forget();
        let mut preview = if self.marked.take().is_some() {
            let Some(previous) = self.rollback(engine) else {
                return;
            };
            previous
        } else {
            if text.is_empty() || engine.readonly {
                return;
            }
            Preview {
                selection: engine.buffer().selection(),
                pending: engine.pending_paragraph,
                phantom: engine.phantom(),
                range,
                redo: engine.history().begin_preview(),
                state: 0,
            }
        };
        if text.is_empty() {
            engine.history().restore_redo(preview.redo);
            return;
        }
        let Some(new) = Self::replace(engine, preview.range.clone(), text) else {
            engine.history().restore_redo(preview.redo);
            return;
        };
        preview.state = engine.history().state_id();
        self.preview = Some(preview);
        self.marked = Some(new.clone());
        if let Some(sel) = selected {
            let (a, b) = (
                new.start + sel.start.min(text.len()),
                new.start + sel.end.min(text.len()),
            );
            engine.set_selection(Selection::new(a, b));
        }
    }

    /// 上屏（或普通键入）：替换 `range`、组字区，或刚结束的组字串；都没有时按键入处理。
    pub fn commit(
        &mut self,
        engine: &mut Engine,
        range: Option<Range<usize>>,
        text: &str,
        typing: Typing,
    ) {
        let marked = self.marked.take();
        let ended = if range.is_none() && marked.is_none() {
            self.take_fresh_ended(engine)
        } else {
            None
        };
        self.ended = None;
        if (marked.is_some() || ended.is_some())
            && let Some(preview) = self.rollback(engine)
        {
            if text.is_empty() || Self::replace(engine, preview.range, text).is_none() {
                engine.history().restore_redo(preview.redo);
            } else {
                engine.history().seal();
            }
            return;
        }
        self.preview = None;
        if range.is_some() {
            let _ = Self::replace(engine, range, text);
        } else {
            engine.type_text(text, typing);
        }
    }

    /// 组字结束（上屏、取消、失焦都会走到）：组字串先留在正文里，并记下以便紧接着的上屏文字替换。
    pub fn unmark(&mut self, engine: &Engine) {
        if let Some(r) = self.marked.take() {
            let text = engine.buffer().slice(r.clone()).into_owned();
            self.ended = Some(Ended {
                range: r,
                text,
                generation: engine.buffer().generation(),
                at: Instant::now(),
            });
        }
    }
}
