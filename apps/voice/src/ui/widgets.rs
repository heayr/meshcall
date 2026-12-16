//! Виджеты и стили: иконки/SVG-кэш, кнопки, тумблер, аватар, инпуты, микрофон.

use crate::*;
use crate::ui::theme::*;
use iced::widget::{
    button, center, column, container, row, rule, space, svg, text, toggler, Svg,
};
use iced::widget::image::Handle;
use iced::{
    Alignment, Background, Border, Color, Element, Fill, Pixels, Theme,
};
use std::sync::{Mutex, OnceLock};

pub(crate) fn px(v: f32, s: f32) -> Pixels {
    Pixels(v * s)
}

/// Бренд-логотип Meshcall (GPT_DESIGN_SPEC §8/§9): 32×32 в сайдбаре/drawer.
pub(crate) const BRAND_ICON: &[u8] = include_bytes!("../../../../assets/icon.png");

/// Кэш image::Handle бренда: свежий handle каждый кадр → ре-декод PNG → мерцание.
pub(crate) static BRAND_HANDLE: OnceLock<Handle> = OnceLock::new();

pub(crate) fn brand_handle() -> Handle {
    BRAND_HANDLE
        .get_or_init(|| Handle::from_bytes(bytes::Bytes::copy_from_slice(BRAND_ICON)))
        .clone()
}

/// Реальные SVG-иконки (assets/icons/) — вместо текстовых глифов (§1).
pub(crate) const ICON_NAV_CHAT: &[u8] = include_bytes!("../../../../assets/icons/nav_chat.svg");
pub(crate) const ICON_NAV_CHAT_ACTIVE: &[u8] = include_bytes!("../../../../assets/icons/nav_chat_active.svg");
pub(crate) const ICON_NAV_SETTINGS: &[u8] = include_bytes!("../../../../assets/icons/nav_settings.svg");
pub(crate) const ICON_NAV_SETTINGS_ACTIVE: &[u8] = include_bytes!("../../../../assets/icons/nav_settings_active.svg");
pub(crate) const ICON_SEARCH: &[u8] = include_bytes!("../../../../assets/icons/search.svg");
pub(crate) const ICON_SEND: &[u8] = include_bytes!("../../../../assets/icons/send.svg");
pub(crate) const ICON_SEND_DISABLED: &[u8] = include_bytes!("../../../../assets/icons/send_disabled.svg");
pub(crate) const ICON_CLOSE: &[u8] = include_bytes!("../../../../assets/icons/close.svg");
pub(crate) const ICON_MORE: &[u8] = include_bytes!("../../../../assets/icons/more.svg");
pub(crate) const ICON_MINUS: &[u8] = include_bytes!("../../../../assets/icons/minus.svg");
pub(crate) const ICON_PLUS: &[u8] = include_bytes!("../../../../assets/icons/plus.svg");

/// Кэш svg::Handle по указателю статического массива байтов.
/// Свежий handle каждый кадр = новый id → рендерер ре-растеризует SVG → мерцание.
pub(crate) fn svg_handle(bytes: &'static [u8]) -> svg::Handle {
    static CACHE: OnceLock<Mutex<Vec<(&'static [u8], svg::Handle)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(guard) = cache.lock() {
        if let Some((_, handle)) =
            guard.iter().find(|(b, _)| std::ptr::eq(b.as_ptr(), bytes.as_ptr()))
        {
            return handle.clone();
        }
    }
    let handle = svg::Handle::from_memory(bytes);
    if let Ok(mut guard) = cache.lock() {
        guard.push((bytes, handle.clone()));
    }
    handle
}

