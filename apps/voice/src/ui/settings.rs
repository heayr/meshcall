//! Экран настроек: Telegram-стиль — группы-карточки (профиль, сеть, аудио,
//! контент, масштаб, восстановление). На compact (<900) формы перестраиваются
//! в одну колонку, кнопки — на всю ширину.

use crate::*;
use mc_protocol::VerificationLevel;
use super::theme::*;
use super::widgets::*;
use super::shell::ime_inset;
use iced::widget::{
    column, container, pick_list, qr_code, row, scrollable, slider, space, text, text_input, Column, Row,
};
use iced::{Alignment, Background, Border, Color, Element, Fill, Padding, Theme};

fn card<'a>(
    children: Vec<Element<'a, Message>>,
    s: f32,
    compact: bool,
) -> Element<'a, Message> {
    container(
        Column::from_vec(children)
            .spacing(px(if compact { 10.0 } else { 12.0 }, s))
            .width(Fill),
    )
    .padding(if compact {
        [14.0 * s, 14.0 * s]
    } else {
        [16.0 * s, 18.0 * s]
    })
    .width(Fill)
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(C_CARD)),
        border: Border::default()
            .rounded(16.0 * s)
            .color(C_BORDER_SUBTLE)
            .width(px(1.0, s)),
        ..Default::default()
    })
    .into()
}

/// Заголовок группы над карточкой: маленький accent-капс + подсказка.
fn group<'a>(
    title: &str,
    hint: &str,
    body: Element<'a, Message>,
    s: f32,
    compact: bool,
) -> Element<'a, Message> {
    let mut head: Vec<Element<'a, Message>> = vec![text(title.to_uppercase())
        .size(px(12.0, s))
        .font(F_SEMIBOLD)
        .color(C_PRIMARY)
        .into()];
    if !hint.is_empty() {
        head.push(
            text(hint.to_string())
                .size(px(12.0, s))
                .color(C_MUTED)
                .into(),
        );
    }
    column![
        container(Column::from_vec(head).spacing(px(2.0, s)).width(Fill)).padding(Padding {
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
            left: if compact { 6.0 * s } else { 4.0 * s },
        }),
        body,
    ]
    .spacing(px(6.0, s))
    .width(Fill)
    .into()
}

fn field_label(label: &str, s: f32) -> Element<'static, Message> {
    text(label.to_string())
        .size(px(11.5, s))
        .font(F_SEMIBOLD)
        .color(C_MUTED)
        .into()
}

fn hint_text(hint: &str, s: f32) -> Element<'static, Message> {
    text(hint.to_string())
        .size(px(12.5, s))
        .color(C_MUTED)
        .into()
}

fn toggle_row(label: &str, is_on: bool, msg: Message, s: f32) -> Element<'static, Message> {
    row![
        column![
            text(label.to_string())
                .size(px(14.5, s))
                .color(C_TEXT),
            text(if is_on { "включено" } else { "выключено" })
                .size(px(12.0, s))
                .color(if is_on { C_PRIMARY } else { C_MUTED }),
        ]
        .spacing(px(2.0, s))
        .width(Fill),
        toggle(is_on, msg, s),
    ]
    .spacing(px(12.0, s))
    .align_y(Alignment::Center)
    .width(Fill)
    .into()
}

