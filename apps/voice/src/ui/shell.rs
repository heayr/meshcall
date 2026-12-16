//! Оболочка: desktop/compact шеллы, top-bar, drawer, подписи экранов.

use crate::*;
use super::theme::*;
use super::widgets::*;
use super::chat::chat_screen;
use super::settings::settings_screen;
use super::sidebar::sidebar;
use iced::widget::{
    button, column, container, row, space, text, Column, Stack,
};
use iced::{
    Alignment, Background, Border, Color, Element, Fill, Padding, Pixels, Theme,
};

pub(crate) fn view(app: &App) -> Element<'_, Message> {
    let s = app.ui_scale;
    let main = match app.screen {
        Screen::Chat => chat_screen(app, s),
        Screen::Settings => settings_screen(app, s),
    };

    // Баннер звонка: входящий / исходящий / активный.
    let banner: Option<Element<'_, Message>> = if let Some(from) = app.incoming {
        let name = app.peer_name(from);
        Some(
            container(
                row![
                    text(format!("Входящий звонок: {}", name)).size(px(13.0, s)).color(C_TEXT),
                    primary_button("Ответить", Some(Message::AnswerCall), s),
                    ghost_button("Отклонить", Message::DeclineCall, s),
                ]
                .spacing(px(10.0, s))
                .align_y(Alignment::Center)
                .width(Fill),
            )
            .padding(8.0 * s)
            .width(Fill)
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(Color::from_rgb(0.16, 0.28, 0.20))),
                border: Border::default().rounded(8.0 * s).color(C_SUCCESS),
                ..Default::default()
            })
            .into(),
        )
    } else if let Some(peer) = app.calling {
        let name = app.peer_name(peer);
        Some(
            container(
                row![
                    text(format!("Звонок: {}…", name)).size(px(13.0, s)).color(C_TEXT).width(Fill),
                    ghost_button("Отменить", Message::CancelCall, s),
                ]
                .spacing(px(10.0, s))
                .align_y(Alignment::Center)
                .width(Fill),
            )
            .padding(8.0 * s)
            .width(Fill)
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(C_CARD)),
                border: Border::default().rounded(8.0 * s).color(C_BORDER),
                ..Default::default()
            })
            .into(),
        )
    } else if let Some(peer) = app.call {
        let name = app.peer_name(peer);
        Some(
            container(
                row![
                    text(format!("Идём звонок с {}", name)).size(px(13.0, s)).color(C_TEXT).width(Fill),
                    primary_button("Завершить", Some(Message::EndCall), s),
                ]
                .spacing(px(10.0, s))
                .align_y(Alignment::Center)
                .width(Fill),
            )
            .padding(8.0 * s)
            .width(Fill)
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(Color::from_rgb(0.16, 0.22, 0.32))),
                border: Border::default().rounded(8.0 * s).color(C_PRIMARY),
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
                    background: Some(Background::Color(C_CARD)),
                    border: Border::default().rounded(8.0 * s).color(C_BORDER),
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
    let top: Option<Element<'_, Message>> = if top_items.is_empty() {
        None
    } else {
        Some(
            container(Column::from_vec(top_items).spacing(px(8.0, s)).width(Fill))
                .padding(8.0 * s)
                .width(Fill)
                .into(),
        )
    };

    // Адаптивная оболочка (DESIGN_FOUNDATION §7): Compact (<600) и Medium
    // (600–899) — drawer/top-bar (Medium не держит 250px sidebar);
    // Expanded/Wide (≥900) — сайдбар слева.
    if matches!(
        ui::theme::breakpoint_for(app.win_size.width),
        ui::theme::Breakpoint::Compact | ui::theme::Breakpoint::Medium
    ) {
        compact_shell(app, s, top, main)
    } else {
        let mut col = column![
            row![sidebar(app, s, px(ui::theme::SIDEBAR_WIDTH, s)), main]
                .width(Fill)
                .height(Fill)
        ]
        .width(Fill)
        .height(Fill);
        if let Some(t) = top {
            col = col.push(t);
        }
        container(col)
            .width(Fill)
            .height(Fill)
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(C_BG)),
                ..Default::default()
            })
            .into()
    }
}