/// SVG-иконка фиксированного размера (§8: nav 20 px, search 16 px).
/// Цвета вшиты в SVG — hover-перекраска вложения невозможна (отклонение iced).
pub(crate) fn icon(bytes: &'static [u8], size: f32, s: f32) -> Svg<'static> {
    Svg::new(svg_handle(bytes))
        .width(px(size, s))
        .height(px(size, s))
}

/// Тумблер §4: корпус 44×24, r12, ползунок 18, inset 3, travel 20 px.
/// Статусы Active/Hovered/Disabled несут is_toggled — вся таблица состояний.
pub(crate) fn toggle(is_on: bool, msg: Message, s: f32) -> Element<'static, Message> {
    toggler(is_on)
        .on_toggle(move |_| msg.clone())
        .size(px(24.0, s))
        .width(px(44.0, s))
        .style(move |_theme: &Theme, status: toggler::Status| {
            let on = match status {
                toggler::Status::Active { is_toggled } => is_toggled,
                toggler::Status::Hovered { is_toggled } => is_toggled,
                toggler::Status::Disabled { is_toggled } => is_toggled,
            };
            let (body, thumb) = match status {
                toggler::Status::Disabled { .. } => (
                    if on {
                        Color::from_rgb(0.208, 0.267, 0.361) // #35445C
                    } else {
                        Color::from_rgb(0.133, 0.169, 0.220) // #222B38
                    },
                    if on { C_MUTED } else { Color::from_rgb(0.337, 0.380, 0.443) }, // #566171
                ),
                toggler::Status::Hovered { .. } => (
                    if on {
                        Color::from_rgb(0.525, 0.655, 1.000) // #86A7FF
                    } else {
                        Color::from_rgb(0.275, 0.325, 0.400) // #465366
                    },
                    if on { Color::WHITE } else { C_TEXT },
                ),
                toggler::Status::Active { .. } => (
                    if on { C_PRIMARY } else { C_BORDER }, // #7298FF / #303B4A
                    if on { Color::WHITE } else { C_TEXT_SECONDARY }, // #FFFFFF / #AAB5C4
                ),
            };
            toggler::Style {
                background: Background::Color(body),
                background_border_width: 0.0,
                background_border_color: Color::TRANSPARENT,
                foreground: Background::Color(thumb),
                foreground_border_width: 0.0,
                foreground_border_color: Color::TRANSPARENT,
                // padding_ratio 0.125 при высоте 24 → inset 3 px, ползунок 18 px.
                padding_ratio: 0.125,
                border_radius: Some(iced::border::Radius::from(12.0 * s)),
                text_color: Some(C_TEXT),
            }
        })
        .into()
}

/// Инициалы для аватара: первые буквы слов в верхнем регистре (до 2).
pub(crate) fn initials(name: &str) -> String {
    let mut out: Vec<String> = name
        .split_whitespace()
        .filter_map(|w| w.chars().next().map(|c| c.to_uppercase().collect::<String>()))
        .take(2)
        .collect();
    if out.is_empty() {
        if let Some(c) = name.chars().next() {
            out.push(c.to_uppercase().to_string());
        } else {
            out.push("?".to_string());
        }
    }
    out.join("")
}

/// Аватар с инициалами (§6): скруглённый квадрат, r = size×14/40 (при 40 px → 14),
/// инициалы ~35% размера, 600. Чат — accent, пир — нейтральный.
pub(crate) fn avatar(bg: Color, fg: Color, label: String, size: f32, s: f32) -> Element<'static, Message> {
    // text(...).center() не центрирует (width==content); нужен виджет center()
    // внутри контейнера — иначе инициалы прижимаются к левому верхнему углу.
    container(
        center(
            text(label)
                .size(px(0.35 * size, s))
                .color(fg)
                .font(F_SEMIBOLD),
        ),
    )
    .width(px(size, s))
    .height(px(size, s))
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(bg)),
        border: Border::default().rounded(size * 14.0 / 40.0 * s),
        ..Default::default()
    })
    .into()
}

/// Точка-статус (§6): 9 px, кольцо 2 px цвета панели вокруг.
pub(crate) fn status_dot(color: Color, s: f32) -> Element<'static, Message> {
    container(space::horizontal())
        .width(px(9.0, s))
        .height(px(9.0, s))
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(color)),
            border: Border::default()
                .rounded(4.5 * s)
                .color(C_PANEL)
                .width(2.0 * s),
            ..Default::default()
        })
        .into()
}

/// Вертикальный accent-индикатор выбранного пункта (3×24, §3/§8).
pub(crate) fn select_indicator(active: bool, s: f32) -> Element<'static, Message> {
    container(space::horizontal())
        .width(px(3.0, s))
        .height(px(24.0, s))
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(if active {
                C_PRIMARY
            } else {
                Color::TRANSPARENT
            })),
            ..Default::default()
        })
        .into()
}

// ─────────────── кнопки и секции ───────────────

