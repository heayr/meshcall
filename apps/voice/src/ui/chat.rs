//! Экран чата: шапка, лента сообщений с пузырями, композер, меню и QR-панель.

use crate::*;
use super::theme::*;
use super::widgets::*;
use super::shell::{burger_button, top_inset};
use iced::widget::{
    button, center, column, container, qr_code, row, scrollable, space, text, text_input,
    Column, Row,
};
use iced::{
    Alignment, Background, Border, Color, Element, Fill, Padding, Pixels, Theme,
};

/// Строка чата. `max_w` — макс. ширина пузыря в spec-px (70% ленты, кап 680).
pub(crate) fn chat_line(
    line: &ChatLine,
    idx: usize,
    s: f32,
    max_w: f32,
) -> Element<'static, Message> {
    if line.system {
        return container(
            text(format!("· {} ·", line.text))
                .size(px(12.0, s))
                .color(C_MUTED),
        )
        .padding([5.0 * s, 12.0 * s])
        .max_width(px(max_w, s))
        .center_x(px(max_w, s))
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(C_SYSTEM)),
            border: Border::default().rounded(10.0 * s),
            ..Default::default()
        })
        .into();
    }

    let who = line.who.clone();
    let ts = line.ts.clone();
    let body = line.text.clone();
    let mine = line.mine;

    let mut inner: Vec<Element<'static, Message>> = Vec::new();
    if !who.is_empty() {
        inner.push(
            text(who)
                .size(px(12.0, s))
                .font(F_SEMIBOLD)
                .color(if mine {
                    Color::from_rgba(0.031, 0.067, 0.094, 0.72)
                } else {
                    C_PRIMARY
                })
                .into(),
        );
    }
    inner.push(
        text(body)
            .size(px(15.0, s))
            .color(if mine { C_MINE_TEXT } else { C_THEIRS_TEXT })
            .into(),
    );
    inner.push(
        text(ts)
            .size(px(10.5, s))
            .color(if mine {
                Color::from_rgba(0.031, 0.067, 0.094, 0.55)
            } else {
                C_MUTED
            })
            .into(),
    );

    // Хвост пузыря: у своих приплюснут правый верх, у чужих — левый.
    let radius = if mine {
        iced::border::Radius::new(px(16.0, s)).top_right(px(5.0, s))
    } else {
        iced::border::Radius::new(px(16.0, s)).top_left(px(5.0, s))
    };
    let bubble: Element<'static, Message> =
        container(Column::from_vec(inner).spacing(px(3.0, s)))
            .padding([8.0 * s, 13.0 * s])
            .max_width(px(max_w, s))
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(if mine { C_MINE } else { C_THEIRS })),
                border: Border::default().rounded(radius),
                ..Default::default()
            })
            .into();

    let can_delete = mine
        && line.msg_id.is_some()
        && line
            .sent_at
            .map(|t| t.elapsed() < Duration::from_secs(60))
            .unwrap_or(false);

    if mine {
        let mut cells: Vec<Element<'static, Message>> = vec![bubble];
        if can_delete {
            cells.insert(
                0,
                icon_ghost_button(ICON_CLOSE, 14.0, Message::DeleteLine(idx), s),
            );
        }
        container(Row::from_vec(cells).spacing(px(4.0, s)).align_y(Alignment::End))
            .width(Fill)
            .align_x(iced::alignment::Horizontal::Right)
            .into()
    } else {
        row![bubble, space::horizontal()]
            .spacing(px(6.0, s))
            .width(Fill)
            .align_y(Alignment::End)
            .into()
    }
}

