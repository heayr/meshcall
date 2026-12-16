//! Экран настроек: профиль, приглашения/DHT, восстановление, масштаб и тумблеры.

use crate::*;
use super::theme::*;
use super::widgets::*;
use iced::widget::{
    column, container, pick_list, row,
    scrollable, slider, text, text_input, Column, Row,
};
use iced::{
    Alignment, Background, Border, Element, Fill, Theme,
};

// ─────────────── настройки ───────────────

pub(crate) fn settings_screen(app: &App, s: f32) -> Element<'_, Message> {
    // Профиль
    let name_row = row![
        styled_input(text_input("Твой ник…", &app.name_draft))
            .on_input(Message::NameChanged)
            .on_submit(Message::SaveName)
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

    // Публичный профиль: имя/фамилия/телефон — ходят в Hello всем онлайн.
    let profile_fields = row![
        styled_input(text_input("Имя…", &app.first_draft))
            .on_input(Message::FirstChanged)
            .width(Fill),
        styled_input(text_input("Фамилия…", &app.last_draft))
            .on_input(Message::LastChanged)
            .width(Fill),
        styled_input(text_input("Телефон…", &app.phone_draft))
            .on_input(Message::PhoneChanged)
            .width(Fill),
        ghost_button("Сохранить профиль", Message::SaveProfile, s),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);

    let peerid = app.my_id.to_hex();
    let id_row = row![
        text(format!(
            "#{} · {}…{}",
            short_id(app.my_id),
            &peerid[..8],
            &peerid[peerid.len() - 8..]
        ))
        .size(px(12.0, s))
        .color(C_MUTED)
        .width(Fill),
        ghost_button("Копировать ID", Message::CopyPeerId, s),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);

    // Основатель: creator.key даёт отметку при подключении. (Эмодзи на
    // Android не рендерятся — формулировки текстом.)
    let founder_row = if app.my_founder {
        row![
            text("Ты основатель — у твоего имени галочка")
                .size(px(13.0, s))
                .color(C_SUCCESS)
                .width(Fill),
        ]
        .spacing(px(8.0, s))
        .align_y(Alignment::Center)
    } else {
        row![
            text("Ключ основателя выдаёт галочку при подключении")
                .size(px(13.0, s))
                .color(C_MUTED)
                .width(Fill),
            ghost_button("Создать ключ", Message::CreateFounderKey, s),
        ]
        .spacing(px(8.0, s))
        .align_y(Alignment::Center)
    };

    let profile = section(
        "Профиль",
        s,
        column![name_row, profile_fields, id_row, founder_row]
            .spacing(px(8.0, s))
            .width(Fill)
            .into(),
    );

    // Приглашения: мой адрес для ссылок-приглашений
    let addr_row = row![
        styled_input(text_input("Мой адрес (host:port)…", &app.my_addr_draft))
            .on_input(Message::MyAddrChanged)
            .on_submit(Message::MyAddrSave)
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
    let invites = section(
        "Приглашения",
        s,
        column![
            addr_row,
            text("Публичный адрес (IP или домен + порт QUIC, например 1.2.3.4:443) подставится в QR и ссылки-приглашения — по ним тебя найдут вне LAN. Без адреса работа только в локальной сети.")
                .size(px(12.0, s))
                .color(C_MUTED),
        ]
        .spacing(px(8.0, s))
        .width(Fill)
        .into(),
    );

    // DHT: поиск пиров в интернете. Включается один раз за сессию
    // (кнопка), флаг запоминается в dht_on.txt — следующий старт сразу с DHT.
    let dht_row = row![
        styled_input(text_input("Bootstrap-узел (host:port)…", &app.dht_boot_draft))
            .on_input(Message::DhtBootChanged)
            .on_submit(Message::ToggleDht)
            .width(Fill),
        primary_button(
            if app.dht_on { "DHT включён" } else { "Включить DHT" },
            if app.dht_on { None } else { Some(Message::ToggleDht) },
            s,
        ),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);
    let dht = section(
        "DHT (глобальный поиск)",
        s,
        column![
            dht_row,
            text(if app.dht_on {
                "DHT работает — пиры ищутся в интернете. Выключить обратно можно только перезапуском приложения."
            } else {
                "Распределённый поиск пиров вне локальной сети. Укажи адрес bootstrap-узла (host:port, порт DHT — 4434 по умолчанию) и включи. Нужен открытый UDP-порт 4434 у тебя (или укажи свой в CLI --dht-port)."
            })
            .size(px(12.0, s))
            .color(C_MUTED),
        ]
        .spacing(px(8.0, s))
        .width(Fill)
        .into(),
    );

    // Аудио
    let mic_pick = row![
        text("Микрофон").size(px(13.0, s)).color(C_MUTED),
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
        text("Динамики").size(px(13.0, s)).color(C_MUTED),
        pick_list(
            app.spk_devices.clone(),
            Some(app.spk_selected.clone()),
            Message::SpkDevice,
        )
        .width(Fill),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);
    let audio = section(
        "Аудио",
        s,
        column![mic_pick, spk_pick].spacing(px(8.0, s)).width(Fill).into(),
    );

    // Чат-фильтры переехали в подменю «⋯» в шапке чата.

    // Основатель выдаёт галочку конкретным пирам (только если мы основатель).
    let vouch = if app.my_founder {
        let mut vp: Vec<(&PeerId, &PeerState)> = app.peers.iter().collect();
        vp.sort_by(|a, b| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()));
        let rows: Vec<Element<'static, Message>> = if vp.is_empty() {
            vec![
                text("Никого нет — некому выдать галочку")
                    .size(px(12.0, s))
                    .color(C_MUTED)
                    .into(),
            ]
        } else {
            vp.iter()
                .map(|(pid, ps)| {
                    let name = ps.name.clone();
                    let founder_pill: Option<Element<'static, Message>> = if ps.is_founder {
                        Some(
                            container(text("основатель").size(px(12.0, s)).font(F_SEMIBOLD).color(C_SUCCESS))
                                .padding([2.0 * s, 8.0 * s])
                                .style(move |_theme: &Theme| container::Style {
                                    background: Some(Background::Color(C_SUCCESS_SOFT)),
                                    border: Border::default().rounded(ui::theme::RADIUS_PILL),
                                    ..Default::default()
                                })
                                .into(),
                        )
                    } else {
                        None
                    };
                    let mut name_row: Vec<Element<'static, Message>> = vec![
                        text(name).size(px(13.0, s)).color(C_TEXT).width(Fill).into(),
                    ];
                    if let Some(pill) = founder_pill {
                        name_row.push(pill);
                    }
                    Row::from_vec(name_row)
                        .spacing(px(8.0, s))
                        .align_y(Alignment::Center)
                        .width(Fill)
                        .push(
                            primary_button(
                                if ps.is_founder {
                                    "Галочка есть"
                                } else {
                                    "Выдать галочку"
                                },
                                if ps.is_founder {
                                    None
                                } else {
                                    Some(Message::VouchPeer(**pid))
                                },
                                s,
                            ))
                        .into()
                })
                .collect()
        };
        Some(
            section(
                "Поручительства",
                s,
                Column::from_vec(rows).spacing(px(6.0, s)).width(Fill).into(),
            ),
        )
    } else {
        None
    };

    // Масштаб
    let scale_row = row![
        icon_ghost_button(ICON_MINUS, 14.0, Message::ScaleDown, s),
        slider(0.75f32..=2.0, app.ui_scale, Message::ScaleSet)
            .width(Fill)
            .step(0.05_f32),
        icon_ghost_button(ICON_PLUS, 14.0, Message::ScaleUp, s),
        ghost_button("Сброс", Message::ScaleReset, s),
        text(format!("{}%", (app.ui_scale * 100.0).round() as i32))
            .size(px(13.0, s))
            .color(C_MUTED),
    ]
    .spacing(px(10.0, s))
    .align_y(Alignment::Center);
    let scale = section(
        "Масштаб интерфейса",
        s,
        column![
            scale_row,
            text("Горячие клавиши: Ctrl + · Ctrl − · Ctrl 0")
                .size(px(12.0, s))
                .color(C_MUTED),
        ]
        .spacing(px(8.0, s))
        .width(Fill)
        .into(),
    );

    // Резервная копия
    let rec_row1 = row![
        styled_input(
            text_input("Козырёк восстановления…", &app.recover_pass)
                .on_input(Message::RecoverPassChanged)
                .secure(true)
        )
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
            .width(Fill),
    ]
    .spacing(px(8.0, s));
    let recovery = section(
        "Резервная копия",
        s,
        column![rec_row1, rec_row2].spacing(px(8.0, s)).width(Fill).into(),
    );

    let mut sections: Vec<Element<Message>> = vec![profile, invites, dht, audio];
    if let Some(v) = vouch {
        sections.push(v);
    }
    sections.push(scale);
    sections.push(recovery);
    // §8: секции настроек — колонка max-width 880 по центру экрана.
    let body = container(
        Column::from_vec(sections)
            .spacing(px(14.0, s))
            .width(Fill)
            .max_width(px(ui::theme::SETTINGS_MAX_WIDTH, s)),
    )
    .padding([16.0 * s, 24.0 * s])
    .width(Fill)
    .align_x(iced::alignment::Horizontal::Center);
    scrollable(body).width(Fill).height(Fill).into()
}