pub(crate) fn nav_button(
    icon_bytes: &'static [u8],
    label: &str,
    active: bool,
    msg: Message,
    s: f32,
) -> Element<'static, Message> {
    // §3/§8: nav-пункт 44 px (pad 12 + иконка 20), r10; активный — подложка
    // #202F49 + accent-индикатор слева, gap 12, label 14/500, hover #252F3D.
    let content = row![
        select_indicator(active, s),
        icon(icon_bytes, 20.0, s),
        text(label.to_string())
            .size(px(14.0, s))
            .font(F_MEDIUM)
            .width(Fill),
    ]
    .spacing(px(12.0, s))
    .align_y(Alignment::Center)
    .width(Fill);
    button(content)
        .width(Fill)
        .padding([12.0 * s, 12.0 * s])
        .style(move |_theme: &Theme, status: button::Status| {
            let bg = if active {
                Some(Background::Color(C_SELECTED))
            } else if matches!(status, button::Status::Hovered) {
                Some(Background::Color(C_SURFACE_HOVER))
            } else if matches!(status, button::Status::Pressed) {
                Some(Background::Color(C_SURFACE_PRESSED))
            } else {
                None
            };
            button::Style {
                background: bg,
                text_color: if active { C_TEXT } else { C_TEXT_SECONDARY },
                border: Border::default().rounded(10.0 * s),
                ..Default::default()
            }
        })
        .on_press(msg)
        .into()
}

pub(crate) fn primary_button(label: &str, msg: Option<Message>, s: f32) -> Element<'static, Message> {
    // §3: primary 40 px (pad 9/16 + 14 px текст), r10, тёмный текст на accent;
    // disabled — #283449 / #65748B.
    button(
        text(label.to_string())
            .size(px(14.0, s))
            .color(crate::ui::theme::BTN_PRIMARY_TEXT),
    )
    .padding([9.0 * s, 16.0 * s])
    .style(move |_theme: &Theme, status: button::Status| {
        let (background, text_color) = match status {
            button::Status::Disabled => (
                Some(Background::Color(crate::ui::theme::BTN_DISABLED_BG)),
                crate::ui::theme::BTN_DISABLED_TEXT,
            ),
            button::Status::Hovered => (
                Some(Background::Color(crate::ui::theme::BTN_PRIMARY_HOVER)),
                crate::ui::theme::BTN_PRIMARY_TEXT,
            ),
            button::Status::Pressed => (
                Some(Background::Color(crate::ui::theme::BTN_PRIMARY_PRESSED)),
                crate::ui::theme::BTN_PRIMARY_TEXT,
            ),
            button::Status::Active => (
                Some(Background::Color(C_PRIMARY)),
                crate::ui::theme::BTN_PRIMARY_TEXT,
            ),
        };
        button::Style {
            background,
            text_color,
            border: Border::default().rounded(10.0 * s),
            ..Default::default()
        }
    })
    .on_press_maybe(msg)
    .into()
}

pub(crate) fn ghost_button(label: &str, msg: Message, s: f32) -> Element<'static, Message> {
    // §3: ghost — прозрачный фон, текст #AAB5C4, hover #252F3D, без рамки.
    button(text(label.to_string()).size(px(13.0, s)).color(C_TEXT_SECONDARY))
        .padding([8.0 * s, 12.0 * s])
        .style(move |_theme: &Theme, status: button::Status| {
            let background = match status {
                button::Status::Hovered | button::Status::Pressed => {
                    Some(Background::Color(C_SURFACE_HOVER))
                }
                _ => None,
            };
            button::Style {
                background,
                text_color: C_TEXT_SECONDARY,
                border: Border::default().rounded(10.0 * s),
                ..Default::default()
            }
        })
        .on_press(msg)
        .into()
}

/// Кнопка-иконка (§1): вместо текстовых глифов — SVG; квадрат под контент + pad.
pub(crate) fn icon_ghost_button(
    icon_bytes: &'static [u8],
    icon_size: f32,
    msg: Message,
    s: f32,
) -> Element<'static, Message> {
    button(icon(icon_bytes, icon_size, s))
        .padding([6.0 * s, 6.0 * s])
        .style(move |_theme: &Theme, status: button::Status| {
            let background = match status {
                button::Status::Hovered | button::Status::Pressed => {
                    Some(Background::Color(C_SURFACE_HOVER))
                }
                _ => None,
            };
            button::Style {
                background,
                text_color: C_TEXT_SECONDARY,
                border: Border::default().rounded(8.0 * s),
                ..Default::default()
            }
        })
        .on_press(msg)
        .into()
}

