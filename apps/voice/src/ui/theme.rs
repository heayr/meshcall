#![allow(dead_code)] // токены вводятся постепенно по экранам (этапы миграции)

//! ui/theme.rs — единый источник визуальных значений.
//!
//! Палитра и геометрия — «Premium Dark» v1.0 (docs/design/GPT_DESIGN_SPEC.md).
//! Значения — 0..1 для `iced::Color`.

use iced::{font, Color, Font};

// ─────────────── палитра Premium Dark (GPT_DESIGN_SPEC §2) ───────────────

pub const C_BG: Color = Color::from_rgb(0.043, 0.059, 0.078); // #0B0F14 фон чата
pub const C_PANEL: Color = Color::from_rgb(0.067, 0.086, 0.114); // #11161D рейка, список чатов, хедер
pub const C_SURFACE: Color = Color::from_rgb(0.098, 0.129, 0.169); // #19212B карточки, bubble чужие
pub const C_SURFACE_RAISED: Color = Color::from_rgb(0.125, 0.165, 0.212); // #202A36 popover, secondary-кнопки
pub const C_SURFACE_HOVER: Color = Color::from_rgb(0.133, 0.176, 0.227); // #222D3A hover
pub const C_SURFACE_PRESSED: Color = Color::from_rgb(0.165, 0.216, 0.275); // #2A3746 pressed
pub const C_SELECTED: Color = Color::from_rgb(0.114, 0.169, 0.227); // #1D2B3A выбранный чат
pub const C_SURFACE_INPUT: Color = Color::from_rgb(0.086, 0.114, 0.149); // #161D26 фон полей
pub const C_CARD: Color = Color::from_rgb(0.086, 0.114, 0.149); // #161D26 карточка настроек
pub const C_PROFILE: Color = C_SURFACE; // #19212B

pub const C_TEXT: Color = Color::from_rgb(0.949, 0.961, 0.980); // #F2F5FA
pub const C_TEXT_SECONDARY: Color = Color::from_rgb(0.663, 0.706, 0.761); // #A9B4C2
pub const C_MUTED: Color = Color::from_rgb(0.451, 0.506, 0.573); // #73818F подписи, время, placeholder
pub const C_TEXT_DISABLED: Color = Color::from_rgb(0.337, 0.380, 0.443); // #566171

pub const C_PRIMARY: Color = Color::from_rgb(0.337, 0.714, 0.878); // #56B6E0 accent
pub const C_ACCENT_SOFT: Color = Color::from_rgb(0.106, 0.227, 0.302); // #1B3A4D
pub const C_ACCENT_BORDER: Color = Color::from_rgb(0.176, 0.392, 0.502); // #2D6480
pub const C_FOCUS_RING: Color = Color::from_rgb(0.494, 0.816, 0.949); // #7ED0F2 focus ring

pub const C_SUCCESS: Color = Color::from_rgb(0.298, 0.800, 0.588); // #4CCC96
pub const C_SUCCESS_SOFT: Color = Color::from_rgb(0.102, 0.235, 0.184); // #1A3C2F
pub const C_WARNING: Color = Color::from_rgb(0.914, 0.706, 0.373); // #E9B45F
pub const C_WARNING_SOFT: Color = Color::from_rgb(0.231, 0.188, 0.125); // #3B3020
pub const C_DANGER: Color = Color::from_rgb(0.941, 0.471, 0.471); // #F07878
pub const C_DANGER_SOFT: Color = Color::from_rgb(0.239, 0.145, 0.169); // #3D252B
pub const C_DANGER_BORDER: Color = Color::from_rgb(0.459, 0.251, 0.278); // #754047
pub const C_INFO: Color = Color::from_rgb(0.447, 0.737, 0.922); // #72BCEB

pub const C_BORDER: Color = Color::from_rgb(0.157, 0.204, 0.259); // #283442 границы
pub const C_BORDER_SUBTLE: Color = Color::from_rgb(0.114, 0.149, 0.196); // #1D2632 разделители

