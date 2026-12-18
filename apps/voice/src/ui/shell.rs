//! Оболочка: desktop (рейка + список чатов + контент) и compact (top-bar + нижние табы).

use crate::*;
use super::theme::*;
use super::widgets::*;
use super::chat::chat_screen;
use super::settings::settings_screen;
use super::onboarding::onboarding_screen;
use super::sections::{calls_screen, contacts_screen, chats_screen};
use super::sidebar::{chat_list_panel, new_chat_panel, rail};
use iced::widget::{
    button, column, container, row, space, text, Column, Stack,
};
use iced::{
    Alignment, Background, Border, Color, Element, Fill, Padding, Pixels, Theme,
};

/// Отступ сверху под системную зону Android (вырез/статус-бар): реальные
/// window insets из JNI (физ. px → логические px через плотность экрана).
/// На desktop инсеты нулевые → 0. Не умножаем на ui_scale: высота статус-бара
/// от масштаба интерфейса приложения не зависит.
pub(crate) fn top_inset(app: &App) -> f32 {
    insets_to_logical(app.insets.top)
}

/// Отступ снизу (жест-навигация Android): нижняя панель не под системной зоной.
pub(crate) fn bottom_inset(app: &App) -> f32 {
    insets_to_logical(app.insets.bottom)
}

/// Высота клавиатуры (логические px): композер поднимаем над IME — под
/// edge-to-edge adjustResize окно не ресайзит, клавиатура оверлеит.
pub(crate) fn ime_inset(app: &App) -> f32 {
    insets_to_logical(app.insets.ime)
}

