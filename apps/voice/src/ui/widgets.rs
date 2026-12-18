//! Виджеты и стили: иконки/SVG-кэш, кнопки, тумблер, аватар, инпуты, микрофон.

use crate::*;
use crate::ui::theme::*;
use iced::widget::{
    button, center, container, rule, space, svg, text, toggler, Svg,
};
use iced::widget::image::Handle;
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{layout, mouse, overlay, renderer, Clipboard, Layout, Shell, Widget};
use iced::event::Event;
use iced::touch;
use iced::{
    Background, Border, Color, Element, Fill, Length, Pixels, Rectangle, Renderer, Size, Theme,
    Vector,
};
use std::sync::{Mutex, OnceLock};

pub(crate) fn px(v: f32, s: f32) -> Pixels {
    Pixels(v * s)
}

/// Бренд-логотип Meshcall (32–40 px в рейке/drawer).
pub(crate) const BRAND_ICON: &[u8] = include_bytes!("../../../../assets/icon.png");

/// Кэш image::Handle бренда: свежий handle каждый кадр → ре-декод PNG → мерцание.
pub(crate) static BRAND_HANDLE: OnceLock<Handle> = OnceLock::new();

pub(crate) fn brand_handle() -> Handle {
    BRAND_HANDLE
        .get_or_init(|| Handle::from_bytes(bytes::Bytes::copy_from_slice(BRAND_ICON)))
        .clone()
}

/// SVG-иконки (assets/icons/) — вместо текстовых глифов.
pub(crate) const ICON_NAV_CHAT: &[u8] = include_bytes!("../../../../assets/icons/nav_chat.svg");
pub(crate) const ICON_NAV_CHAT_ACTIVE: &[u8] = include_bytes!("../../../../assets/icons/nav_chat_active.svg");
pub(crate) const ICON_NAV_SETTINGS: &[u8] = include_bytes!("../../../../assets/icons/nav_settings.svg");
pub(crate) const ICON_NAV_SETTINGS_ACTIVE: &[u8] = include_bytes!("../../../../assets/icons/nav_settings_active.svg");
pub(crate) const ICON_SEARCH: &[u8] = include_bytes!("../../../../assets/icons/search.svg");
pub(crate) const ICON_SEND: &[u8] = include_bytes!("../../../../assets/icons/send.svg");
pub(crate) const ICON_SEND_DISABLED: &[u8] = include_bytes!("../../../../assets/icons/send_disabled.svg");
pub(crate) const ICON_CLOSE: &[u8] = include_bytes!("../../../../assets/icons/close.svg");
pub(crate) const ICON_CLOSE_MUTED: &[u8] = include_bytes!("../../../../assets/icons/close_muted.svg");
pub(crate) const ICON_MORE: &[u8] = include_bytes!("../../../../assets/icons/more.svg");
pub(crate) const ICON_MINUS: &[u8] = include_bytes!("../../../../assets/icons/minus.svg");
pub(crate) const ICON_PLUS: &[u8] = include_bytes!("../../../../assets/icons/plus.svg");
pub(crate) const ICON_MIC: &[u8] = include_bytes!("../../../../assets/icons/mic.svg");
pub(crate) const ICON_MIC_MUTED: &[u8] = include_bytes!("../../../../assets/icons/mic_muted.svg");
pub(crate) const ICON_PHONE: &[u8] = include_bytes!("../../../../assets/icons/phone.svg");
pub(crate) const ICON_BACK: &[u8] = include_bytes!("../../../../assets/icons/back.svg");
pub(crate) const ICON_PLUS_DARK: &[u8] = include_bytes!("../../../../assets/icons/plus_dark.svg");
pub(crate) const ICON_QR: &[u8] = include_bytes!("../../../../assets/icons/qr.svg");
pub(crate) const ICON_TAB_CHAT: &[u8] = include_bytes!("../../../../assets/icons/tab_chat.svg");
pub(crate) const ICON_TAB_CHAT_ACTIVE: &[u8] = include_bytes!("../../../../assets/icons/tab_chat_active.svg");
pub(crate) const ICON_TAB_CALLS: &[u8] = include_bytes!("../../../../assets/icons/tab_calls.svg");
pub(crate) const ICON_TAB_CALLS_ACTIVE: &[u8] = include_bytes!("../../../../assets/icons/tab_calls_active.svg");
pub(crate) const ICON_TAB_CONTACTS: &[u8] = include_bytes!("../../../../assets/icons/tab_contacts.svg");
pub(crate) const ICON_TAB_CONTACTS_ACTIVE: &[u8] = include_bytes!("../../../../assets/icons/tab_contacts_active.svg");
pub(crate) const ICON_TAB_SETTINGS: &[u8] = include_bytes!("../../../../assets/icons/tab_settings.svg");
pub(crate) const ICON_TAB_SETTINGS_ACTIVE: &[u8] = include_bytes!("../../../../assets/icons/tab_settings_active.svg");
pub(crate) const ICON_CALL_ACCEPT: &[u8] = include_bytes!("../../../../assets/icons/call_accept.svg");
pub(crate) const ICON_CALL_END: &[u8] = include_bytes!("../../../../assets/icons/call_end.svg");
pub(crate) const ICON_MIC_WHITE: &[u8] = include_bytes!("../../../../assets/icons/mic_white.svg");
pub(crate) const ICON_MIC_MUTED_WHITE: &[u8] = include_bytes!("../../../../assets/icons/mic_muted_white.svg");
pub(crate) const ICON_VIDEO: &[u8] = include_bytes!("../../../../assets/icons/video.svg");
pub(crate) const ICON_VIDEO_WHITE: &[u8] = include_bytes!("../../../../assets/icons/video_white.svg");
pub(crate) const ICON_VIDEO_OFF_WHITE: &[u8] = include_bytes!("../../../../assets/icons/video_off_white.svg");
pub(crate) const ICON_CALL_OUT: &[u8] = include_bytes!("../../../../assets/icons/call_out.svg");
pub(crate) const ICON_CALL_IN: &[u8] = include_bytes!("../../../../assets/icons/call_in.svg");
pub(crate) const ICON_CALL_MISSED: &[u8] = include_bytes!("../../../../assets/icons/call_missed.svg");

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