pub(crate) fn settings_screen(app: &App, s: f32) -> Element<'_, Message> {
    let compact = matches!(
        ui::theme::breakpoint_for(app.win_size.width),
        ui::theme::Breakpoint::Compact | ui::theme::Breakpoint::Medium
    );
    let peerid = app.my_id.to_hex();

    // ─── Профиль-герой: аватар + имя + ID + бейдж (бейдж отдельной строкой) ───
    let mut hero_col: Vec<Element<'static, Message>> = vec![
        text(if app.my_name.trim().is_empty() {
            "Без имени".to_string()
        } else {
            app.my_name.clone()
        })
        .size(px(21.0, s))
        .font(F_SEMIBOLD)
        .color(C_TEXT)
        .into(),
        text(format!(
            "#{} · {}…{}",
            short_id(app.my_id),
            &peerid[..8],
            &peerid[peerid.len() - 8..]
        ))
        .size(px(12.5, s))
        .color(C_MUTED)
        .into(),
    ];
    if app.my_founder {
        hero_col.push(
            container(
                text("ОСНОВАТЕЛЬ")
                    .size(px(10.0, s))
                    .font(F_SEMIBOLD)
                    .color(C_SUCCESS),
            )
            .padding([3.0 * s, 8.0 * s])
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(C_SUCCESS_SOFT)),
                border: Border::default().rounded(RADIUS_PILL),
                ..Default::default()
            })
            .into(),
        );
    }
    let hero: Element<'static, Message> = container(
        row![
            avatar_auto(&app.my_name, 64.0, s),
            Column::from_vec(hero_col)
                .spacing(px(4.0, s))
                .width(Fill),
        ]
        .spacing(px(14.0, s))
        .align_y(Alignment::Center)
        .width(Fill),
    )
    .padding(if compact {
        [16.0 * s, 16.0 * s]
    } else {
        [18.0 * s, 20.0 * s]
    })
    .width(Fill)
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(C_PROFILE)),
        border: Border::default()
            .rounded(18.0 * s)
            .color(C_BORDER_SUBTLE)
            .width(px(1.0, s)),
        ..Default::default()
    })
    .into();

    // ─── Профиль: ник ───
    let nick_row = row![
        tracked_input(
            styled_input(text_input("Твой ник…", &app.name_draft))
                .on_input(Message::NameChanged)
                .on_submit(Message::SaveName)
                .size(px(14.0, s))
                .width(Fill),
            FocusedFieldKind::Name,
        ),
        primary_button(
            "Сохранить",
            if app.name_draft.trim().is_empty() {
                None
            } else {
                Some(Message::SaveName)
            },
            s,
        ),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center)
    .width(Fill);

    // ─── Профиль: публичные данные (на compact — столбиком) ───
    let fields_el: Element<'_, Message> = if compact {
        column![
            tracked_input(
                styled_input(text_input("Имя…", &app.first_draft))
                    .on_input(Message::FirstChanged)
                    .size(px(14.0, s))
                    .width(Fill),
                FocusedFieldKind::First,
            ),
            tracked_input(
                styled_input(text_input("Фамилия…", &app.last_draft))
                    .on_input(Message::LastChanged)
                    .size(px(14.0, s))
                    .width(Fill),
                FocusedFieldKind::Last,
            ),
            tracked_input(
                styled_input(text_input("Телефон…", &app.phone_draft))
                    .on_input(Message::PhoneChanged)
                    .size(px(14.0, s))
                    .width(Fill),
                FocusedFieldKind::Phone,
            ),
            tracked_input(
                styled_input(text_input("Email (задел)…", &app.email_draft))
                    .on_input(Message::EmailChanged)
                    .size(px(14.0, s))
                    .width(Fill),
                FocusedFieldKind::Email,
            ),
        ]
        .spacing(px(8.0, s))
        .width(Fill)
        .into()
    } else {
        row![
            tracked_input(
                styled_input(text_input("Имя…", &app.first_draft))
                    .on_input(Message::FirstChanged)
                    .size(px(14.0, s))
                    .width(Fill),
                FocusedFieldKind::First,
            ),
            tracked_input(
                styled_input(text_input("Фамилия…", &app.last_draft))
                    .on_input(Message::LastChanged)
                    .size(px(14.0, s))
                    .width(Fill),
                FocusedFieldKind::Last,
            ),
            tracked_input(
                styled_input(text_input("Телефон…", &app.phone_draft))
                    .on_input(Message::PhoneChanged)
                    .size(px(14.0, s))
                    .width(Fill),
                FocusedFieldKind::Phone,
            ),
            tracked_input(
                styled_input(text_input("Email (задел)…", &app.email_draft))
                    .on_input(Message::EmailChanged)
                    .size(px(14.0, s))
                    .width(Fill),
                FocusedFieldKind::Email,
            ),
        ]
        .spacing(px(8.0, s))
        .align_y(Alignment::Center)
        .width(Fill)
        .into()
    };

    let profile_save_el: Element<'_, Message> = if compact {
        column![
            hint_text("Видны тем, с кем ты в сети", s),
            primary_button_wide("Сохранить профиль", Some(Message::SaveProfile), s),
        ]
        .spacing(px(8.0, s))
        .width(Fill)
        .into()
    } else {
        row![
            text("Эти данные видны тем, с кем ты в сети")
                .size(px(12.0, s))
                .color(C_MUTED)
                .width(Fill),
            primary_button("Сохранить профиль", Some(Message::SaveProfile), s),
        ]
        .spacing(px(8.0, s))
        .align_y(Alignment::Center)
        .width(Fill)
        .into()
    };

    let founder_status_text = if app.my_founder {
        "Ты основатель — у твоего имени галочка"
    } else {
        "Галочку выдаёт VPS: войди по секрету основателя"
    };
    let founder_color = if app.my_founder { C_SUCCESS } else { C_MUTED };

    let founder_login: Element<'_, Message> = tracked_input(
        styled_input(
            text_input("Секрет основателя…", &app.founder_secret_draft)
                .on_input(Message::FounderSecretChanged)
                .on_submit(Message::FounderLogin)
                .secure(true),
        )
        .size(px(14.0, s))
        .width(Fill),
        FocusedFieldKind::FounderSecret,
    );

    let id_block: Element<'_, Message> = if compact {
        let mut col: Vec<Element<'_, Message>> = vec![
            secondary_button_wide("Копировать мой ID", Message::CopyPeerId, s),
            text(founder_status_text)
                .size(px(12.5, s))
                .color(founder_color)
                .into(),
        ];
        if !app.my_founder {
            col.push(founder_login);
            col.push(secondary_button_wide("Стать основателем", Message::FounderLogin, s));
        }
        Column::from_vec(col)
            .spacing(px(8.0, s))
            .width(Fill)
            .into()
    } else {
        let mut cells: Vec<Element<'_, Message>> = vec![
            ghost_button("Копировать мой ID", Message::CopyPeerId, s),
            text(founder_status_text)
                .size(px(12.5, s))
                .color(founder_color)
                .width(Fill)
                .into(),
        ];
        if !app.my_founder {
            cells.push(founder_login);
            cells.push(ghost_button("Стать основателем", Message::FounderLogin, s));
        }
        Row::from_vec(cells)
            .spacing(px(8.0, s))
            .align_y(Alignment::Center)
            .width(Fill)
            .into()
    };

    let mut profile_children: Vec<Element<'_, Message>> = vec![field_label("ТВОЙ НИК", s)];
    profile_children.push(nick_row.into());
    if compact {
        profile_children.push(
            row![
                ghost_button("Копировать ник", Message::CopyName, s),
                space::horizontal(),
            ]
            .width(Fill)
            .into(),
        );
    }
    profile_children.push(subtle_rule(s));
    profile_children.push(field_label("ПУБЛИЧНЫЕ ДАННЫЕ", s));
    profile_children.push(fields_el);
    profile_children.push(profile_save_el);
    profile_children.push(subtle_rule(s));
    profile_children.push(id_block);
    let profile_body = card(profile_children, s, compact);

    // ─── Сеть: адрес и DHT ───
    let addr_row = row![
        tracked_input(
            styled_input(text_input("Мой адрес (host:port)…", &app.my_addr_draft))
                .on_input(Message::MyAddrChanged)
                .on_submit(Message::MyAddrSave)
                .size(px(14.0, s))
                .width(Fill),
            FocusedFieldKind::MyAddr,
        ),
        primary_button(
            "Сохранить",
            if app.my_addr_draft.trim().is_empty() {
                None
            } else {
                Some(Message::MyAddrSave)
            },
            s,
        ),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center)
    .width(Fill);

    let dht_input = tracked_input(
        styled_input(text_input("Bootstrap-узел (host:port)…", &app.dht_boot_draft))
            .on_input(Message::DhtBootChanged)
            .on_submit(Message::ToggleDht)
            .size(px(14.0, s))
            .width(Fill),
        FocusedFieldKind::DhtBoot,
    );
    let dht_btn_label = if app.dht_on { "DHT включён" } else { "Включить DHT" };
    let dht_btn_msg = if app.dht_on { None } else { Some(Message::ToggleDht) };
    let dht_row: Element<'_, Message> = if compact {
        column![
            dht_input,
            primary_button_wide(dht_btn_label, dht_btn_msg, s),
        ]
        .spacing(px(8.0, s))
        .width(Fill)
        .into()
    } else {
        row![
            dht_input,
            primary_button(dht_btn_label, dht_btn_msg, s),
        ]
        .spacing(px(8.0, s))
        .align_y(Alignment::Center)
        .width(Fill)
        .into()
    };

    let network_body = card(
        vec![
            field_label("ПУБЛИЧНЫЙ АДРЕС", s),
            addr_row.into(),
            hint_text(
                "IP или домен + порт QUIC (например 1.2.3.4:443) подставляется в QR и ссылки-приглашения. Без адреса работа только в локальной сети.",
                s,
            ),
            subtle_rule(s),
            field_label("DHT — ПОИСК ПИРОВ В ИНТЕРНЕТЕ", s),
            dht_row,
            hint_text(
                if app.dht_on {
                    "DHT работает — пиры ищутся в интернете. Выключить обратно можно только перезапуском приложения."
                } else {
                    "Укажи адрес bootstrap-узла (host:port, порт DHT — 4434 по умолчанию) и включи. Нужен открытый UDP-порт 4434."
                },
                s,
            ),
        ],
        s,
        compact,
    );

    // ─── Аудио ───
    let device_row = |label: &'static str,
                      left: Element<'static, Message>| -> Element<'static, Message> {
        row![
            text(label).size(px(13.5, s)).color(C_TEXT_SECONDARY),
            left,
        ]
        .spacing(px(10.0, s))
        .align_y(Alignment::Center)
        .width(Fill)
        .into()
    };
    let mic_pick = device_row(
        "Микрофон",
        pick_list(
            app.mic_devices.clone(),
            Some(app.mic_selected.clone()),
            Message::MicDevice,
        )
        .width(Fill)
        .into(),
    );
    let spk_pick = device_row(
        "Динамики",
        pick_list(
            app.spk_devices.clone(),
            Some(app.spk_selected.clone()),
            Message::SpkDevice,
        )
        .width(Fill)
        .into(),
    );
    let audio_body = card(
        vec![
            mic_pick,
            spk_pick,
            subtle_rule(s),
            row![
                text("Микрофон сейчас")
                    .size(px(13.5, s))
                    .color(C_TEXT_SECONDARY)
                    .width(Fill),
                text(if app.muted { "выключен" } else { "включён" })
                    .size(px(12.5, s))
                    .color(if app.muted { C_DANGER } else { C_SUCCESS }),
                toggle(!app.muted, Message::ToggleMic, s),
            ]
            .spacing(px(10.0, s))
            .align_y(Alignment::Center)
            .width(Fill)
            .into(),
        ],
        s,
        compact,
    );

    // ─── Контент ───
    let content_body = card(
        vec![
            toggle_row(
                "Нецензурная лексика",
                app.allow_profanity,
                Message::ToggleProfanity,
                s,
            ),
            subtle_rule(s),
            toggle_row(
                "Ссылки в сообщениях",
                app.allow_links,
                Message::ToggleLinks,
                s,
            ),
            subtle_rule(s),
            hint_text("Запрещённый контент блокируется всегда.", s),
        ],
        s,
        compact,
    );

    // ─── Масштаб ───
    let scale_row: Element<'_, Message> = if compact {
        column![
            row![
                icon_ghost_button(ICON_MINUS, 14.0, Message::ScaleDown, s),
                slider(0.75f32..=2.0, app.ui_scale, Message::ScaleSet)
                    .width(Fill)
                    .step(0.05_f32),
                icon_ghost_button(ICON_PLUS, 14.0, Message::ScaleUp, s),
            ]
            .spacing(px(6.0, s))
            .align_y(Alignment::Center)
            .width(Fill),
            row![
                text(format!("{}%", (app.ui_scale * 100.0).round() as i32))
                    .size(px(13.0, s))
                    .font(F_SEMIBOLD)
                    .color(C_TEXT_SECONDARY)
                    .width(Fill),
                ghost_button("Сброс", Message::ScaleReset, s),
            ]
            .align_y(Alignment::Center)
            .width(Fill),
        ]
        .spacing(px(2.0, s))
        .width(Fill)
        .into()
    } else {
        row![
            icon_ghost_button(ICON_MINUS, 14.0, Message::ScaleDown, s),
            slider(0.75f32..=2.0, app.ui_scale, Message::ScaleSet)
                .width(Fill)
                .step(0.05_f32),
            icon_ghost_button(ICON_PLUS, 14.0, Message::ScaleUp, s),
            text(format!("{}%", (app.ui_scale * 100.0).round() as i32))
                .size(px(13.0, s))
                .font(F_SEMIBOLD)
                .color(C_TEXT_SECONDARY)
                .width(px(48.0, s)),
            ghost_button("Сброс", Message::ScaleReset, s),
        ]
        .spacing(px(8.0, s))
        .align_y(Alignment::Center)
        .width(Fill)
        .into()
    };
    let scale_body = card(vec![scale_row], s, compact);

    // ─── Восстановление ───
    let export_ready = !app.recover_pass.trim().is_empty();
    let import_ready = !app.recover_code.trim().is_empty() && export_ready;
    let rec_buttons = row![
        primary_button(
            "Экспорт",
            if export_ready {
                Some(Message::ExportRecovery)
            } else {
                None
            },
            s,
        ),
        primary_button(
            "Импорт",
            if import_ready {
                Some(Message::ImportRecovery)
            } else {
                None
            },
            s,
        ),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);

    let recovery_body = card(
        vec![
            field_label("КОЗЫРЁК ВОССТАНОВЛЕНИЯ", s),
            tracked_input(
                styled_input(
                    text_input("Пароль для шифрования копии…", &app.recover_pass)
                        .on_input(Message::RecoverPassChanged)
                        .secure(true),
                )
                .size(px(14.0, s))
                .width(Fill),
                FocusedFieldKind::RecoverPass,
            ),
            rec_buttons.into(),
            field_label("КОД ВОССТАНОВЛЕНИЯ", s),
            tracked_input(
                styled_input(
                    text_input("mc1:… (вставь код для импорта)", &app.recover_code)
                        .on_input(Message::RecoverCodeChanged),
                )
                .size(px(14.0, s))
                .width(Fill),
                FocusedFieldKind::RecoverCode,
            ),
            hint_text(
                "Экспорт шифрует ключ паролем и выдаёт код mc1:…. Импорт заменяет текущую личность — сохрани код в надёжном месте.",
                s,
            ),
        ],
        s,
        compact,
    );

    // ─── Аккаунт (один аккаунт — все устройства) ───
    let account_body = if app.account_name.is_none() {
        let ready = valid_name(&app.account_name_draft) && valid_pass(&app.account_pass_draft);
        let btns = row![
            primary_button(
                "Создать",
                if ready { Some(Message::AccountCreate) } else { None },
                s,
            ),
            primary_button(
                "Войти",
                if ready { Some(Message::AccountLogin) } else { None },
                s,
            ),
        ]
        .spacing(px(8.0, s))
        .align_y(Alignment::Center);
        let mut col: Vec<Element<'_, Message>> = vec![
            field_label("ИМЯ АККАУНТА", s),
            tracked_input(
                styled_input(
                    text_input("3–32 символа, без пробелов…", &app.account_name_draft)
                        .on_input(Message::AccountNameChanged)
                        .size(px(14.0, s))
                        .width(Fill),
                ),
                FocusedFieldKind::AccountName,
            ),
            field_label("ПАРОЛЬ", s),
            tracked_input(
                styled_input(
                    text_input("6–128 символов…", &app.account_pass_draft)
                        .on_input(Message::AccountPassChanged)
                        .secure(true)
                        .size(px(14.0, s))
                        .width(Fill),
                ),
                FocusedFieldKind::AccountPass,
            ),
            btns.into(),
            hint_text(
                "Один аккаунт — все устройства: профиль и E2EE-история чатов синхронизируются через ретранслятор (пароль знает только ты). До верификации основателем писать в чаты нельзя.",
                s,
            ),
        ];
        if let Some(status) = &app.account_status {
            col.push(hint_text(status, s));
        }
        Column::from_vec(col).spacing(px(8.0, s)).width(Fill).into()
    } else {
        let name = app.account_name.clone().unwrap_or_default();
        let level_hint = match app.account_level {
            0 => "не верифицирован — писать в чаты нельзя",
            1 => "верифицирован (уровень 1)",
            2 => "верифицирован (уровень 2)",
            _ => "не верифицирован",
        }
        .to_string();
        let mut col: Vec<Element<'_, Message>> = vec![
            field_label("В АККАУНТЕ", s),
            row![
                column![
                    text(format!("@{name}")).size(px(14.5, s)).color(C_TEXT).font(F_SEMIBOLD).width(Fill),
                    text(level_hint).size(px(12.0, s)).color(
                        if app.account_level >= 1 { C_SUCCESS } else { C_MUTED },
                    ),
                ]
                .spacing(px(2.0, s))
                .width(Fill),
                ghost_button("Выйти", Message::AccountLogout, s),
            ]
            .spacing(px(8.0, s))
            .align_y(Alignment::Center)
            .width(Fill)
            .into(),
            field_label("НИК", s),
            tracked_input(
                styled_input(
                    text_input(
                        app.account_nickname.as_deref().unwrap_or("Ник виден другим устройствам…"),
                        &app.account_nickname_draft,
                    )
                    .on_input(Message::AccountNicknameChanged)
                    .size(px(14.0, s))
                    .width(Fill),
                ),
                FocusedFieldKind::AccountNickname,
            ),
            primary_button_wide("Сохранить ник", Some(Message::AccountNicknameSave), s),
            hint_text(
                "Ник и уровень обновляются на всех твоих устройствах. История чатов шифруется ключом из пароля + соли.",
                s,
            ),
        ];
        if let Some(status) = &app.account_status {
            col.push(hint_text(status, s));
        }
        Column::from_vec(col).spacing(px(8.0, s)).width(Fill).into()
    };
    let account_card = card(vec![account_body], s, compact);

    // ─── Коды-приглашения и заявки (онбординг) ───
    let mut onboard_col: Vec<Element<'_, Message>> = Vec::new();
    if app.account_name.is_some() && app.account_level >= 1 {
        // Коды-приглашения: любой верифицированный может выдать одноразовый.
        let mut actions: Vec<Element<'_, Message>> = vec![
            ghost_button("Сгенерировать код", Message::IssueInvite, s),
        ];
        if app.account_level >= 2 {
            actions.push(secondary_button_wide("Заявки на верификацию", Message::RefreshVerifyRequests, s));
        }
        onboard_col.push(Row::with_children(actions).spacing(px(8.0, s)).align_y(Alignment::Center).width(Fill).into());
        if let Some(code) = &app.onboard_invite_code {
            onboard_col.push(row![
                text(format!("Код: {code}")).size(px(14.0, s)).font(F_SEMIBOLD).color(C_SUCCESS).width(Fill),
            ]
            .spacing(px(8.0, s))
            .align_y(Alignment::Center)
            .width(Fill)
            .into());
            if let Some(data) = &app.onboard_qr_data {
                onboard_col.push(
                    container(qr_code(data).cell_size(px(4.0, s)))
                        .padding(10.0 * s)
                        .style(move |_theme: &Theme| container::Style {
                            background: Some(Background::Color(Color::WHITE)),
                            border: Border::default().rounded(12.0 * s).color(C_BORDER),
                            ..Default::default()
                        })
                        .into(),
                );
            }
        }
        if let Some(st) = &app.onboard_status {
            onboard_col.push(hint_text(st, s));
        }
        onboard_col.push(hint_text(
            "Одноразовый код даёт активировавшему уровень 1 (можно писать в чаты). На Android можно отсканировать QR камерой.",
            s,
        ));
    }
    // Основатель: список заявок на верификацию.
    if app.account_level >= 2 && !app.verify_requests.is_empty() {
        onboard_col.push(field_label("ЗАЯВКИ НА ВЕРИФИКАЦИЮ", s));
        for req in app.verify_requests.iter().filter(|r| !r.resolved) {
            let label = format!(
                "@{} · {} {} · {} · {}",
                req.account, req.name, req.surname, req.phone, req.email
            );
            onboard_col.push(row![
                text(label).size(px(12.5, s)).color(C_TEXT).width(Fill)
                    .wrapping(iced::widget::text::Wrapping::WordOrGlyph),
                primary_button("Одобрить", Some(Message::ApproveVerifyRequest(req.account.clone())), s),
            ]
            .spacing(px(8.0, s))
            .align_y(Alignment::Center)
            .width(Fill)
            .into());
        }
    }
    let onboard_card = card(onboard_col, s, compact);

    let mut blocks: Vec<Element<'_, Message>> = Vec::new();
    blocks.push(hero);
    blocks.push(group(
        "Профиль",
        "Имя, фамилия и телефон передаются в сети через Hello",
        profile_body,
        s,
        compact,
    ));
    blocks.push(group(
        "Аккаунт",
        "Один аккаунт на всех устройствах",
        account_card,
        s,
        compact,
    ));
    if app.account_name.is_some() && app.account_level >= 1 {
        blocks.push(group(
            "Коды-приглашения",
            "Одноразовые коды верификации для знакомых",
            onboard_card,
            s,
            compact,
        ));
    }

    // ─── Верификация ───
    let level_text = match VerificationLevel::from_u8(app.verification_level) {
        VerificationLevel::None => "не верифицирован".to_string(),
        VerificationLevel::User => "уровень 1 — пользователь".to_string(),
        VerificationLevel::Moderator => "уровень 2 — модератор".to_string(),
    };
    let level_color = match app.verification_level {
        0 => C_MUTED,
        1 => C_SUCCESS,
        2 => C_PRIMARY,
        _ => C_MUTED,
    };
    let verify_btn = if app.verification_level >= 2 {
        // Модератор может верифицировать других
        let mut verify_col: Vec<Element<'_, Message>> = vec![
            field_label("ВЕРИФИКАЦИЯ ДРУГОГО ПОЛЬЗОВАТЕЛЯ", s),
            tracked_input(
                styled_input(
                    text_input("Peer ID (hex, 64 симв.)…", &app.verify_target_draft)
                        .on_input(Message::VerifyTargetChanged)
                        .size(px(14.0, s))
                        .width(Fill),
                ),
                FocusedFieldKind::VerifyTarget,
            ),
            row![
                ghost_button("Уровень 1 (пользователь)", Message::VerifyLevelSelected(1), s),
                ghost_button("Уровень 2 (модератор)", Message::VerifyLevelSelected(2), s),
            ]
            .spacing(px(8.0, s))
            .width(Fill)
            .into(),
            primary_button_wide(
                "Верифицировать",
                if app.verify_target_draft.len() == 64 && app.verify_level > 0 {
                    Some(Message::DoVerifyUser)
                } else {
                    None
                },
                s,
            ),
            field_label("ВЕРИФИЦИРОВАТЬ АККАУНТ ПО ИМЕНИ", s),
            tracked_input(
                styled_input(
                    text_input("Имя аккаунта…", &app.verify_account_draft)
                        .on_input(Message::VerifyAccountNameChanged)
                        .size(px(14.0, s))
                        .width(Fill),
                ),
                FocusedFieldKind::VerifyAccountName,
            ),
            row![
                ghost_button("Уровень 1 (пользователь)", Message::VerifyAccountLevelSelected(1), s),
                ghost_button("Уровень 2 (модератор)", Message::VerifyAccountLevelSelected(2), s),
            ]
            .spacing(px(8.0, s))
            .width(Fill)
            .into(),
            primary_button_wide(
                "Выдать уровень аккаунту",
                if valid_name(&app.verify_account_draft) {
                    Some(Message::VerifyAccountDo)
                } else {
                    None
                },
                s,
            ),
        ];
        if let Some(status) = &app.verification_status {
            verify_col.push(hint_text(status, s));
        }
        Column::from_vec(verify_col).spacing(px(8.0, s)).width(Fill).into()
    } else {
        Column::from_vec(vec![
            field_label("СВОЙ УРОВЕНЬ ВЕРИФИКАЦИИ", s),
            row![
                text(level_text)
                    .size(px(14.5, s))
                    .color(level_color)
                    .font(F_SEMIBOLD)
                    .width(Fill),
                secondary_button_wide("Проверить уровень", Message::CheckMyVerification, s),
            ]
            .spacing(px(8.0, s))
            .align_y(Alignment::Center)
            .width(Fill)
            .into(),
            hint_text(
                "Верификация выдаётся основателем VPS. Уровень 1 — пользователь, уровень 2 — модератор (может верифицировать других до уровня 1).",
                s,
            ),
        ])
        .spacing(px(8.0, s))
        .width(Fill)
        .into()
    };
    let verification_body = card(vec![verify_btn], s, compact);

    blocks.push(group(
        "Верификация",
        "Подтверждение аккаунта основателем VPS",
        verification_body,
        s,
        compact,
    ));
    blocks.push(group(
        "Сеть",
        "Адрес для ссылок-приглашений и глобальный поиск пиров",
        network_body,
        s,
        compact,
    ));
    blocks.push(group("Аудио", "Устройства ввода и вывода", audio_body, s, compact));
    blocks.push(group(
        "Контент",
        "Фильтры для этого устройства",
        content_body,
        s,
        compact,
    ));
    blocks.push(group(
        "Масштаб интерфейса",
        "Горячие клавиши: Ctrl + · Ctrl − · Ctrl 0",
        scale_body,
        s,
        compact,
    ));
    blocks.push(group(
        "Восстановление",
        "Резервная копия ключа под козырьком",
        recovery_body,
        s,
        compact,
    ));

    let body = container(
        Column::from_vec(blocks)
            .spacing(px(if compact { 14.0 } else { 16.0 }, s))
            .width(Fill)
            .max_width(px(ui::theme::SETTINGS_MAX_WIDTH, s)),
    )
    .padding(if compact {
        Padding {
            top: 12.0 * s,
            right: 12.0 * s,
            bottom: 24.0 * s + ime_inset(app),
            left: 12.0 * s,
        }
    } else {
        Padding {
            top: 24.0 * s,
            right: 28.0 * s,
            bottom: 24.0 * s + ime_inset(app),
            left: 28.0 * s,
        }
    })
    .width(Fill)
    .align_x(iced::alignment::Horizontal::Center);

    container(scrollable(body).width(Fill).height(Fill))
        .width(Fill)
        .height(Fill)
        .style(move |_theme| container::Style {
            background: Some(Background::Color(C_BG)),
            ..Default::default()
        })
        .into()
}