pub(crate) fn view(app: &App) -> Element<'_, Message> {
    let s = app.ui_scale;

    let compact = matches!(
        ui::theme::breakpoint_for(app.win_size.width),
        ui::theme::Breakpoint::Compact | ui::theme::Breakpoint::Medium
    );

    // Жёсткий гейт: аккаунт уровнем 0 — только экран онбординга (регистрация
    // или верификация). Исключение — активный звонок: ринг/связь важнее.
    let gate = (app.account_name.is_none() || app.account_level < 1) && !app.in_call();

    // Пока идёт звонок/ринг — в главной области всегда экран звонка.
    let main = if app.in_call() {
        calls_screen(app, s)
    } else {
        match app.screen {
            // compact: «Чаты» — список; десктоп: список и так колонкой слева.
            Screen::Chats if compact => chats_screen(app, s),
            Screen::Chats => chat_screen(app, s),
            Screen::Chat => chat_screen(app, s),
            Screen::Settings => settings_screen(app, s),
            Screen::Calls => calls_screen(app, s),
            Screen::Contacts => contacts_screen(app, s),
        }
    };

    // Баннер звонка: входящий / исходящий / активный. На экране «Звонки»
    // баннер не нужен — там полноэкранный UI звонка с теми же действиями.
    let banner: Option<Element<'_, Message>> = if app.in_call() || matches!(app.screen, Screen::Calls) {
        None
    } else if let Some(from) = app.incoming {
        let name = app.peer_name(from);
        Some(
            container(
                row![
                    text(format!("Входящий звонок: {}", name)).size(px(13.0, s)).color(C_TEXT),
                    primary_button("Ответить", Some(Message::AnswerCall), s),
                    ghost_button("Отклонить", Message::DeclineCall, s),
                ]
                .spacing(px(10.0, s))
                .align_y(Alignment::Center),
            )
            .padding(8.0 * s)
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(Color::from_rgb(0.16, 0.28, 0.20))),
                border: Border::default().rounded(10.0 * s).color(C_SUCCESS),
                ..Default::default()
            })
            .into(),
        )
    } else if let Some(peer) = app.calling {
        let name = app.peer_name(peer);
        Some(
            container(
                row![
                    text(format!("Звонок: {}…", name)).size(px(13.0, s)).color(C_TEXT),
                    ghost_button("Отменить", Message::CancelCall, s),
                ]
                .spacing(px(10.0, s))
                .align_y(Alignment::Center),
            )
            .padding(8.0 * s)
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(C_CARD)),
                border: Border::default().rounded(10.0 * s).color(C_BORDER),
                ..Default::default()
            })
            .into(),
        )
    } else if let Some(peer) = app.call {
        let name = app.peer_name(peer);
        Some(
            container(
                row![
                    text(format!("Идёт звонок с {}", name)).size(px(13.0, s)).color(C_TEXT),
                    primary_button("Завершить", Some(Message::EndCall), s),
                ]
                .spacing(px(10.0, s))
                .align_y(Alignment::Center),
            )
            .padding(8.0 * s)
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(Color::from_rgb(0.16, 0.22, 0.32))),
                border: Border::default().rounded(10.0 * s).color(C_PRIMARY),
                ..Default::default()
            })
            .into(),
        )
    } else {
        None
    };

    // Тосты: поверх контента, сверху.
    let toasts: Option<Element<'_, Message>> = if app.toasts.is_empty() {
        None
    } else {
        let items: Vec<Element<'_, Message>> = app
            .toasts
            .iter()
            .map(|(t, _)| {
                text(t.as_str())
                    .size(px(12.0, s))
                    .color(C_TEXT)
                    .into()
            })
            .collect();
        Some(
            container(Column::from_vec(items).spacing(px(4.0, s)))
                .padding(8.0 * s)
                .style(move |_theme: &Theme| container::Style {
                    background: Some(Background::Color(C_SURFACE_RAISED)),
                    border: Border::default().rounded(10.0 * s).color(C_BORDER),
                    ..Default::default()
                })
                .into(),
        )
    };

    let mut top_items: Vec<Element<'_, Message>> = Vec::new();
    if let Some(b) = banner {
        top_items.push(b);
    }
    if let Some(t) = toasts {
        top_items.push(t);
    }
    // Интринсическая ширина: оверлей-плашка сверху по центру, не во всю ширину.
    let top: Option<Element<'_, Message>> = if top_items.is_empty() {
        None
    } else {
        Some(
            container(Column::from_vec(top_items).spacing(px(8.0, s)))
                .padding(Padding {
                    top: 8.0 * s + top_inset(app),
                    right: 8.0 * s,
                    bottom: 8.0 * s,
                    left: 8.0 * s,
                })
                .into(),
        )
    };

    // Адаптивная оболочка: Compact/Medium (<900) — top-bar + нижние табы;
    // Expanded/Wide (≥900) — рейка + колонка чатов + контент.
    if gate {
        // Жёсткий гейт: полноэкранный онбординг + тосты поверх.
        let board = onboarding_screen(app, s);
        let base: Element<'_, Message> = container(board)
            .width(Fill)
            .height(Fill)
            .into();
        return match top {
            None => base,
            Some(t) => {
                let overlay: Element<'_, Message> = container(t)
                    .width(Fill)
                    .height(Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Start)
                    .into();
                Stack::from_vec(vec![base])
                    .width(Fill)
                    .height(Fill)
                    .push(overlay)
                    .into()
            }
        };
    }
    if compact {
        compact_shell(app, s, top, main)
    } else {
        let rail_w = ui::theme::RAIL_WIDTH;
        let list_w = (app.win_size.width - rail_w - 320.0).clamp(240.0, ui::theme::CHAT_LIST_WIDTH);
        let base: Element<'_, Message> = container(
            row![
                rail(app, s, rail_w),
                chat_list_panel(app, s, Pixels(list_w)),
                main,
            ]
            .width(Fill)
            .height(Fill),
        )
        .width(Fill)
        .height(Fill)
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(C_BG)),
            ..Default::default()
        })
        .into();

        // Баннер/тосты — оверлей поверх контента (Stack), а не push в колонку:
        // контент не сдвигается при появлении/исчезновании.
        match top {
            None => base,
            Some(t) => {
                let overlay: Element<'_, Message> = container(t)
                    .width(Fill)
                    .height(Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Start)
                    .into();
                Stack::from_vec(vec![base])
                    .width(Fill)
                    .height(Fill)
                    .push(overlay)
                    .into()
            }
        }
    }
}