/// SVG-иконка фиксированного размера. Цвета вшиты в SVG — hover-перекраска
/// вложения невозможна (отклонение iced), меняется подложка кнопки.
pub(crate) fn icon(bytes: &'static [u8], size: f32, s: f32) -> Svg<'static> {
    Svg::new(svg_handle(bytes))
        .width(px(size, s))
        .height(px(size, s))
}

/// Тумблер: корпус 44×24, r12, ползунок 18, inset 3.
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
                        Color::from_rgb(0.208, 0.267, 0.361)
                    } else {
                        Color::from_rgb(0.133, 0.169, 0.220)
                    },
                    if on { C_MUTED } else { Color::from_rgb(0.337, 0.380, 0.443) },
                ),
                toggler::Status::Hovered { .. } => (
                    if on { BTN_PRIMARY_HOVER } else { Color::from_rgb(0.275, 0.325, 0.400) },
                    if on { Color::WHITE } else { C_TEXT },
                ),
                toggler::Status::Active { .. } => (
                    if on { C_PRIMARY } else { C_BORDER },
                    if on { Color::WHITE } else { C_TEXT_SECONDARY },
                ),
            };
            toggler::Style {
                background: Background::Color(body),
                background_border_width: 0.0,
                background_border_color: Color::TRANSPARENT,
                foreground: Background::Color(thumb),
                foreground_border_width: 0.0,
                foreground_border_color: Color::TRANSPARENT,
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

/// Круглый аватар с инициалами; bg/fg выбирает вызывающий.
pub(crate) fn avatar(bg: Color, fg: Color, label: String, size: f32, s: f32) -> Element<'static, Message> {
    container(
        center(
            text(label)
                .size(px(0.36 * size, s))
                .color(fg)
                .font(F_SEMIBOLD),
        ),
    )
    .width(px(size, s))
    .height(px(size, s))
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(bg)),
        border: Border::default().rounded(size * 0.5 * s),
        ..Default::default()
    })
    .into()
}