/// Кнопка-действие у полей ввода сайдбара (§8): вторичная подложка #222B38,
/// hover/pressed #2A3544, r10; pad 10 + текст 14 — высота как у инпута.
pub(crate) fn util_button(label: &str, msg: Message, s: f32) -> Element<'static, Message> {
    button(text(label.to_string()).size(px(14.0, s)).color(C_TEXT))
        .padding([10.0 * s, 14.0 * s])
        .style(move |_theme: &Theme, status: button::Status| button::Style {
            background: Some(Background::Color(match status {
                button::Status::Hovered | button::Status::Pressed => {
                    Color::from_rgb(0.165, 0.208, 0.267) // #2A3544
                }
                _ => C_SURFACE_RAISED, // #222B38
            })),
            text_color: C_TEXT,
            border: Border::default().rounded(10.0 * s),
            ..Default::default()
        })
        .on_press(msg)
        .into()
}

/// Кнопка для белой QR-панели: тёмный текст, светлый фон.
pub(crate) fn copy_link_button(label: &str, s: f32) -> Element<'static, Message> {
    button(text(label.to_string()).size(px(12.0, s)).color(Color::from_rgb(0.15, 0.15, 0.20)))
        .padding(8.0 * s)
        .style(move |_theme: &Theme, status: button::Status| button::Style {
            background: Some(Background::Color(
                if matches!(status, button::Status::Hovered | button::Status::Pressed) {
                    Color::from_rgb(0.88, 0.88, 0.92)
                } else {
                    Color::from_rgb(0.97, 0.97, 0.98)
                },
            )),
            text_color: Color::from_rgb(0.15, 0.15, 0.20),
            border: Border::default()
                .rounded(8.0 * s)
                .color(Color::from_rgb(0.70, 0.70, 0.76))
                .width(px(1.0, s)),
            ..Default::default()
        })
        .on_press(Message::CopyInvite)
        .into()
}

pub(crate) fn subtle_rule(s: f32) -> Element<'static, Message> {
    rule::horizontal(px(1.0, s))
        .style(move |_theme| rule::Style {
            color: C_BORDER_SUBTLE,
            radius: iced::border::Radius::default(),
            fill_mode: rule::FillMode::Full,
            snap: false,
        })
        .into()
}

pub(crate) fn section<'a>(title: &str, s: f32, body: Element<'a, Message>) -> Element<'a, Message> {
    // §5: карточка — #1B222D, рамка #303B4A, r14; заголовок 16/medium.
    container(
        column![text(title.to_string()).size(px(16.0, s)).color(C_TEXT), subtle_rule(s), body]
            .spacing(px(12.0, s))
            .width(Fill),
    )
    .padding(16.0 * s)
    .width(Fill)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(C_CARD)),
        border: Border::default().rounded(14.0 * s).color(C_BORDER),
        ..Default::default()
    })
    .into()
}

/// Подпись поля (§4): 13 px, #AAB5C4, над инпутом (gap 6 задаёт колонка).


/// Стили поля ввода (§5): фон #131922, рамка 1 px #303B4A, r10;
/// hover — #151E2A/#465366; focus — рамка 2 px #7298FF (заменяет default).
/// Placeholder = size поля (15 px, #788596) — отдельного placeholder-size у iced нет.
pub(crate) fn input_style(status: iced::widget::text_input::Status) -> iced::widget::text_input::Style {
    use iced::widget::text_input::Status;
    let (bg, border_color, border_width) = match status {
        Status::Focused { .. } => (
            Color::from_rgb(0.082, 0.118, 0.165), // #151E2A
            C_PRIMARY,                            // #7298FF
            2.0,
        ),
        Status::Hovered => (
            Color::from_rgb(0.082, 0.118, 0.165), // #151E2A
            Color::from_rgb(0.275, 0.325, 0.400), // #465366
            1.0,
        ),
        Status::Disabled => (
            C_CARD,                               // #1B222D
            C_BORDER_SUBTLE,                      // #252E3A
            1.0,
        ),
        Status::Active => (C_SURFACE_INPUT, C_BORDER, 1.0),
    };
    iced::widget::text_input::Style {
        background: Background::Color(bg),
        border: Border::default()
            .rounded(10.0 * 1.0)
            .color(border_color)
            .width(Pixels(border_width)),
        icon: C_MUTED,
        placeholder: C_MUTED, // #788596
        value: C_TEXT,
        selection: C_PRIMARY,
    }
}