/// Затемнение под drawer/dialog (GPT_DESIGN_SPEC §2: overlay #080B11B8).
pub const C_OVERLAY: Color = Color::from_rgba(0.024, 0.031, 0.043, 0.78);

// ─────────────── кнопки (§3) ───────────────

pub const BTN_PRIMARY_TEXT: Color = Color::from_rgb(0.031, 0.067, 0.094); // #081118 текст primary
pub const BTN_PRIMARY_HOVER: Color = Color::from_rgb(0.427, 0.780, 0.929); // #6DC7ED
pub const BTN_PRIMARY_PRESSED: Color = Color::from_rgb(0.271, 0.616, 0.776); // #459DC6
pub const BTN_DISABLED_BG: Color = Color::from_rgb(0.133, 0.169, 0.212); // #222B36 primary disabled
pub const BTN_DISABLED_TEXT: Color = Color::from_rgb(0.396, 0.455, 0.545); // #65748B

pub const BTN_SECONDARY_BG: Color = C_SURFACE_RAISED; // #202A36
pub const BTN_SECONDARY_BORDER: Color = C_BORDER;
pub const BTN_SECONDARY_HOVER: Color = C_SURFACE_HOVER;
pub const BTN_SECONDARY_PRESSED: Color = C_SURFACE_PRESSED;

// ─────────────── пузыри чата (§7.3) ───────────────

pub const C_MINE: Color = C_PRIMARY; // #56B6E0 свои пузыри
pub const C_MINE_TEXT: Color = Color::from_rgb(0.031, 0.067, 0.094); // #081118 текст своих
pub const C_MINE_BORDER: Color = C_PRIMARY;
pub const C_THEIRS: Color = C_SURFACE; // #19212B чужие пузыри
pub const C_THEIRS_TEXT: Color = Color::from_rgb(0.906, 0.925, 0.953); // #E7ECF3
pub const C_SYSTEM: Color = Color::from_rgb(0.082, 0.106, 0.137); // #151B23 системные события

// ─────────────── аватары (§6) ───────────────

pub const C_AVATAR_CHAT_BG: Color = C_ACCENT_SOFT; // #1B3A4D
pub const C_AVATAR_CHAT_TEXT: Color = C_TEXT;
pub const C_AVATAR_PEER_BG: Color = Color::from_rgb(0.149, 0.192, 0.243); // #26313E
pub const C_AVATAR_PEER_TEXT: Color = Color::from_rgb(0.906, 0.925, 0.953); // #E7ECF3

// ─────────────── типографика (GPT_DESIGN_SPEC §1) ───────────────
// Fira Sans, 4 веса встроены через Settings::font (assets/fonts/*.ttf):
// fontdb индексирует все начертания под семейством "Fira Sans",
// iced_graphics сопоставляет Weight → usWeightClass (400/500/600/700).

pub const FONT_FAMILY: &str = "Fira Sans";

/// Regular 400 — основной текст.
pub const F_REGULAR: Font = Font {
    family: font::Family::Name(FONT_FAMILY),
    weight: font::Weight::Normal,
    ..Font::DEFAULT
};

/// Medium 500 — подписи кнопок, nav, label полей, имена в строках.
pub const F_MEDIUM: Font = Font {
    family: font::Family::Name(FONT_FAMILY),
    weight: font::Weight::Medium,
    ..Font::DEFAULT
};

/// SemiBold 600 — заголовки, ники, unread badge.
pub const F_SEMIBOLD: Font = Font {
    family: font::Family::Name(FONT_FAMILY),
    weight: font::Weight::Semibold,
    ..Font::DEFAULT
};

/// Bold 700 — редко (бренд-название при необходимости).
pub const F_BOLD: Font = Font {
    family: font::Family::Name(FONT_FAMILY),
    weight: font::Weight::Bold,
    ..Font::DEFAULT
};