/// Compact-оболочка: top-bar + контент + нижняя навигация; тосты/баннер —
/// оверлей поверх контента. Ничего не pushится в колонку.
pub(crate) fn compact_shell<'a>(
    app: &'a App,
    s: f32,
    top: Option<Element<'a, Message>>,
    main: Element<'a, Message>,
) -> Element<'a, Message> {
    let main_area: Element<'_, Message> = match top {
        None => container(main).width(Fill).height(Fill).into(),
        Some(t) => {
            let overlay: Element<'_, Message> = container(t)
                .width(Fill)
                .height(Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Start)
                .into();
            Stack::from_vec(vec![container(main).width(Fill).height(Fill).into()])
                .width(Fill)
                .height(Fill)
                .push(overlay)
                .into()
        }
    };
    if app.in_call() {
        // Полноэкранный звонок/видеозвонок: без top-bar и табов.
        return container(main_area)
            .width(Fill)
            .height(Fill)
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(C_BG)),
                ..Default::default()
            })
            .into();
    }
    let col = match app.screen {
        // У чата своя шапка в compact (назад + аватар + название + иконки),
        // у списка чатов — собственная шапка. Отдельный top-bar не нужен.
        Screen::Chats | Screen::Chat => column![main_area].width(Fill).height(Fill),
        _ => column![top_bar(app, s), main_area]
            .spacing(px(4.0, s))
            .width(Fill)
            .height(Fill),
    };
    let content: Element<'_, Message> = container(col)
        .width(Fill)
        .height(Fill)
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(C_BG)),
            ..Default::default()
        })
        .into();

    // Нижняя навигационная панель (Telegram-style): 4 таба (иконка + подпись).
    // Колонкой (не Stack): контент забирает Fill сверху, бар — фикс-высота снизу.
    // bottom_inset: на Android панель не заезжает под зону жест-навигации.
    const BOTTOM_NAV_H: f32 = 58.0;
    let bottom_bar: Element<'_, Message> = container(
        row![
            bottom_tab_button(app.bottom_tab == 0, 0, s),
            bottom_tab_button(app.bottom_tab == 1, 1, s),
            bottom_tab_button(app.bottom_tab == 2, 2, s),
            bottom_tab_button(app.bottom_tab == 3, 3, s),
        ]
        .spacing(px(2.0, s))
        .align_y(Alignment::Center)
        .width(Fill)
    )
    .width(Fill)
    .height(px(BOTTOM_NAV_H, s) + bottom_inset(app))
    .padding(Padding {
        top: 0.0,
        right: 0.0,
        bottom: bottom_inset(app),
        left: 0.0,
    })
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(C_PANEL)),
        border: Border::default()
            .width(px(1.0, s))
            .color(C_BORDER_SUBTLE),
        ..Default::default()
    })
    .into();

    // База: контент + нижняя навигация.
    let base: Element<'_, Message> = column![content, bottom_bar]
        .width(Fill)
        .height(Fill)
        .into();

    if app.new_chat_open {
        // Bottom sheet «Новый чат» (FAB на экране «Чаты»): всё в зоне
        // большого пальца. Тап по затемнению или по крестику закрывает.
        let dismiss: Element<'_, Message> = button(space::horizontal())
            .width(Fill)
            .height(Fill)
            .padding(0.0)
            .style(move |_theme: &Theme, _status: button::Status| button::Style {
                background: Some(Background::Color(C_OVERLAY)),
                ..Default::default()
            })
            .on_press(Message::ToggleNewChat)
            .into();
        let sheet: Element<'_, Message> = container(new_chat_panel(app, s))
            .width(Fill)
            .padding(Padding {
                top: 12.0 * s,
                right: 12.0 * s,
                bottom: 12.0 * s + bottom_inset(app),
                left: 12.0 * s,
            })
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(C_PANEL)),
                border: Border::default()
                    .rounded(
                        iced::border::Radius::new(px(0.0, s))
                            .top_left(px(20.0, s))
                            .top_right(px(20.0, s)),
                    )
                    .width(px(1.0, s))
                    .color(C_BORDER_SUBTLE),
                ..Default::default()
            })
            .into();
        let overlay: Element<'_, Message> = column![dismiss, sheet]
            .width(Fill)
            .height(Fill)
            .into();
        Stack::from_vec(vec![base])
            .width(Fill)
            .height(Fill)
            .push(overlay)
            .into()
    } else {
        base
    }
}

