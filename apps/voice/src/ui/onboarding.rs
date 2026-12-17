//! Экран онбординга: жёсткий гейт аккаунта.
//!
//! Два состояния:
//! - Нет аккаунта → форма регистрации (имя + пароль, Create/Login).
//! - Аккаунт есть, но уровень 0 → верификация: код-приглашение (QR-скан на
//!   Android / ручной ввод везде) либо заявка основателю (имя/фамилия/телефон/email).
//!
//! Пока гейт активен, остальной UI не показывается (решение в `shell::view`).

use crate::*;
use super::theme::*;
use super::widgets::*;
use super::shell::top_inset;
use iced::widget::{
    column, container, qr_code, row, scrollable, text, text_input, Column, Row,
};
use iced::{Alignment, Background, Border, Color, Element, Fill, Padding, Theme};

/// Широкая карточка-форма по центру экрана.
fn form_card<'a>(children: Vec<Element<'a, Message>>, s: f32) -> Element<'a, Message> {
    container(
        Column::from_vec(children)
            .spacing(px(10.0, s))
            .width(Fill),
    )
    .padding([16.0 * s, 18.0 * s])
    .max_width(px(430.0, s))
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

fn label<'a>(t: &str, s: f32) -> Element<'a, Message> {
    text(t.to_string())
        .size(px(11.5, s))
        .font(F_SEMIBOLD)
        .color(C_MUTED)
        .into()
}

fn hint<'a>(t: &str, s: f32) -> Element<'a, Message> {
    text(t.to_string())
        .size(px(12.5, s))
        .color(C_MUTED)
        .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
        .into()
}

fn status<'a>(t: &str, ok: bool, s: f32) -> Element<'a, Message> {
    text(t.to_string())
        .size(px(12.5, s))
        .color(if ok { C_SUCCESS } else { Color::from_rgb(0.95, 0.45, 0.45) })
        .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
        .into()
}

/// Полноэкранный онбординг (гейт): регистрация или верификация.
pub(crate) fn onboarding_screen(app: &App, s: f32) -> Element<'_, Message> {
    let body: Element<'_, Message> = if app.account_name.is_none() {
        register_form(app, s)
    } else {
        verify_form(app, s)
    };
    let subtitle = if app.account_name.is_none() {
        "Создай аккаунт — один аккаунт на всех устройствах".to_string()
    } else {
        format!(
            "Аккаунт @{} ждёт верификации",
            app.account_name.as_deref().unwrap_or_default()
        )
    };
    container(
        scrollable(
            container(
                column![
                    text("Meshcall").size(px(24.0, s)).font(F_SEMIBOLD).color(C_PRIMARY),
                    text(subtitle)
                        .size(px(13.5, s))
                        .color(C_MUTED)
                        .wrapping(iced::widget::text::Wrapping::WordOrGlyph),
                    body,
                ]
                .spacing(px(14.0, s))
                .width(Fill)
                .align_x(Alignment::Center)
                .max_width(px(480.0, s)),
            )
            .padding(Padding {
                top: 28.0 * s + top_inset(app),
                right: 16.0 * s,
                bottom: 28.0 * s,
                left: 16.0 * s,
            })
            .width(Fill)
            .align_x(Alignment::Center),
        )
        .width(Fill)
        .height(Fill),
    )
    .width(Fill)
    .height(Fill)
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(C_BG)),
        ..Default::default()
    })
    .into()
}

/// Шаг 1: нет аккаунта — форма регистрации/входа.
fn register_form(app: &App, s: f32) -> Element<'_, Message> {
    let ready = valid_name(&app.account_name_draft) && valid_pass(&app.account_pass_draft);
    let mut col: Vec<Element<'_, Message>> = vec![
        label("ИМЯ АККАУНТА", s),
        tracked_input(
            styled_input(
                text_input("3–32 символа, без пробелов…", &app.account_name_draft)
                    .on_input(Message::AccountNameChanged)
                    .size(px(14.0, s))
                    .width(Fill),
            ),
            FocusedFieldKind::AccountName,
        ),
        label("ПАРОЛЬ", s),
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
        row![
            primary_button("Создать", if ready { Some(Message::AccountCreate) } else { None }, s),
            primary_button("Войти", if ready { Some(Message::AccountLogin) } else { None }, s),
        ]
        .spacing(px(8.0, s))
        .width(Fill)
        .align_y(Alignment::Center)
        .into(),
        hint(
            "Один аккаунт — все устройства: профиль и E2EE-история синхронизируются через ретранслятор (пароль знает только ты). После регистрации — верификация: код-приглашение от пользователя или заявка основателю.",
            s,
        ),
    ];
    if let Some(st) = &app.account_status {
        col.push(status(st, false, s));
    }
    form_card(col, s)
}