pub(crate) fn chat_screen(app: &App, s: f32) -> Element<'_, Message> {
    let compact = matches!(
        ui::theme::breakpoint_for(app.win_size.width),
        ui::theme::Breakpoint::Compact | ui::theme::Breakpoint::Medium
    );
    let chat_meta = &app.chats[app.active_chat];
    let chat_id = &chat_meta.id;
    let title = app.chat_title(chat_id);

    let online = match chat_id {
        ChatId::Dm(p) => app
            .peers
            .get(p)
            .and_then(|ps| ps.last_spoke)
            .map(|t| t.elapsed() < Duration::from_secs(120))
            .unwrap_or(false),
        _ => false,
    };
    let (status_line, status_color) = match chat_id {
        ChatId::System => ("системный лог · только чтение", C_MUTED),
        ChatId::Group(_) => ("группа", C_MUTED),
        ChatId::Dm(_) if online => ("в сети", C_SUCCESS),
        ChatId::Dm(_) => ("не в сети", C_MUTED),
    };

    // Иконки шапки: звонок (личка), QR (личка/группа) и «⋯».
    // У Dm слот звонка всегда 40 px (пустой при звонке) — QR/⋮ не сдвигаются.
    let call_btn: Element<'_, Message> = match chat_id {
        ChatId::Dm(p)
            if app.call.is_none() && app.calling.is_none() && app.incoming.is_none() =>
        {
            icon_ghost_button(ICON_PHONE, 18.0, Message::CallPeer(*p), s)
        }
        ChatId::Dm(_) => container(space::horizontal())
            .width(px(40.0, s))
            .height(px(40.0, s))
            .into(),
        _ => container(space::horizontal()).width(px(4.0, s)).into(),
    };
    // QR — toggle-кнопка: тап открывает панель, повторный тап закрывает
    // (плюс Escape и системный back — см. subscription.rs / Message::Back).
    let qr_slot: Element<'_, Message> = if chat_id.has_qr() {
        icon_toggle_button(ICON_QR, 18.0, app.qr_open, Message::ToggleQr, s)
    } else {
        container(space::horizontal()).width(px(4.0, s)).into()
    };

    let dot: Element<'static, Message> = if matches!(chat_id, ChatId::Dm(_)) {
        status_dot(if online { C_SUCCESS } else { C_MUTED }, s)
    } else {
        space::horizontal().width(px(0.0, s)).into()
    };
    let title_col: Element<'_, Message> = column![
        text(title.clone()).size(px(16.0, s)).font(F_SEMIBOLD).color(C_TEXT),
        row![
            dot,
            text(status_line.to_string())
                .size(px(12.0, s))
                .color(status_color),
        ]
        .spacing(px(6.0, s))
        .align_y(Alignment::Center),
    ]
    .spacing(px(2.0, s))
    .width(Fill)
    .into();

    let mut header_cells: Vec<Element<'_, Message>> = Vec::new();
    if compact {
        header_cells.push(burger_button(s));
    }
    header_cells.push(avatar_auto(&title, if compact { 36.0 } else { 42.0 }, s));
    header_cells.push(title_col);
    header_cells.push(call_btn);
    header_cells.push(qr_slot);
    header_cells.push(icon_ghost_button(ICON_MORE, 18.0, Message::ToggleMenu, s));
    let header_row = Row::from_vec(header_cells)
        .spacing(px(if compact { 2.0 } else { 4.0 }, s))
        .align_y(Alignment::Center)
        .width(Fill);

    let header: Element<'_, Message> = container(
        column![header_row, subtle_rule(s)]
            .spacing(px(if compact { 8.0 } else { 12.0 }, s))
            .width(Fill),
    )
    .padding(if compact {
        Padding {
            top: top_inset(s) + 8.0 * s,
            right: 12.0 * s,
            bottom: 8.0 * s,
            left: 10.0 * s,
        }
    } else {
        Padding::from([12.0 * s, 20.0 * s])
    })
    .width(Fill)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(C_PANEL)),
        ..Default::default()
    })
    .into();

    // Подменю «⋯»: переименование, удаление и тумблеры контента.
    let menu: Option<Element<'_, Message>> = if app.menu_open {
        let mut items: Vec<Element<'static, Message>> = Vec::new();
        if chat_id.key().is_some() {
            items.push(
                button(
                    text("Переименовать чат")
                        .size(px(13.0, s))
                        .color(C_TEXT_SECONDARY),
                )
                .padding([8.0 * s, 10.0 * s])
                .width(Fill)
                .style(move |_theme: &Theme, status: button::Status| button::Style {
                    background: match status {
                        button::Status::Hovered | button::Status::Pressed => {
                            Some(Background::Color(C_SURFACE_HOVER))
                        }
                        _ => None,
                    },
                    text_color: C_TEXT_SECONDARY,
                    border: Border::default().rounded(8.0 * s),
                    ..Default::default()
                })
                .on_press(Message::OpenRename)
                .into(),
            );
            items.push(
                button(
                    text("Удалить чат")
                        .size(px(13.0, s))
                        .color(C_DANGER),
                )
                .padding([8.0 * s, 10.0 * s])
                .width(Fill)
                .style(move |_theme: &Theme, status: button::Status| button::Style {
                    background: match status {
                        button::Status::Hovered | button::Status::Pressed => {
                            Some(Background::Color(C_DANGER_SOFT))
                        }
                        _ => None,
                    },
                    text_color: C_DANGER,
                    border: Border::default().rounded(8.0 * s),
                    ..Default::default()
                })
                .on_press(Message::DeleteChat)
                .into(),
            );
            items.push(subtle_rule(s));
        }
        items.push(
            row![
                toggle(app.allow_profanity, Message::ToggleProfanity, s),
                text(if app.allow_profanity {
                    "Нецензурная лексика разрешена"
                } else {
                    "Нецензурная лексика скрыта"
                })
                .size(px(13.0, s))
                .color(C_TEXT_SECONDARY),
            ]
            .spacing(px(10.0, s))
            .align_y(Alignment::Center)
            .into(),
        );
        items.push(
            row![
                toggle(app.allow_links, Message::ToggleLinks, s),
                text(if app.allow_links {
                    "Ссылки разрешены"
                } else {
                    "Ссылки заблокированы"
                })
                .size(px(13.0, s))
                .color(C_TEXT_SECONDARY),
            ]
            .spacing(px(10.0, s))
            .align_y(Alignment::Center)
            .into(),
        );
        items.push(
            text("Фильтр запрещённого контента включён всегда.")
                .size(px(11.0, s))
                .color(C_MUTED)
                .into(),
        );
        Some(
            container(
                container(
                    Column::from_vec(items)
                        .spacing(px(5.0, s))
                        .width(Fill),
                )
                .padding(8.0 * s)
                .width(px(280.0, s))
                .style(move |_theme| container::Style {
                    background: Some(Background::Color(C_SURFACE_RAISED)),
                    border: Border::default()
                        .rounded(12.0 * s)
                        .color(C_BORDER)
                        .width(px(1.0, s)),
                    ..Default::default()
                }),
            )
            .width(Fill)
            .align_x(iced::alignment::Horizontal::Right)
            .padding([8.0 * s, 16.0 * s])
            .into(),
        )
    } else {
        None
    };

    // Инлайн-переименование.
    let rename_row: Option<Element<'_, Message>> = if app.rename_open {
        Some(
            container(
                row![
                    styled_input(text_input("Название чата…", &app.rename_draft))
                        .on_input(Message::RenameChanged)
                        .on_submit(Message::SaveRename)
                        .size(px(13.0, s))
                        .width(Fill),
                    ghost_button("Сохранить", Message::SaveRename, s),
                    ghost_button("Отмена", Message::CancelRename, s),
                ]
                .spacing(px(8.0, s))
                .align_y(Alignment::Center)
                .width(Fill),
            )
            .padding(8.0 * s)
            .width(Fill)
            .style(move |_theme| container::Style {
                background: Some(Background::Color(C_CARD)),
                border: Border::default().rounded(12.0 * s).color(C_BORDER_SUBTLE),
                ..Default::default()
            })
            .into(),
        )
    } else {
        None
    };

    // QR-панель: код + ссылка на белой карточке.
    let qr_panel: Option<Element<'_, Message>> =
        match (&app.qr_data, app.qr_open, app.invite.clone()) {
            (Some(data), true, Some(link)) => {
                let cell = if link.len() > 300 { 2.0 } else { 4.0 };
                let preview = if link.len() > 110 {
                    format!("{}…", &link[..110])
                } else {
                    link.clone()
                };
                let caption = if chat_id.has_qr() {
                    "QR или ссылка-приглашение — отправь собеседнику:"
                } else {
                    ""
                };
                Some(
                    container(
                        column![
                            qr_code(data)
                                .cell_size(px(cell, s))
                                .style(|_: &Theme| qr_code::Style {
                                    cell: Color::BLACK,
                                    background: Color::WHITE,
                                }),
                            text(caption.to_string())
                                .size(px(11.0, s))
                                .color(Color::from_rgb(0.35, 0.35, 0.40)),
                            text(preview)
                                .size(px(11.0, s))
                                .color(Color::from_rgb(0.25, 0.25, 0.30))
                                .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                                .width(Pixels(if compact {
                                    (app.win_size.width - 56.0).max(160.0)
                                } else {
                                    320.0 * s
                                })),
                            copy_link_button("Копировать ссылку", s),
                        ]
                        .spacing(px(6.0, s))
                        .align_x(Alignment::Center)
                        .width(Fill),
                    )
                    .padding(12.0 * s)
                    .width(if compact {
                        Pixels((app.win_size.width - 20.0).max(200.0))
                    } else {
                        px(360.0, s)
                    })
                    .style(move |_theme: &Theme| container::Style {
                        background: Some(Background::Color(Color::WHITE)),
                        border: Border::default().rounded(14.0 * s),
                        ..Default::default()
                    })
                    .into(),
                )
            }
            _ => None,
        };

    // Ширина ленты для расчёта max-width пузыря.
    let feed_w = if compact {
        app.win_size.width - 32.0
    } else {
        app.win_size.width - ui::theme::SIDEBAR_WIDTH - 48.0
    };
    let max_w = (0.7 * feed_w).clamp(240.0, 680.0);

    let mut body = column![].spacing(px(6.0, s)).width(Fill).height(Fill);
    if let Some(m) = menu {
        body = body.push(m);
    }
    if let Some(r) = rename_row {
        body = body.push(
            container(r)
                .padding([0.0, if compact { 10.0 * s } else { 20.0 * s }])
                .width(Fill),
        );
    }

    let lines: Vec<Element<'static, Message>> = chat_meta
        .lines
        .iter()
        .enumerate()
        .map(|(idx, line)| chat_line(line, idx, s, max_w))
        .collect();

    let feed: Element<'_, Message> = if lines.is_empty() && !app.qr_open {
        container(
            center(
                column![
                    avatar_auto(&title, 64.0, s),
                    text(title.clone())
                        .size(px(17.0, s))
                        .font(F_SEMIBOLD)
                        .color(C_TEXT),
                    text(match chat_id {
                        ChatId::System => "Здесь появятся события сети и подключений".to_string(),
                        ChatId::Group(_) => "Начните переписку в группе".to_string(),
                        ChatId::Dm(_) => "Напиши первое сообщение".to_string(),
                    })
                    .size(px(13.0, s))
                    .color(C_MUTED),
                ]
                .spacing(px(8.0, s))
                .align_x(Alignment::Center),
            ),
        )
        .width(Fill)
        .height(Fill)
        .into()
    } else {
        let chat = scrollable(
            Column::from_vec(lines)
                .spacing(px(10.0, s))
                .width(Fill),
        )
        .width(Fill)
        .height(Fill)
        .anchor_bottom();
        container(chat)
            .padding(if compact {
                Padding::from([10.0 * s, 10.0 * s])
            } else {
                Padding::from([20.0 * s, 24.0 * s])
            })
            .width(Fill)
            .height(Fill)
            .into()
    };

    if let Some(q) = qr_panel {
        body = body.push(
            container(q)
                .width(Fill)
                .padding([8.0 * s, if compact { 10.0 * s } else { 20.0 * s }])
                .align_x(if compact {
                    iced::alignment::Horizontal::Center
                } else {
                    iced::alignment::Horizontal::Left
                }),
        );
    }
    body = body.push(feed);

    // Композер: поле-пилюля + круглая кнопка микрофона + круглая отправка.
    if chat_id.has_qr() {
        let field = text_input("Написать сообщение…", &app.input)
            .on_input(Message::InputChanged)
            .on_submit(Message::Send)
            .padding(if compact {
                [15.0 * s, 14.0 * s]
            } else {
                [13.0 * s, 16.0 * s]
            })
            .size(px(if compact { 15.0 } else { 14.0 }, s))
            .width(Fill)
            .style(move |_theme: &Theme, status: text_input::Status| {
                let (border_color, border_width) = match status {
                    text_input::Status::Focused { .. } => (C_PRIMARY, 1.5),
                    text_input::Status::Hovered => (C_BORDER, 1.0),
                    text_input::Status::Disabled => (C_BORDER_SUBTLE, 1.0),
                    text_input::Status::Active => (C_BORDER_SUBTLE, 1.0),
                };
                iced::widget::text_input::Style {
                    background: Background::Color(C_SURFACE_INPUT),
                    border: Border::default()
                        .rounded(22.0 * s)
                        .color(border_color)
                        .width(Pixels(border_width)),
                    icon: C_MUTED,
                    placeholder: C_MUTED,
                    value: C_TEXT,
                    selection: C_PRIMARY,
                }
            });
        let input_row = row![
            field,
            mic_icon_button(app.muted, s),
            send_icon_button(
                if app.input.trim().is_empty() {
                    None
                } else {
                    Some(Message::Send)
                },
                s,
            ),
        ]
        .spacing(px(if compact { 6.0 } else { 8.0 }, s))
        .align_y(Alignment::Center)
        .width(Fill);

        body = body.push(
            container(
                container(input_row)
                    .padding(if compact {
                        Padding::from([8.0 * s, 8.0 * s])
                    } else {
                        Padding::from([10.0 * s, 20.0 * s])
                    })
                    .width(Fill),
            )
            .width(Fill)
            .style(move |_theme| container::Style {
                background: Some(Background::Color(C_PANEL)),
                border: Border::default()
                    .width(px(1.0, s))
                    .color(C_BORDER_SUBTLE),
                ..Default::default()
            }),
        );
    } else {
        body = body.push(
            container(
                container(
                    text("Системный лог — только чтение")
                        .size(px(12.0, s))
                        .color(C_MUTED),
                )
                .padding([12.0 * s, 20.0 * s])
                .width(Fill),
            )
            .width(Fill)
            .style(move |_theme| container::Style {
                background: Some(Background::Color(C_PANEL)),
                border: Border::default()
                    .width(px(1.0, s))
                    .color(C_BORDER_SUBTLE),
                ..Default::default()
            }),
        );
    }

    container(column![header, body].width(Fill).height(Fill))
        .width(Fill)
        .height(Fill)
        .style(move |_theme| container::Style {
            background: Some(Background::Color(C_BG)),
            ..Default::default()
        })
        .into()
}