/// Круглый аватар с цветом из палитры по имени/названию (как в мессенджерах).
pub(crate) fn avatar_auto(label: &str, size: f32, s: f32) -> Element<'static, Message> {
    const PALETTE: [(Color, Color); 7] = [
        (Color::from_rgb(0.180, 0.490, 0.478), Color::from_rgb(0.910, 0.980, 0.969)), // teal
        (Color::from_rgb(0.710, 0.416, 0.235), Color::from_rgb(1.000, 0.957, 0.918)), // orange
        (Color::from_rgb(0.424, 0.373, 0.659), Color::from_rgb(0.941, 0.933, 1.000)), // violet
        (Color::from_rgb(0.239, 0.431, 0.620), Color::from_rgb(0.914, 0.961, 1.000)), // blue
        (Color::from_rgb(0.243, 0.486, 0.349), Color::from_rgb(0.910, 0.980, 0.941)), // green
        (Color::from_rgb(0.612, 0.329, 0.482), Color::from_rgb(1.000, 0.933, 0.973)), // rose
        (Color::from_rgb(0.298, 0.357, 0.431), Color::from_rgb(0.933, 0.957, 0.980)), // slate
    ];
    let mut hash: u32 = 2166136261;
    for b in label.bytes() {
        hash ^= b as u32;
        hash = hash.wrapping_mul(16777619);
    }
    let (bg, fg) = PALETTE[(hash as usize) % PALETTE.len()];
    avatar(bg, fg, initials(label), size, s)
}

/// Точка-статус: 9 px, кольцо 2 px цвета панели вокруг.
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

// ─────────────── кнопки ───────────────

pub(crate) fn primary_button(label: &str, msg: Option<Message>, s: f32) -> Element<'static, Message> {
    button(
        text(label.to_string())
            .size(px(13.5, s))
            .font(F_MEDIUM)
            .color(BTN_PRIMARY_TEXT),
    )
    .padding([9.0 * s, 16.0 * s])
    .style(move |_theme: &Theme, status: button::Status| {
        let (background, text_color) = match status {
            button::Status::Disabled => (
                Some(Background::Color(BTN_DISABLED_BG)),
                BTN_DISABLED_TEXT,
            ),
            button::Status::Hovered => (
                Some(Background::Color(BTN_PRIMARY_HOVER)),
                BTN_PRIMARY_TEXT,
            ),
            button::Status::Pressed => (
                Some(Background::Color(BTN_PRIMARY_PRESSED)),
                BTN_PRIMARY_TEXT,
            ),
            button::Status::Active => (
                Some(Background::Color(C_PRIMARY)),
                BTN_PRIMARY_TEXT,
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
    button(text(label.to_string()).size(px(13.0, s)).font(F_MEDIUM).color(C_TEXT_SECONDARY))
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

/// Primary-кнопка на всю ширину (мобильные формы и настройки).
pub(crate) fn primary_button_wide(
    label: &str,
    msg: Option<Message>,
    s: f32,
) -> Element<'static, Message> {
    button(
        text(label.to_string())
            .size(px(14.0, s))
            .font(F_MEDIUM)
            .color(BTN_PRIMARY_TEXT)
            .width(Fill)
            .align_x(iced::alignment::Horizontal::Center),
    )
    .width(Fill)
    .padding([11.0 * s, 14.0 * s])
    .style(move |_theme: &Theme, status: button::Status| {
        let (background, text_color) = match status {
            button::Status::Disabled => (
                Some(Background::Color(BTN_DISABLED_BG)),
                BTN_DISABLED_TEXT,
            ),
            button::Status::Hovered => (
                Some(Background::Color(BTN_PRIMARY_HOVER)),
                BTN_PRIMARY_TEXT,
            ),
            button::Status::Pressed => (
                Some(Background::Color(BTN_PRIMARY_PRESSED)),
                BTN_PRIMARY_TEXT,
            ),
            button::Status::Active => (Some(Background::Color(C_PRIMARY)), BTN_PRIMARY_TEXT),
        };
        button::Style {
            background,
            text_color,
            border: Border::default().rounded(12.0 * s),
            ..Default::default()
        }
    })
    .on_press_maybe(msg)
    .into()
}

/// Secondary-кнопка на всю ширину (групповые действия в настройках).
pub(crate) fn secondary_button_wide(
    label: &str,
    msg: Message,
    s: f32,
) -> Element<'static, Message> {
    button(
        text(label.to_string())
            .size(px(14.0, s))
            .font(F_MEDIUM)
            .color(C_TEXT)
            .width(Fill)
            .align_x(iced::alignment::Horizontal::Center),
    )
    .width(Fill)
    .padding([11.0 * s, 14.0 * s])
    .style(move |_theme: &Theme, status: button::Status| button::Style {
        background: Some(Background::Color(match status {
            button::Status::Hovered | button::Status::Pressed => BTN_SECONDARY_HOVER,
            _ => BTN_SECONDARY_BG,
        })),
        text_color: C_TEXT,
        border: Border::default().rounded(12.0 * s),
        ..Default::default()
    })
    .on_press(msg)
    .into()
}

/// Круглая кнопка-иконка 44×44: прозрачная, hover-подложка (Telegram-style touch 44+).
pub(crate) fn icon_ghost_button(
    icon_bytes: &'static [u8],
    icon_size: f32,
    msg: Message,
    s: f32,
) -> Element<'static, Message> {
    button(icon(icon_bytes, icon_size, s))
        .width(px(44.0, s))
        .height(px(44.0, s))
        .padding(0.0)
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
                border: Border::default().rounded(22.0 * s),
                ..Default::default()
            }
        })
        .on_press(msg)
        .into()
}

