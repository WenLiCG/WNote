//! Winc visual adapter. No notebook, storage or Markdown dependencies.
//! Only the numeric palette and geometry come from the pinned upstream tree.
pub mod controls;
pub mod generated;
pub mod tabs;

use cpui::{Color, Theme, Ui};
use generated::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    System,
    Light,
    Dark,
}

impl Mode {
    pub fn cpui(self) -> cpui::Appearance {
        match self {
            Self::System => cpui::Appearance::System,
            Self::Light => cpui::Appearance::Light,
            Self::Dark => cpui::Appearance::Dark,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "跟随系统",
            Self::Light => "晴昼",
            Self::Dark => "夜航",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::System => Self::Dark,
            Self::Dark => Self::Light,
            Self::Light => Self::System,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Colors {
    pub frame: Color,
    pub card: Color,
    pub popup: Color,
    pub text: Color,
    pub muted: Color,
    pub dim: Color,
    pub accent: Color,
    pub fill: Color,
    pub selection: Color,
    pub error: Color,
    pub warning: Color,
    pub edge: Color,
    pub hover: Color,
    pub tab: Color,
    pub row: Color,
    pub inactive: Color,
    pub dark: bool,
}

impl Colors {
    pub fn new(dark: bool) -> Self {
        macro_rules! rgb {
            ($key:ident) => {
                Color::hex(if dark { dark::$key } else { light::$key })
            };
        }
        let card = rgb!(CARD);
        let fill = rgb!(ACCENT_FILL);
        let overlay = Color::hex(if dark { 0xffffff } else { 0 });
        Self {
            frame: rgb!(FRAME),
            card,
            popup: rgb!(POPUP),
            text: rgb!(TEXT),
            muted: rgb!(TEXT_MUTED),
            dim: rgb!(TEXT_DIM),
            accent: rgb!(ACCENT),
            fill,
            selection: rgb!(SELECTION),
            error: rgb!(ERROR),
            warning: rgb!(WARNING),
            dark,
            edge: card.mix(overlay, if dark { 0.115 } else { 0.085 }),
            hover: card.mix(overlay, if dark { 0.05 } else { 0.045 }),
            tab: card.mix(fill, if dark { 0.24 } else { 0.1 }),
            row: card.mix(fill, if dark { 0.32 } else { 0.16 }),
            inactive: card.mix(fill, if dark { 0.16 } else { 0.08 }),
        }
    }
}

pub fn colors(ui: &Ui<'_>) -> Colors {
    Colors::new(ui.theme().is_dark())
}
pub fn theme(dark: bool) -> Theme {
    let t = Colors::new(dark);
    let base = if dark { Theme::dark() } else { Theme::light() };
    Theme {
        background: t.frame,
        surface: t.card,
        foreground: t.text,
        muted: t.hover,
        muted_foreground: t.muted,
        accent: t.fill,
        ring: t.accent,
        border: t.edge,
        border_strong: t.dim,
        selection: t.selection,
        danger: t.error,
        warning: t.warning,
        font_size: UI_FONT,
        font_size_sm: UI_FONT_SMALL,
        radius: RADIUS_ROW,
        radius_lg: RADIUS_POPUP,
        row_height: TREE_ROW,
        control_height: BUTTON,
        control_height_sm: BUTTON_SMALL,
        ..base.with_accent(t.fill)
    }
}