/// Compact-оболочка: top-bar flush сверху + контент; drawer — поверх через Stack.
/// Ширина drawer — чистые логические px, ui_scale на неё не влияет (§7).
pub(crate) fn compact_shell<'a>(
    app: &'a App,
    s: f32,
    top: Option<Element<'a, Message>>,
    main: Element<'a, Message>,
) -> Element<'a, Message> {
    let mut col = column![top_bar(app, s)];
    if let Some(t) = top {
        col = col.push(t);
    }
    col = col.push(
        container(main).padding(Padding {
            top: 0.0,
            right: 8.0,
            bottom: 8.0,
            left: 8.0,
        }),
    );
    let content: Element<'_, Message> = container(
        col.spacing(px(8.0, s)).width(Fill).height(Fill),
    )
    .width(Fill)
    .height(Fill)
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(C_BG)),
        ..Default::default()
    })
    .into();

    if !app.drawer_open {
        return content;
    }

    let drawer_w =
        ui::theme::DRAWER_MAX.min(ui::theme::DRAWER_WIDTH_FRACTION * app.win_size.width);
    Stack::from_vec(vec![content])
        .width(Fill)
        .height(Fill)
        .push(
            row![sidebar(app, s, Pixels(drawer_w)), scrim()]
                .width(Fill)
                .height(Fill),
        )
        .into()
}

/// Top-bar Compact: вектор-бургер (☰ нет в Fira Sans — рисуем 3 линии)
/// 48×48 §10 + заголовок 18px; панель C_PANEL.
pub(crate) fn top_bar(app: &App, s: f32) -> Element<'_, Message> {
    let bar = move |color: Color| {
        container(space::horizontal())
            .width(px(22.0, s))
            .height(px(3.0, s))
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(color)),
                border: Border::default().rounded(1.5 * s),
                ..Default::default()
            })
    };
    let burger = button(
        column![bar(C_TEXT), bar(C_TEXT), bar(C_TEXT)]
            .spacing(px(5.0, s))
            .align_x(Alignment::Center),
    )
    .width(px(48.0, s))
    .height(px(48.0, s))
    .padding(0.0)
    .style(move |_theme, status: button::Status| {
        let background = match status {
            button::Status::Hovered | button::Status::Pressed => {
                Some(Background::Color(C_SURFACE_HOVER))
            }
            _ => None,
        };
        button::Style {
            background,
            text_color: C_TEXT,
            border: Border::default().rounded(10.0 * s),
            ..Default::default()
        }
    })
    .on_press(Message::ToggleDrawer);

    container(
        row![burger, text(screen_title(app)).size(px(18.0, s)).color(C_TEXT)]
            .spacing(px(10.0, s))
            .align_y(Alignment::Center)
            .width(Fill),
    )
    .padding([6.0 * s, 10.0 * s])
    .width(Fill)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(C_PANEL)),
        ..Default::default()
    })
    .into()
}

/// Подложка под drawer: тап = закрыть drawer (§2: overlay #080A0FCC).
pub(crate) fn scrim() -> Element<'static, Message> {
    button(space::horizontal())
        .width(Fill)
        .height(Fill)
        .style(move |_theme: &Theme, _status: button::Status| button::Style {
            background: Some(Background::Color(ui::theme::C_OVERLAY)),
            ..Default::default()
        })
        .on_press(Message::CloseDrawer)
        .into()
}

/// Заголовок top-bar Compact: экран или активный чат.
pub(crate) fn screen_title(app: &App) -> String {
    match app.screen {
        Screen::Settings => "Настройки".to_string(),
        Screen::Chat => match app.chats.get(app.active_chat) {
            Some(c) => app.chat_title(&c.id),
            None => "Чат".to_string(),
        },
    }
}