/// Шаг 2: аккаунт есть, уровень 0 — активировать код или запросить верификацию.
fn verify_form(app: &App, s: f32) -> Element<'_, Message> {
    let mut col: Vec<Element<'_, Message>> = Vec::new();

    // ─── Код-приглашение ───
    col.push(label("КОД-ПРИГЛАШЕНИЕ", s));
    col.push(tracked_input(
        styled_input(
            text_input("8 символов от верифицированного пользователя…", &app.onboard_invite_draft)
                .on_input(Message::OnboardInviteChanged)
                .size(px(14.0, s))
                .width(Fill),
        ),
        FocusedFieldKind::OnboardInvite,
    ));

    let code_ready = !app.onboard_invite_draft.trim().is_empty();
    #[cfg_attr(not(target_os = "android"), allow(unused_mut))]
    let mut actions: Vec<Element<'_, Message>> = vec![
        primary_button("Активировать", if code_ready { Some(Message::RedeemInvite) } else { None }, s),
    ];
    #[cfg(target_os = "android")]
    {
        actions.push(ghost_button("Сканировать QR", Message::ScanQr, s));
    }
    col.push(Row::with_children(actions).spacing(px(8.0, s)).align_y(Alignment::Center).into());

    // Свой свежий код (IssueInvite): показываем + QR для собеседника.
    if let Some(code) = &app.onboard_invite_code {
        col.push(row![
            text(format!("Код: {code}")).size(px(14.0, s)).font(F_SEMIBOLD).color(C_SUCCESS).width(Fill),
            ghost_button("Обновить", Message::IssueInvite, s),
        ]
        .spacing(px(8.0, s))
        .align_y(Alignment::Center)
        .width(Fill)
        .into());
        if let Some(data) = &app.onboard_qr_data {
            col.push(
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
    } else {
        col.push(ghost_button("Сгенерировать свой код", Message::IssueInvite, s));
    }

    col.push(hint("Код одноразовый: его даёт любой верифицированный пользователь (у него — Настройки → Аккаунт). Код сразу даёт уровень 1 — можно писать в чаты.", s));

    if let Some(st) = &app.onboard_status {
        col.push(status(st, false, s));
    }

    // ─── Заявка основателю ───
    col.push(label("ИЛИ ЗАЯВКА ОСНОВАТЕЛЮ", s));
    col.push(tracked_input(
        styled_input(
            text_input("Имя*", &app.onboard_req_name)
                .on_input(Message::OnboardReqNameChanged)
                .size(px(14.0, s))
                .width(Fill),
        ),
        FocusedFieldKind::OnboardReqName,
    ));
    col.push(tracked_input(
        styled_input(
            text_input("Фамилия", &app.onboard_req_surname)
                .on_input(Message::OnboardReqSurnameChanged)
                .size(px(14.0, s))
                .width(Fill),
        ),
        FocusedFieldKind::OnboardReqSurname,
    ));
    col.push(tracked_input(
        styled_input(
            text_input("Телефон*", &app.onboard_req_phone)
                .on_input(Message::OnboardReqPhoneChanged)
                .size(px(14.0, s))
                .width(Fill),
        ),
        FocusedFieldKind::OnboardReqPhone,
    ));
    col.push(tracked_input(
        styled_input(
            text_input("Email*", &app.onboard_req_email)
                .on_input(Message::OnboardReqEmailChanged)
                .size(px(14.0, s))
                .width(Fill),
        ),
        FocusedFieldKind::OnboardReqEmail,
    ));
    let req_ready = !app.onboard_req_name.trim().is_empty()
        && !app.onboard_req_phone.trim().is_empty()
        && !app.onboard_req_email.trim().is_empty();
    col.push(primary_button_wide(
        "Отправить заявку",
        if req_ready { Some(Message::RequestVerification) } else { None },
        s,
    ));
    col.push(hint(
        "Основатель VPS рассмотрит заявку и выдаст уровень вручную. Email нужен только для связи — он не уходит в сеть.",
        s,
    ));

    form_card(col, s)
}