pub(crate) fn styled_input<'a>(input: iced::widget::TextInput<'a, Message>) -> iced::widget::TextInput<'a, Message> {
    input
        .padding([10.0, 12.0])
        .style(move |_theme: &Theme, status| input_style(status))
}

/// Иконка микрофона (§7.4) — вектор: Fira Sans не содержит графических глифов,
/// эмодзи на Android рендерятся пустыми блоками, поэтому рисуем примитивами.
pub(crate) fn mic_icon(color: Color, s: f32) -> Element<'static, Message> {
    let solid = move |_theme: &Theme| container::Style {
        background: Some(Background::Color(color)),
        ..Default::default()
    };
    column![
        container(space::horizontal())
            .width(px(10.0, s))
            .height(px(14.0, s))
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(color)),
                border: Border::default().rounded(5.0 * s),
                ..Default::default()
            }),
        container(space::horizontal())
            .width(px(2.0, s))
            .height(px(3.0, s))
            .style(solid),
        container(space::horizontal())
            .width(px(10.0, s))
            .height(px(2.0, s))
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(color)),
                border: Border::default().rounded(1.0 * s),
                ..Default::default()
            }),
    ]
    .spacing(px(2.0, s))
    .align_x(Alignment::Center)
    .into()
}

/// §3/§7.4: icon-only кнопка 48×48, primary — SVG send, disabled-вариант
/// при пустом сообщении (цвет вшит в SVG).
pub(crate) fn send_icon_button(msg: Option<Message>, s: f32) -> Element<'static, Message> {
    let mut btn = button(icon(
        if msg.is_some() {
            ICON_SEND
        } else {
            ICON_SEND_DISABLED
        },
        20.0,
        s,
    ))
    .width(px(48.0, s))
    .height(px(48.0, s))
    .padding(0.0)
    .style(move |_theme: &Theme, status: button::Status| {
        let bg = match status {
            button::Status::Disabled => BTN_DISABLED_BG,
            button::Status::Hovered => BTN_PRIMARY_HOVER,
            button::Status::Pressed => BTN_PRIMARY_PRESSED,
            button::Status::Active => C_PRIMARY,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: BTN_PRIMARY_TEXT,
            border: Border::default().rounded(12.0 * s),
            ..Default::default()
        }
    });
    if let Some(m) = msg {
        btn = btn.on_press(m);
    }
    btn.into()
}

/// §7.4: кнопка записи голоса 48×48, secondary (bg #222B38, hover #2A3544);
/// muted — danger-фон #3D252B, иконка #F07878. Hover-перекраска вложения
/// невозможна (цвет вшит) — меняется только фон (отклонение iced).
pub(crate) fn mic_icon_button(muted: bool, s: f32) -> Element<'static, Message> {
    let fg = if muted { C_DANGER } else { C_TEXT_SECONDARY };
    let btn = button(mic_icon(if muted { C_DANGER } else { C_TEXT_SECONDARY }, s))
        .width(px(48.0, s))
        .height(px(48.0, s))
        .padding(0.0)
        .style(move |_theme: &Theme, status: button::Status| {
            let bg = match status {
                button::Status::Hovered => Color::from_rgb(0.165, 0.208, 0.267), // #2A3544
                button::Status::Pressed => Color::from_rgb(0.165, 0.208, 0.267), // #2A3544
                button::Status::Active if muted => C_DANGER_SOFT,
                button::Status::Active => C_SURFACE_RAISED,
                _ => if muted { C_DANGER_SOFT } else { C_SURFACE_RAISED },
            };
            button::Style {
                background: Some(Background::Color(bg)),
                text_color: fg,
                border: Border::default().rounded(12.0 * s),
                ..Default::default()
            }
        })
        .on_press(Message::ToggleMic);
    btn.into()
}

// ─────────────── чат ───────────────
