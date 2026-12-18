//! Экран чата: compact-шапка, лента сообщений, разделители дат,
//! композер над Android IME, меню и QR-панель.

use crate::*;
use super::theme::*;
use super::widgets::*;
use super::shell::{ime_inset, top_inset};

use iced::widget::{
    button, center, column, container, qr_code, row, space, text,
    text_input, Column, Row,
};
use iced::{
    Alignment, Background, Border, Color, Element, Fill, Padding, Pixels, Theme,
};
use time::{Date, OffsetDateTime};

/// Локальная дата сообщения и подпись разделителя.
/// Если sent_unix отсутствует, используем текущую дату: ts хранит только HH:MM
/// и сам по себе не позволяет восстановить день сообщения.
fn message_date(line: &ChatLine, now: OffsetDateTime) -> (Date, String) {
    let date = line
        .sent_unix
        .and_then(|unix| OffsetDateTime::from_unix_timestamp(unix as i64).ok())
        .map(|dt| dt.to_offset(now.offset()).date())
        .unwrap_or_else(|| now.date());

    let label = if date == now.date() {
        "Сегодня".to_string()
    } else if Some(date) == now.date().previous_day() {
        "Вчера".to_string()
    } else {
        format!(
            "{:02}.{:02}.{:04}",
            date.day(),
            date.month() as u8,
            date.year()
        )
    };

    (date, label)
}

/// Центральный разделитель дня в ленте (Telegram-style: по центру, чип).
fn date_divider(label: String, s: f32) -> Element<'static, Message> {
    row![
        space::horizontal(),
        container(
            text(label)
                .size(px(11.5, s))
                .font(F_MEDIUM)
                .color(C_TEXT_SECONDARY),
        )
        .padding([4.0 * s, 12.0 * s])
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(C_SURFACE)),
            border: Border::default().rounded(12.0 * s),
            ..Default::default()
        }),
        space::horizontal(),
    ]
    .width(Fill)
    .align_y(Alignment::Center)
    .into()
}

