//! Экран настроек: центрированная колонка карточек — профиль, сеть, аудио,
//! контент, поручительства, масштаб, восстановление.

use crate::*;
use super::theme::*;
use super::widgets::*;
use iced::widget::{
    button, column, container, pick_list, row, scrollable, slider, text, text_input, Column, Row,
};
use iced::{Alignment, Background, Border, Element, Fill, Theme};

fn card<'a>(children: Vec<Element<'a, Message>>, s: f32) -> Element<'a, Message> {
    container(
        Column::from_vec(children)
            .spacing(px(12.0, s))
            .width(Fill),
    )
    .padding([16.0 * s, 18.0 * s])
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

fn section_title(title: &str, hint: &str, s: f32) -> Vec<Element<'static, Message>> {
    let mut out: Vec<Element<'static, Message>> = vec![
        text(title.to_string())
            .size(px(15.0, s))
            .font(F_SEMIBOLD)
            .color(C_TEXT)
            .into(),
    ];
    if !hint.is_empty() {
        out.push(
            text(hint.to_string())
                .size(px(12.0, s))
                .color(C_MUTED)
                .into(),
        );
    }
    out
}

fn field_label(label: &str, s: f32) -> Element<'static, Message> {
    text(label.to_string())
        .size(px(11.0, s))
        .font(F_SEMIBOLD)
        .color(C_MUTED)
        .into()
}