/// Top-bar Compact: крупный заголовок экрана (Звонки / Контакты / Настройки).
pub(crate) fn top_bar(app: &App, s: f32) -> Element<'_, Message> {
    container(
        text(screen_title(app))
            .size(px(23.0, s))
            .font(F_SEMIBOLD)
            .color(C_TEXT),
    )
    .padding(Padding {
        top: 4.0 * s + top_inset(app),
        right: 16.0 * s,
        bottom: 4.0 * s,
        left: 16.0 * s,
    })
    .width(Fill)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(C_PANEL)),
        border: Border::default()
            .width(px(1.0, s))
            .color(C_BORDER_SUBTLE),
        ..Default::default()
    })
    .into()
}

/// Заголовок top-bar Compact: экран или активный чат.
pub(crate) fn screen_title(app: &App) -> String {
    match app.screen {
        Screen::Chats => "Чаты".to_string(),
        Screen::Settings => "Настройки".to_string(),
        Screen::Calls => "Звонки".to_string(),
        Screen::Contacts => "Контакты".to_string(),
        Screen::Chat => match app.chats.get(app.active_chat) {
            Some(c) => app.chat_title(&c.id),
            None => "Чат".to_string(),
        },
    }
}

/// Кнопка нижнего таба (Telegram-style): иконка + подпись, активный — cyan.
fn bottom_tab_button(
    is_active: bool,
    tab_index: usize,
    s: f32,
) -> Element<'static, Message> {
    let labels = ["Чаты", "Звонки", "Контакты", "Настройки"];
    let icon_bytes: &'static [u8] = match (tab_index, is_active) {
        (0, true) => ICON_TAB_CHAT_ACTIVE,
        (0, false) => ICON_TAB_CHAT,
        (1, true) => ICON_TAB_CALLS_ACTIVE,
        (1, false) => ICON_TAB_CALLS,
        (2, true) => ICON_TAB_CONTACTS_ACTIVE,
        (2, false) => ICON_TAB_CONTACTS,
        (_, true) => ICON_TAB_SETTINGS_ACTIVE,
        (_, false) => ICON_TAB_SETTINGS,
    };
    let fg = if is_active { C_PRIMARY } else { C_MUTED };

    button(
        column![
            icon(icon_bytes, 22.0, s),
            text(labels[tab_index].to_string())
                .size(px(11.0, s))
                .font(if is_active { F_MEDIUM } else { F_REGULAR })
                .color(fg),
        ]
        .spacing(px(2.0, s))
        .align_x(Alignment::Center)
        .width(Fill),
    )
    .width(Fill)
    .height(Fill)
    .padding(Padding {
        top: 5.0 * s,
        right: 0.0,
        bottom: 5.0 * s,
        left: 0.0,
    })
    .style(move |_theme: &Theme, _status: button::Status| button::Style {
        background: None,
        text_color: fg,
        border: Border::default().rounded(0.0),
        ..Default::default()
    })
    .on_press(Message::BottomTabSelected(tab_index))
    .into()
}