pub const FONT_TITLE: f32 = 24.0; // title 24/600 — заголовок экрана
pub const FONT_HEADING: f32 = 18.0; // heading 18/600 — секции, top-bar
pub const FONT_SUB: f32 = 16.0; // subheading 16/500 — имя чата в шапке
pub const FONT_BODY: f32 = 15.0; // body — основной текст, сообщения
pub const FONT_BODY_COMPACT: f32 = 14.0; // body_compact — строки списков
pub const FONT_BUTTON: f32 = 14.0; // button 14/500
pub const FONT_LABEL: f32 = 13.0; // label 13/500 — label полей
pub const FONT_CAPTION: f32 = 12.0; // caption — время, short ID
pub const FONT_SMALL: f32 = 11.0; // unread badge, статус профиля (§6, §8)

// обратная совместимость имён
pub const FONT_H1: f32 = FONT_TITLE;
pub const FONT_H2: f32 = FONT_HEADING;
pub const FONT_H3: f32 = FONT_SUB;
pub const FONT_BODY_SMALL: f32 = FONT_BODY_COMPACT;
pub const FONT_MONO: f32 = 12.0; // technical (§1)

// ─────────────── отступы (база 4, §10) ───────────────

pub const SPACE_1: f32 = 4.0;
pub const SPACE_2: f32 = 8.0;
pub const SPACE_3: f32 = 12.0;
pub const SPACE_4: f32 = 16.0;
pub const SPACE_5: f32 = 20.0;
pub const SPACE_6: f32 = 24.0;
pub const SPACE_8: f32 = 32.0;

/// Минимальная touch-цель (§11.4).
pub const TOUCH_TARGET: f32 = 48.0;

// ─────────────── радиусы (§10) ───────────────

pub const RADIUS_SM: f32 = 6.0; // checkbox, небольшие бейджи
pub const RADIUS_MD: f32 = 12.0; // поля, кнопки, nav item
pub const RADIUS_LG: f32 = 14.0; // пузыри, карточки
pub const RADIUS_XL: f32 = 16.0; // большие панели, drawer
pub const RADIUS_PILL: f32 = 999.0; // unread, статусы, чипы

// ─────────────── responsive ───────────────
// Логические px ширины окна.

pub const BP_MEDIUM_MIN: f32 = 600.0; // < 600 — Compact
pub const BP_EXPANDED_MIN: f32 = 900.0; // 600–899 — Medium
pub const BP_WIDE_MIN: f32 = 1200.0; // 900–1199 — Expanded; ≥1200 — Wide

/// Ширина drawer на Compact: min(304, 86% доступной ширины) (§11.2).
pub const DRAWER_MAX: f32 = 340.0;
pub const DRAWER_WIDTH_FRACTION: f32 = 0.88;

/// Max-width контента настроек (§11.5).
pub const SETTINGS_MAX_WIDTH: f32 = 760.0;

/// Desktop sidebar: 256 px (§8).
pub const RAIL_WIDTH: f32 = 64.0;
pub const CHAT_LIST_WIDTH: f32 = 284.0;
pub const SIDEBAR_WIDTH: f32 = RAIL_WIDTH + CHAT_LIST_WIDTH; // рейка + список чатов

/// Брейкпоинт по логической ширине окна.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Breakpoint {
    /// < 600 px — телефон: drawer-навигация вместо сайдбара.
    Compact,
    /// 600–899 px.
    Medium,
    /// 900–1199 px.
    Expanded,
    /// ≥ 1200 px.
    Wide,
}

/// Breakpoint по ширине окна (логические px — iced отдаёт уже нормализованные).
pub fn breakpoint_for(width: f32) -> Breakpoint {
    if width < BP_MEDIUM_MIN {
        Breakpoint::Compact
    } else if width < BP_EXPANDED_MIN {
        Breakpoint::Medium
    } else if width < BP_WIDE_MIN {
        Breakpoint::Expanded
    } else {
        Breakpoint::Wide
    }
}