/// Кнопка-иконка с активным состоянием (toggle): при `active` — мягкая
/// подложка. Используется для QR в шапке чата (тап открывает/закрывает).
pub(crate) fn icon_toggle_button(
    icon_bytes: &'static [u8],
    icon_size: f32,
    active: bool,
    msg: Message,
    s: f32,
) -> Element<'static, Message> {
    button(icon(icon_bytes, icon_size, s))
        .width(px(44.0, s))
        .height(px(44.0, s))
        .padding(0.0)
        .style(move |_theme: &Theme, status: button::Status| {
            let background = if active {
                Some(Background::Color(C_ACCENT_SOFT))
            } else {
                match status {
                    button::Status::Hovered | button::Status::Pressed => {
                        Some(Background::Color(C_SURFACE_HOVER))
                    }
                    _ => None,
                }
            };
            button::Style {
                background,
                text_color: C_TEXT_SECONDARY,
                border: Border::default().rounded(22.0 * s),
                ..Default::default()
            }
        })
        .on_press(msg)
        .into()
}

/// Вторичная кнопка для форм/панелей.
pub(crate) fn util_button(label: &str, msg: Message, s: f32) -> Element<'static, Message> {
    button(text(label.to_string()).size(px(13.0, s)).font(F_MEDIUM).color(C_TEXT))
        .padding([9.0 * s, 14.0 * s])
        .style(move |_theme: &Theme, status: button::Status| button::Style {
            background: Some(Background::Color(match status {
                button::Status::Hovered | button::Status::Pressed => BTN_SECONDARY_HOVER,
                _ => BTN_SECONDARY_BG,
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
    button(text(label.to_string()).size(px(12.0, s)).font(F_MEDIUM).color(Color::from_rgb(0.10, 0.12, 0.16)))
        .padding(8.0 * s)
        .style(move |_theme: &Theme, status: button::Status| button::Style {
            background: Some(Background::Color(
                if matches!(status, button::Status::Hovered | button::Status::Pressed) {
                    Color::from_rgb(0.88, 0.90, 0.93)
                } else {
                    Color::from_rgb(0.97, 0.98, 0.99)
                },
            )),
            text_color: Color::from_rgb(0.10, 0.12, 0.16),
            border: Border::default()
                .rounded(8.0 * s)
                .color(Color::from_rgb(0.78, 0.80, 0.84))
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

/// Стили поля ввода: тёмная подложка, r12; focus — рамка accent.
pub(crate) fn input_style(status: iced::widget::text_input::Status) -> iced::widget::text_input::Style {
    use iced::widget::text_input::Status;
    let (bg, border_color, border_width) = match status {
        Status::Focused { .. } => (C_SURFACE_INPUT, C_PRIMARY, 1.5),
        Status::Hovered => (C_SURFACE_INPUT, Color::from_rgb(0.235, 0.302, 0.380), 1.0),
        Status::Disabled => (C_CARD, C_BORDER_SUBTLE, 1.0),
        Status::Active => (C_SURFACE_INPUT, C_BORDER, 1.0),
    };
    iced::widget::text_input::Style {
        background: Background::Color(bg),
        border: Border::default()
            .rounded(12.0)
            .color(border_color)
            .width(Pixels(border_width)),
        icon: C_MUTED,
        placeholder: C_MUTED,
        value: C_TEXT,
        selection: C_PRIMARY,
    }
}

pub(crate) fn styled_input<'a>(input: iced::widget::TextInput<'a, Message>) -> iced::widget::TextInput<'a, Message> {
    input
        .padding([10.0, 12.0])
        .style(move |_theme: &Theme, status| input_style(status))
}

/// Отслеживает, какое текстовое поле в фокусе — для IME-роутинга (Android).
///
/// JNI-мост MeshEdit не знает про поля: коммиты Gboard приходят одним потоком
/// и всегда шли в `app.input` (композер). FocusTracker при нажатии внутри
/// границ ребёнка publishes `Message::FocusedField(kind)` — `app.focused_field`
/// узнаёт цель для IME-коммитов. Событие НЕ capture'ит: TextInput сам ставит
/// фокус и capture'ит нажатие в своих границах, тап мимо полей снимает фокус
/// со всех TextInputs (клавиатура скрывается автоматически).
pub(crate) struct FocusTracker<'a> {
    kind: FocusedFieldKind,
    content: Element<'a, Message>,
}

impl<'a> FocusTracker<'a> {
    pub(crate) fn new(content: Element<'a, Message>, kind: FocusedFieldKind) -> Self {
        Self { kind, content }
    }
}

impl<'a> From<FocusTracker<'a>> for Element<'a, Message> {
    fn from(t: FocusTracker<'a>) -> Self {
        Element::new(t)
    }
}

fn input_state(tree: &mut Tree) -> &mut iced::widget::text_input::State<<Renderer as iced::advanced::text::Renderer>::Paragraph> {
    tree.state.downcast_mut::<iced::widget::text_input::State<<Renderer as iced::advanced::text::Renderer>::Paragraph>>()
}

fn utf16_to_grapheme(text: &str, utf16: usize) -> usize {
    let value = iced::widget::text_input::Value::new(text);
    if utf16 == 0 {
        return 0;
    }
    let mut acc = 0usize;
    for i in 0..value.len() {
        let n = value.select(i, i + 1).to_string().encode_utf16().count();
        if acc + n > utf16 {
            return i;
        }
        acc += n;
        if acc == utf16 {
            return i + 1;
        }
    }
    value.len()
}

fn grapheme_to_utf16(text: &str, index: usize) -> usize {
    let value = iced::widget::text_input::Value::new(text);
    value.until(index).to_string().encode_utf16().count()
}

/// Синхронизировать значение/курсор сфокусированного TextInput в Java-IME.
fn sync_input_to_ime(kind: FocusedFieldKind, state: &iced::widget::text_input::State<<Renderer as iced::advanced::text::Renderer>::Paragraph>) {
    if !state.is_focused() || !state.has_window_focus() {
        return;
    }
    let text = state.raw_value();
    let value = iced::widget::text_input::Value::new(text);
    let (start, end) = match state.cursor().state(&value) {
        iced::widget::text_input::cursor::State::Index(i) => (i, i),
        iced::widget::text_input::cursor::State::Selection { start, end } => (start, end),
    };
    let s = grapheme_to_utf16(text, start);
    let e = grapheme_to_utf16(text, end);
    crate::ime_bridge::sync_field_to_java(kind, text, s, e);
}

impl Widget<Message, Theme, Renderer> for FocusTracker<'_> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content.as_widget_mut().operate(
            &mut tree.children[0],
            layout,
            renderer,
            operation,
        );
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        // Press внутри границ → сообщаем, какое поле теперь в фокусе. До
        // делегания: ребёнок capture'ит нажатие, publish уже в очереди.
        let pressed = matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                | Event::Touch(touch::Event::FingerPressed { .. })
        );
        if pressed && cursor.is_over(layout.bounds()) && !shell.is_event_captured() {
            shell.publish(Message::FocusedField(self.kind));
        }

        // Выбор, пришедший из Android IME (UTF-16), переносим в Cursor iced.
        if let Some((s16, e16)) = crate::ime_bridge::take_pending_selection(self.kind) {
            let state = input_state(&mut tree.children[0]);
            let text = state.raw_value().to_string();
            let s = utf16_to_grapheme(&text, s16);
            let e = utf16_to_grapheme(&text, e16);
            if s == e {
                state.move_cursor_to(s);
            } else {
                state.select_range(s, e);
            }
            shell.request_redraw();
        }

        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );

        // Тап/перетаскивание/ввод в iced изменили курсор — отдаём Java.
        sync_input_to_ime(self.kind, input_state(&mut tree.children[0]));
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