fn toggle_row(label: &str, is_on: bool, msg: Message, s: f32) -> Element<'static, Message> {
    row![
        column![
            text(label.to_string())
                .size(px(14.0, s))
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
    let peerid = app.my_id.to_hex();

    // ─── Профиль-герой ───
    let founder_badge: Option<Element<'static, Message>> = if app.my_founder {
        Some(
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
        )
    } else {
        None
    };

    let mut hero_row: Vec<Element<'static, Message>> = vec![
        avatar_auto(&app.my_name, 64.0, s),
        column![
            text(if app.my_name.trim().is_empty() {
                "Без имени".to_string()
            } else {
                app.my_name.clone()
            })
            .size(px(20.0, s))
            .font(F_SEMIBOLD)
            .color(C_TEXT),
            text(format!(
                "#{} · {}…{}",
                short_id(app.my_id),
                &peerid[..8],
                &peerid[peerid.len() - 8..]
            ))
            .size(px(12.0, s))
            .color(C_MUTED),
        ]
        .spacing(px(3.0, s))
        .width(Fill)
        .into(),
    ];
    if let Some(b) = founder_badge {
        hero_row.push(b);
    }
    hero_row.push(icon_ghost_button(
        ICON_PLUS,
        16.0,
        Message::CopyPeerId,
        s,
    ));
    let hero: Element<'static, Message> = container(
        Row::from_vec(hero_row)
            .spacing(px(14.0, s))
            .align_y(Alignment::Center)
            .width(Fill),
    )
    .padding([18.0 * s, 20.0 * s])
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

    // ─── Ник и публичный профиль ───
    let name_row = row![
        styled_input(text_input("Твой ник…", &app.name_draft))
            .on_input(Message::NameChanged)
            .on_submit(Message::SaveName)
            .size(px(14.0, s))
            .width(Fill),
        primary_button(
            "Сохранить",
            if app.name_draft.trim().is_empty() {
                None
            } else {
                Some(Message::SaveName)
            },
            s,
        ),
        ghost_button("Копировать ник", Message::CopyName, s),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);

    let profile_fields = row![
        styled_input(text_input("Имя…", &app.first_draft))
            .on_input(Message::FirstChanged)
            .size(px(14.0, s))
            .width(Fill),
        styled_input(text_input("Фамилия…", &app.last_draft))
            .on_input(Message::LastChanged)
            .size(px(14.0, s))
            .width(Fill),
        styled_input(text_input("Телефон…", &app.phone_draft))
            .on_input(Message::PhoneChanged)
            .size(px(14.0, s))
            .width(Fill),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);

    let profile_save_row = row![
        text("Эти данные видны тем, с кем ты в сети")
            .size(px(12.0, s))
            .color(C_MUTED)
            .width(Fill),
        primary_button("Сохранить профиль", Some(Message::SaveProfile), s),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);

    let copy_id: Element<'static, Message> = button(
        text("Копировать мой ID")
            .size(px(12.5, s))
            .color(C_TEXT_SECONDARY),
    )
    .padding([7.0 * s, 10.0 * s])
    .style(move |_theme: &Theme, status: button::Status| button::Style {
        background: match status {
            button::Status::Hovered | button::Status::Pressed => {
                Some(Background::Color(C_SURFACE_HOVER))
            }
            _ => None,
        },
        text_color: C_TEXT_SECONDARY,
        border: Border::default().rounded(9.0 * s),
        ..Default::default()
    })
    .on_press(Message::CopyPeerId)
    .into();

    let founder_status: Element<'static, Message> = if app.my_founder {
        text("Ты основатель — у твоего имени галочка")
            .size(px(12.0, s))
            .color(C_SUCCESS)
            .into()
    } else {
        text("Ключ основателя даёт галочку при подключении")
            .size(px(12.0, s))
            .color(C_MUTED)
            .into()
    };
    let founder_action: Element<'static, Message> = if app.my_founder {
        space_h()
    } else {
        ghost_button("Создать ключ", Message::CreateFounderKey, s)
    };
    let id_row = row![
        copy_id,
        container(founder_status).width(Fill),
        founder_action,
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center)
    .width(Fill);

    let mut profile_children = section_title(
        "Профиль",
        "Имя, фамилия и телефон передаются в сети через Hello",
        s,
    );
    profile_children.push(field_label("ТВОЙ НИК", s));
    profile_children.push(name_row.into());
    profile_children.push(field_label("ПУБЛИЧНЫЕ ДАННЫЕ", s));
    profile_children.push(profile_fields.into());
    profile_children.push(profile_save_row.into());
    profile_children.push(subtle_rule(s));
    profile_children.push(id_row.into());
    let profile_card = card(profile_children, s);

    // ─── Сеть: адрес и DHT ───
    let addr_row = row![
        styled_input(text_input("Мой адрес (host:port)…", &app.my_addr_draft))
            .on_input(Message::MyAddrChanged)
            .on_submit(Message::MyAddrSave)
            .size(px(14.0, s))
            .width(Fill),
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
    .align_y(Alignment::Center);

    let dht_row = row![
        styled_input(text_input("Bootstrap-узел (host:port)…", &app.dht_boot_draft))
            .on_input(Message::DhtBootChanged)
            .on_submit(Message::ToggleDht)
            .size(px(14.0, s))
            .width(Fill),
        primary_button(
            if app.dht_on { "DHT включён" } else { "Включить DHT" },
            if app.dht_on { None } else { Some(Message::ToggleDht) },
            s,
        ),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);

    let mut network_children = section_title(
        "Сеть",
        "Адрес для ссылок-приглашений и глобальный поиск пиров",
        s,
    );
    network_children.push(field_label("ПУБЛИЧНЫЙ АДРЕС", s));
    network_children.push(addr_row.into());
    network_children.push(
        text("IP или домен + порт QUIC (например 1.2.3.4:443) подставляется в QR и ссылки-приглашения. Без адреса работа только в локальной сети.")
            .size(px(12.0, s))
            .color(C_MUTED)
            .into(),
    );
    network_children.push(subtle_rule(s));
    network_children.push(field_label("DHT — ПОИСК ПИРОВ В ИНТЕРНЕТЕ", s));
    network_children.push(dht_row.into());
    network_children.push(
        text(if app.dht_on {
            "DHT работает — пиры ищутся в интернете. Выключить обратно можно только перезапуском приложения."
        } else {
            "Укажи адрес bootstrap-узла (host:port, порт DHT — 4434 по умолчанию) и включи. Нужен открытый UDP-порт 4434."
        })
        .size(px(12.0, s))
        .color(C_MUTED)
        .into(),
    );
    let network_card = card(network_children, s);

    // ─── Аудио ───
    let mic_pick = row![
        text("Микрофон")
            .size(px(13.0, s))
            .color(C_TEXT_SECONDARY)
            .width(px(90.0, s)),
        pick_list(
            app.mic_devices.clone(),
            Some(app.mic_selected.clone()),
            Message::MicDevice,
        )
        .width(Fill),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);
    let spk_pick = row![
        text("Динамики")
            .size(px(13.0, s))
            .color(C_TEXT_SECONDARY)
            .width(px(90.0, s)),
        pick_list(
            app.spk_devices.clone(),
            Some(app.spk_selected.clone()),
            Message::SpkDevice,
        )
        .width(Fill),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);
    let mut audio_children = section_title("Аудио", "Устройства ввода и вывода", s);
    audio_children.push(mic_pick.into());
    audio_children.push(spk_pick.into());
    audio_children.push(
        row![
            text("Микрофон сейчас")
                .size(px(13.0, s))
                .color(C_TEXT_SECONDARY)
                .width(Fill),
            text(if app.muted { "выключен" } else { "включён" })
                .size(px(12.0, s))
                .color(if app.muted { C_DANGER } else { C_SUCCESS }),
            toggle(!app.muted, Message::ToggleMic, s),
        ]
        .spacing(px(10.0, s))
        .align_y(Alignment::Center)
        .width(Fill)
        .into(),
    );
    let audio_card = card(audio_children, s);

    // ─── Контент ───
    let content_card = card(
        {
            let mut c = section_title("Контент", "Фильтры для этого устройства", s);
            c.push(toggle_row(
                "Нецензурная лексика",
                app.allow_profanity,
                Message::ToggleProfanity,
                s,
            ));
            c.push(subtle_rule(s));
            c.push(toggle_row(
                "Ссылки в сообщениях",
                app.allow_links,
                Message::ToggleLinks,
                s,
            ));
            c.push(
                text("Запрещённый контент блокируется всегда.")
                    .size(px(11.5, s))
                    .color(C_MUTED)
                    .into(),
            );
            c
        },
        s,
    );

    // ─── Масштаб ───
    let scale_row = row![
        icon_ghost_button(ICON_MINUS, 14.0, Message::ScaleDown, s),
        slider(0.75f32..=2.0, app.ui_scale, Message::ScaleSet)
            .width(Fill)
            .step(0.05_f32),
        icon_ghost_button(ICON_PLUS, 14.0, Message::ScaleUp, s),
        text(format!("{}%", (app.ui_scale * 100.0).round() as i32))
            .size(px(13.0, s))
            .font(F_SEMIBOLD)
            .color(C_TEXT_SECONDARY)
            .width(px(44.0, s)),
        ghost_button("Сброс", Message::ScaleReset, s),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);
    let scale_card = card(
        vec![
            section_title(
                "Масштаб интерфейса",
                "Горячие клавиши: Ctrl + · Ctrl − · Ctrl 0",
                s,
            )
            .into_iter()
            .next()
            .unwrap(),
            scale_row.into(),
        ],
        s,
    );

    // ─── Поручительства (только основатель) ───
    let vouch_card: Option<Element<'_, Message>> = if app.my_founder {
        let mut vp: Vec<(&PeerId, &PeerState)> = app.peers.iter().collect();
        vp.sort_by(|a, b| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()));
        let mut rows: Vec<Element<'static, Message>> = section_title(
            "Поручительства",
            "Выдай галочку проверенным собеседникам",
            s,
        );
        if vp.is_empty() {
            rows.push(
                text("Никого нет — некому выдать галочку")
                    .size(px(12.0, s))
                    .color(C_MUTED)
                    .into(),
            );
        } else {
            rows.extend(vp.into_iter().map(|(pid, ps)| {
                let mut name_cells: Vec<Element<'static, Message>> = vec![
                    avatar_auto(&ps.name, 34.0, s),
                    text(ps.name.clone())
                        .size(px(13.5, s))
                        .color(C_TEXT)
                        .into(),
                ];
                if ps.is_founder {
                    name_cells.push(
                        container(
                            text("основатель")
                                .size(px(10.0, s))
                                .font(F_SEMIBOLD)
                                .color(C_SUCCESS),
                        )
                        .padding([2.0 * s, 7.0 * s])
                        .style(move |_theme: &Theme| container::Style {
                            background: Some(Background::Color(C_SUCCESS_SOFT)),
                            border: Border::default().rounded(RADIUS_PILL),
                            ..Default::default()
                        })
                        .into(),
                    );
                }
                Row::from_vec(name_cells)
                    .spacing(px(8.0, s))
                    .align_y(Alignment::Center)
                    .width(Fill)
                    .push(if ps.is_founder {
                        space_h()
                    } else {
                        primary_button(
                            "Выдать галочку",
                            Some(Message::VouchPeer(*pid)),
                            s,
                        )
                    })
                    .into()
            }));
        }
        Some(card(rows, s))
    } else {
        None
    };

    // ─── Восстановление ───
    let rec_row1 = row![
        styled_input(
            text_input("Козырёк восстановления…", &app.recover_pass)
                .on_input(Message::RecoverPassChanged)
                .secure(true)
        )
        .size(px(14.0, s))
        .width(Fill),
        primary_button(
            "Экспорт",
            if app.recover_pass.trim().is_empty() {
                None
            } else {
                Some(Message::ExportRecovery)
            },
            s,
        ),
        primary_button(
            "Импорт",
            if app.recover_code.trim().is_empty() || app.recover_pass.trim().is_empty() {
                None
            } else {
                Some(Message::ImportRecovery)
            },
            s,
        ),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);
    let rec_row2 = row![
        styled_input(text_input("mc1:… (код восстановления)", &app.recover_code))
            .on_input(Message::RecoverCodeChanged)
            .size(px(14.0, s))
            .width(Fill),
    ]
    .spacing(px(8.0, s));

    let mut recovery_children = section_title(
        "Восстановление",
        "Резервная копия ключа под козырьком",
        s,
    );
    recovery_children.push(rec_row1.into());
    recovery_children.push(rec_row2.into());
    let recovery_card = card(recovery_children, s);

    let mut cards: Vec<Element<'static, Message>> = vec![
        hero,
        profile_card,
        network_card,
        audio_card,
        content_card,
    ];
    if let Some(v) = vouch_card {
        cards.push(v);
    }
    cards.push(scale_card);
    cards.push(recovery_card);

    let body = container(
        Column::from_vec(cards)
            .spacing(px(14.0, s))
            .width(Fill)
            .max_width(px(ui::theme::SETTINGS_MAX_WIDTH, s)),
    )
    .padding([24.0 * s, 28.0 * s])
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

fn space_h<'a>() -> Element<'a, Message> {
    iced::widget::space::horizontal().into()
}