/// Строка сообщения. max_w — максимальная ширина пузыря в spec-px;
/// selected — сообщение выделено (тап по пузырю → панель действий);
/// receipt — квитанции своих сообщений: (доставлено, прочитано) → ✓/✓✓.
pub(crate) fn chat_line(
    line: &ChatLine,
    idx: usize,
    s: f32,
    max_w: f32,
    selected: bool,
    receipt: Option<(bool, bool)>,
) -> Element<'static, Message> {
    if line.system {
        let chip: Element<'static, Message> = container(
            text(format!("· {} ·", line.text))
                .size(px(12.0, s))
                .color(C_MUTED),
        )
        .padding([5.0 * s, 12.0 * s])
        .max_width(px(max_w, s))
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(C_SYSTEM)),
            border: Border::default().rounded(10.0 * s),
            ..Default::default()
        })
        .into();

        return row![
            space::horizontal(),
            chip,
            space::horizontal(),
        ]
        .width(Fill)
        .align_y(Alignment::Center)
        .into();
    }

    let who = line.who.clone();
    let ts = line.ts.clone();
    let body = line.text.clone();
    let mine = line.mine;

    let mut inner: Vec<Element<'static, Message>> = Vec::new();

    // В Telegram имя отправителя показывается только у входящих (в группах);
    // у своих пузырей его нет.
    if !mine && !who.is_empty() {
        inner.push(
            text(who)
                .size(px(12.0, s))
                .font(F_SEMIBOLD)
                .color(C_PRIMARY)
                .into(),
        );
    }

    inner.push(
        text(body)
            .size(px(15.0, s))
            .color(C_TEXT)
            .into(),
    );

    // Мета-время находится внутри пузыря, в нижней правой части.
    // У своих — галочки статуса: ✓ доставлено, ✓✓ прочитано (акцентом).
    let mut meta: Vec<Element<'static, Message>> = vec![
        space::horizontal().into(),
        text(ts)
            .size(px(10.5, s))
            .color(if mine {
                Color::from_rgba(0.82, 0.91, 0.98, 0.80)
            } else {
                C_MUTED
            })
            .into(),
    ];
    if mine {
        if let Some((delivered, read)) = receipt {
            if read {
                meta.push(
                    text("✓✓")
                        .size(px(10.5, s))
                        .color(C_PRIMARY)
                        .into(),
                );
            } else if delivered {
                meta.push(
                    text("✓")
                        .size(px(10.5, s))
                        .color(Color::from_rgba(0.82, 0.91, 0.98, 0.80))
                        .into(),
                );
            }
        }
    }
    inner.push(
        Row::from_vec(meta)
            .width(Fill)
            .align_y(Alignment::Center)
            .into(),
    );

    let radius = if mine {
        iced::border::Radius::new(px(16.0, s)).top_right(px(5.0, s))
    } else {
        iced::border::Radius::new(px(16.0, s)).top_left(px(5.0, s))
    };

    // Тёмно-синий «свой» пузырь со светлым текстом (Premium Dark, Telegram-like):
    // раньше тут был C_MINE_TEXT (#081118) на тёмном фоне — текст не читался.
    let bubble_color = if mine { C_ACCENT_SOFT } else { C_SURFACE };

    // Выделенное сообщение: подсветка фона + акцентная рамка.
    let bubble: Element<'static, Message> =
        container(Column::from_vec(inner).spacing(px(3.0, s)))
            .padding([8.0 * s, 13.0 * s])
            .max_width(px(max_w, s))
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(if selected {
                    if mine {
                        C_SURFACE_PRESSED
                    } else {
                        C_SURFACE_HOVER
                    }
                } else {
                    bubble_color
                })),
                border: if selected {
                    Border::default()
                        .rounded(radius)
                        .color(C_PRIMARY)
                        .width(px(1.5, s))
                } else {
                    Border::default().rounded(radius)
                },
                ..Default::default()
            })
            .into();

    // Тап по пузырю — выделить сообщение (панель «Копировать»/«Удалить»).
    // Крестик удаления убран: удаление живёт в панели выделения (только свои,
    // окно 60 секунд — то же правило, что было у крестика).
    let bubble: Element<'static, Message> = button(bubble)
        .style(move |_theme: &Theme, _status: button::Status| button::Style {
            background: None,
            text_color: C_TEXT,
            border: Border::default(),
            ..Default::default()
        })
        .on_press(Message::SelectLine(idx))
        .into();

    if mine {
        row![space::horizontal(), bubble]
            .spacing(px(4.0, s))
            .align_y(Alignment::End)
            .width(Fill)
            .into()
    } else {
        row![
            bubble,
            space::horizontal(),
        ]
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

    // Фиксированные слоты не дают кнопкам шапки смещаться между чатами.
    let call_idle = !app.call_busy();
    let call_slot = |icon_bytes: &'static [u8], msg_for: fn(PeerId) -> Message| -> Element<'_, Message> {
        match chat_id {
            ChatId::Dm(p) if call_idle => icon_ghost_button(icon_bytes, 18.0, msg_for(*p), s),
            _ => container(space::horizontal())
                .width(px(44.0, s))
                .height(px(44.0, s))
                .into(),
        }
    };
    let call_btn = call_slot(ICON_PHONE, Message::CallPeer);
    let video_btn = call_slot(ICON_VIDEO, Message::CallPeerVideo);

    let qr_slot: Element<'_, Message> = if chat_id.has_qr() {
        icon_toggle_button(ICON_QR, 18.0, app.qr_open, Message::ToggleQr, s)
    } else {
        container(space::horizontal())
            .width(px(44.0, s))
            .height(px(44.0, s))
            .into()
    };

    let more_slot: Element<'_, Message> = if chat_id.key().is_some() {
        icon_ghost_button(ICON_MORE, 18.0, Message::ToggleMenu, s)
    } else {
        container(space::horizontal())
            .width(px(44.0, s))
            .height(px(44.0, s))
            .into()
    };

    let dot: Element<'static, Message> = if matches!(chat_id, ChatId::Dm(_)) {
        status_dot(if online { C_SUCCESS } else { C_MUTED }, s)
    } else {
        space::horizontal().width(px(0.0, s)).into()
    };

    let title_col: Element<'_, Message> = column![
        text(title.clone())
            .size(px(16.0, s))
            .font(F_SEMIBOLD)
            .color(C_TEXT),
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
        // Назад к списку чатов (Telegram-style chevron слева). Дублируется
        // нижним табом «Чаты», но привычная стрелка должна быть.
        header_cells.push(icon_ghost_button(
            ICON_BACK,
            22.0,
            Message::BottomTabSelected(0),
            s,
        ));
    }

    header_cells.push(avatar_auto(
        &title,
        if compact { 40.0 } else { 42.0 },
        s,
    ));
    header_cells.push(title_col);
    header_cells.push(call_btn);
    header_cells.push(video_btn);
    header_cells.push(qr_slot);
    header_cells.push(more_slot);

    let header_row = Row::from_vec(header_cells)
        .spacing(px(if compact { 2.0 } else { 4.0 }, s))
        .align_y(Alignment::Center)
        .width(Fill);

    let header: Element<'_, Message> = container(
        column![
            header_row,
            subtle_rule(s),
        ]
        .spacing(px(if compact { 8.0 } else { 12.0 }, s))
        .width(Fill),
    )
    .padding(if compact {
        Padding {
            top: top_inset(app) + 6.0 * s,
            right: 8.0 * s,
            bottom: 8.0 * s,
            left: 8.0 * s,
        }
    } else {
        Padding::from([12.0 * s, 20.0 * s])
    })
    .width(Fill)
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(C_PANEL)),
        ..Default::default()
    })
    .into();

    // Меню чата.
    let menu: Option<Element<'_, Message>> = if app.menu_open && chat_id.key().is_some() {
        Some(menu_overlay(s))
    } else {
        None
    };

    // Инлайн-переименование.
    let rename_row: Option<Element<'_, Message>> = if app.rename_open {
        Some(
            container(
                row![
                    tracked_input(
                        styled_input(text_input("Название чата…", &app.rename_draft))
                            .on_input(Message::RenameChanged)
                            .on_submit(Message::SaveRename)
                            .size(px(13.0, s))
                            .width(Fill),
                        FocusedFieldKind::Rename,
                    ),
                    ghost_button("Сохранить", Message::SaveRename, s),
                    ghost_button("Отмена", Message::CancelRename, s),
                ]
                .spacing(px(8.0, s))
                .align_y(Alignment::Center)
                .width(Fill),
            )
            .padding(8.0 * s)
            .width(Fill)
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(C_CARD)),
                border: Border::default()
                    .rounded(12.0 * s)
                    .color(C_BORDER_SUBTLE),
                ..Default::default()
            })
            .into(),
        )
    } else {
        None
    };

    let qr_panel = qr_panel(app, chat_id, compact, s);

    let feed_w = if compact {
        app.win_size.width - 24.0 * s
    } else {
        app.win_size.width - ui::theme::SIDEBAR_WIDTH - 48.0 * s
    };
    let max_w = (0.7 * feed_w).clamp(240.0 * s, 680.0 * s);

    let mut body = column![]
        .spacing(px(6.0, s))
        .width(Fill)
        .height(Fill);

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

    let now = OffsetDateTime::now_local()
        .unwrap_or_else(|_| OffsetDateTime::now_utc());

    let mut feed_items: Vec<Element<'static, Message>> = Vec::new();
    let mut previous_date: Option<Date> = None;

    // Окно ленты: рендерим только хвост (до CHAT_HISTORY_MAX=300 строк вся
    // колонка тяжела на слабом GPU — фриз скролла). «Загрузить ещё» сверху
    // расширяет окно на 80; idx остаётся абсолютным (SelectLine/DeleteLine цела).
    let total = chat_meta.lines.len();
    let start = total.saturating_sub(app.chat_window);
    if start > 0 {
        feed_items.push(
            center(text_button("Загрузить ещё", C_TEXT_SECONDARY, Message::MoreHistory, s)).into(),
        );
    }

    for (idx, line) in chat_meta.lines.iter().enumerate().skip(start) {
        let (date, label) = message_date(line, now);

        if previous_date != Some(date) {
            feed_items.push(date_divider(label, s));
            previous_date = Some(date);
        }

        feed_items.push(chat_line(
            line,
            idx,
            s,
            max_w,
            app.selected_line == Some(idx),
            line.msg_id.and_then(|id| app.receipts.get(&id).copied()),
        ));
    }

    let feed: Element<'_, Message> =
        if feed_items.is_empty() && !app.qr_open {
            container(
                center(
                    column![
                        avatar_auto(&title, 64.0, s),
                        text(title.clone())
                            .size(px(17.0, s))
                            .font(F_SEMIBOLD)
                            .color(C_TEXT),
                        text(match chat_id {
                            ChatId::System => {
                                "Здесь появятся события сети и подключений".to_string()
                            }
                            ChatId::Group(_) => {
                                "Начните переписку в группе".to_string()
                            }
                            ChatId::Dm(_) => {
                                "Напиши первое сообщение".to_string()
                            }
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
            let chat = TouchScroll::new(
                Column::from_vec(feed_items)
                    .spacing(px(10.0, s))
                    .width(Fill),
            )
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

    if let Some(qr) = qr_panel {
        body = body.push(
            container(qr)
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

    // Панель действий выделенного сообщения — над композером.
    if let Some(panel) = selection_panel(app, compact, s) {
        body = body.push(panel);
    }

    // Системный чат доступен только для чтения.
    if chat_id.has_qr() {
        let field = tracked_input(
            text_input("Написать сообщение…", &app.input)
            .on_input(Message::InputChanged)
            .on_submit(Message::Send)
            .padding(if compact {
                [13.0 * s, 14.0 * s]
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
            }),
            FocusedFieldKind::Composer,
        );

        // Кнопка справа всегда «Отправить» (микрофон — в звонках/настройках):
        // пустое поле — disabled-иконка. ComposerSendArea ловит тап по ней до
        // TextInput, чтобы фокус/клавиатура не терялись и отправка шла сразу.
        let trailing: Element<'static, Message> = send_icon_button(
            if app.input.trim().is_empty() {
                None
            } else {
                Some(Message::Send)
            },
            s,
        );

        let input_row = row![field, trailing]
            .spacing(px(8.0, s))
            .align_y(Alignment::Center)
            .width(Fill);

        let input_row: Element<'_, Message> =
            ComposerSendArea::new(input_row.into(), 44.0 * s).into();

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
            // Android IME overlay: поднять композер над клавиатурой.
            .padding(Padding {
                bottom: ime_inset(app),
                ..Default::default()
            })
            .style(move |_theme: &Theme| container::Style {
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
            .style(move |_theme: &Theme| container::Style {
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
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(C_BG)),
            ..Default::default()
        })
        .into()
}

/// Контент выпадающего меню чата.
fn menu_overlay(s: f32) -> Element<'static, Message> {
    let items: Vec<Element<'static, Message>> = vec![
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
    ];

    container(
        container(
            Column::from_vec(items)
                .spacing(px(5.0, s))
                .width(Fill),
        )
        .padding(8.0 * s)
        .width(px(280.0, s))
        .style(move |_theme: &Theme| container::Style {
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
    .into()
}

/// Плоская текстовая кнопка (панель выделения, меню).
fn text_button(label: &str, color: Color, msg: Message, s: f32) -> Element<'static, Message> {
    button(
        text(label.to_string())
            .size(px(13.0, s))
            .color(color),
    )
    .padding([8.0 * s, 12.0 * s])
    .style(move |_theme: &Theme, status: button::Status| button::Style {
        background: match status {
            button::Status::Hovered | button::Status::Pressed => {
                Some(Background::Color(C_SURFACE_HOVER))
            }
            _ => None,
        },
        text_color: color,
        border: Border::default().rounded(8.0 * s),
        ..Default::default()
    })
    .on_press(msg)
    .into()
}

/// Панель действий выделенного сообщения: «Копировать» — всегда,
/// «Удалить» — только своё сообщение в окне 60 секунд (правило крестика),
/// «Отмена» — снять выделение. None — ничего не выделено.
fn selection_panel(app: &App, compact: bool, s: f32) -> Option<Element<'static, Message>> {
    let idx = app.selected_line?;
    let line = app.chats[app.active_chat].lines.get(idx)?;

    let age_is_valid = line
        .sent_at
        .map(|sent| sent.elapsed() < Duration::from_secs(60))
        .or_else(|| {
            line.sent_unix
                .map(|sent| now_unix().saturating_sub(sent) < 60)
        })
        .unwrap_or(false);

    let mut cells: Vec<Element<'static, Message>> = vec![
        space::horizontal().into(),
        text_button("Копировать", C_TEXT_SECONDARY, Message::CopySelected, s),
    ];
    if line.mine && line.msg_id.is_some() && age_is_valid {
        cells.push(text_button("Удалить", C_DANGER, Message::DeleteLine(idx), s));
    }
    cells.push(text_button("Отмена", C_MUTED, Message::SelectLine(idx), s));

    Some(
        container(
            Row::from_vec(cells)
                .spacing(px(8.0, s))
                .align_y(Alignment::Center)
                .width(Fill),
        )
        .padding([6.0 * s, if compact { 10.0 * s } else { 20.0 * s }])
        .width(Fill)
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(C_CARD)),
            border: Border::default()
                .width(px(1.0, s))
                .color(C_BORDER_SUBTLE),
            ..Default::default()
        })
        .into(),
    )
}

/// QR-панель приглашения.
fn qr_panel<'a>(
    app: &'a App,
    chat_id: &'a ChatId,
    compact: bool,
    s: f32,
) -> Option<Element<'a, Message>> {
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
    }
}