/// Обёртка композера: тап по правой круглой кнопке сразу публикует Send и
/// capture'ит событие ДО TextInput. TextInput не видит нажатие «вне поля» и
/// не снимает фокус/клавиатуру; отправка срабатывает с первого тапа.
pub(crate) struct ComposerSendArea<'a> {
    content: Element<'a, Message>,
    button_width: f32,
}

impl<'a> ComposerSendArea<'a> {
    pub(crate) fn new(content: Element<'a, Message>, button_width: f32) -> Self {
        Self {
            content,
            button_width,
        }
    }
}

impl<'a> From<ComposerSendArea<'a>> for Element<'a, Message> {
    fn from(w: ComposerSendArea<'a>) -> Self {
        Element::new(w)
    }
}

impl Widget<Message, Theme, Renderer> for ComposerSendArea<'_> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content.as_widget_mut().operate(
            &mut tree.children[0],
            layout,
            renderer,
            operation,
        );
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let pressed = matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                | Event::Touch(touch::Event::FingerPressed { .. })
        );
        if pressed
            && let Some(pos) = cursor.position()
            && cursor.is_over(layout.bounds())
            && pos.x >= layout.bounds().x + layout.bounds().width - self.button_width
        {
            shell.publish(Message::Send);
            shell.capture_event();
            return;
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

/// TextInput + трекинг фокуса для IME-роутинга. Обёртывать все поля ввода.
pub(crate) fn tracked_input<'a>(
    input: iced::widget::TextInput<'a, Message>,
    kind: FocusedFieldKind,
) -> Element<'a, Message> {
    FocusTracker::new(input.into(), kind).into()
}

// ─────────────── композер ───────────────

/// Круглая кнопка отправки: accent при непустом сообщении, приглушённая — при пустом.
pub(crate) fn send_icon_button(msg: Option<Message>, s: f32) -> Element<'static, Message> {
    let mut btn = button(icon(
        if msg.is_some() {
            ICON_SEND
        } else {
            ICON_SEND_DISABLED
        },
        18.0,
        s,
    ))
    .width(px(44.0, s))
    .height(px(44.0, s))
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
            border: Border::default().rounded(22.0 * s),
            ..Default::default()
        }
    });
    if let Some(m) = msg {
        btn = btn.on_press(m);
    }
    btn.into()
}

/// Круглая кнопка микрофона в композере: нейтральная подложка; mute виден
/// только по иконке (красный перечёркнутый микрофон), без кричащей заливки.
pub(crate) fn mic_icon_button(muted: bool, s: f32) -> Element<'static, Message> {
    button(icon(if muted { ICON_MIC_MUTED } else { ICON_MIC }, 18.0, s))
        .width(px(44.0, s))
        .height(px(44.0, s))
        .padding(0.0)
        .style(move |_theme: &Theme, status: button::Status| {
            let bg = match status {
                button::Status::Hovered | button::Status::Pressed => C_SURFACE_HOVER,
                _ => C_SURFACE_RAISED,
            };
            button::Style {
                background: Some(Background::Color(bg)),
                text_color: C_TEXT_SECONDARY,
                border: Border::default().rounded(22.0 * s),
                ..Default::default()
            }
        })
        .on_press(Message::ToggleMic)
        .into()
}

/// Цветная круглая кнопка с белой иконкой (действия звонка: ответить /
/// отклонить / завершить / микрофон).
pub(crate) fn solid_round_button(
    icon_bytes: &'static [u8],
    icon_size: f32,
    diameter: f32,
    bg: Color,
    msg: Message,
    s: f32,
) -> Element<'static, Message> {
    button(icon(icon_bytes, icon_size, s))
        .width(px(diameter, s))
        .height(px(diameter, s))
        .padding(0.0)
        .style(move |_theme: &Theme, status: button::Status| {
            let bg = match status {
                button::Status::Hovered | button::Status::Pressed => Color { a: 0.82, ..bg },
                _ => bg,
            };
            button::Style {
                background: Some(Background::Color(bg)),
                text_color: Color::WHITE,
                border: Border::default().rounded((diameter * 0.5) * s),
                ..Default::default()
            }
        })
        .on_press(msg)
        .into()
}
