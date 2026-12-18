//! Состояние приложения: App, Message, чаты, пиры, персистентные настройки UI.

use crate::*;
use iced::widget::qr_code;
use serde::{Deserialize, Serialize};
use iced::Size;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::time::Instant;
use mc_protocol::{ChatTag, PeerId, Profile};

pub(crate) struct PeerState {
    pub(crate) name: String,
    pub(crate) last_spoke: Option<Instant>,
    /// пир — основатель (валидный vouche в Hello) — ✅ в списке и чате
    pub(crate) is_founder: bool,
    /// публичный профиль (имя/фамилия/телефон из Hello) — может отсутствовать
    pub(crate) profile: Option<Profile>,
}

pub(crate) struct ChatLine {
    pub(crate) who: String,
    pub(crate) ts: String,
    pub(crate) system: bool,
    pub(crate) text: String,
    pub(crate) mine: bool,
    /// Когда отправлено — окно удаления 60 секунд (только свои сообщения).
    pub(crate) sent_at: Option<Instant>,
    /// Unix-время отправки (сек) — только свои сообщения; переживает перезапуск.
    pub(crate) sent_unix: Option<u64>,
    /// Wire-id сообщения — для удаления и удалённого removal.
    pub(crate) msg_id: Option<u64>,
}

/// Unix-время (сек) — для персиста sent_unix.
pub(crate) fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Текущее время как "HH:MM" (локальное, кроссплатформенно через `time`).
pub(crate) fn now_hhmm() -> String {
    let now = time::OffsetDateTime::now_local()
        .unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    format!("{:02}:{:02}", now.hour(), now.minute())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Screen {
    Chats,
    Chat,
    Calls,
    Contacts,
    Settings,
}

/// Идентификатор чата: личка по пиру или группа по коду.
/// «Система» — локальный лог событий (подключения, баны), в сеть не уходит.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum ChatId {
    System,
    Dm(PeerId),
    Group(String),
}

impl ChatId {
    /// Сетевой тег для отправки. У «Системы» тега нет — сообщения не уходят.
    pub(crate) fn tag(&self) -> Option<ChatTag> {
        match self {
            ChatId::System => None,
            ChatId::Dm(p) => Some(ChatTag::Personal(*p)),
            ChatId::Group(g) => Some(ChatTag::Group(g.clone())),
        }
    }

    /// Из persisted-ключа (chats.json): dm:<hex> / group:<code>.
    pub(crate) fn from_key(key: &str) -> Option<ChatId> {
        let (kind, rest) = key.split_once(':')?;
        match kind {
            "dm" => PeerId::from_hex(rest).map(ChatId::Dm),
            "group" if !rest.is_empty() => Some(ChatId::Group(rest.to_string())),
            _ => None,
        }
    }

    /// У лички и групп есть QR-приглашение, у системного лога — нет.
    pub(crate) fn has_qr(&self) -> bool {
        !matches!(self, ChatId::System)
    }

    /// Ключ для persisted-имени (chatnames.txt): dm:<hex> или group:<code>.
    /// У «Системы» ключа нет — её имя не переименовывается.
    pub(crate) fn key(&self) -> Option<String> {
        match self {
            ChatId::System => None,
            ChatId::Dm(p) => Some(format!("dm:{}", p.to_hex())),
            ChatId::Group(g) => Some(format!("group:{g}")),
        }
    }
}

pub(crate) struct ChatMeta {
    pub(crate) id: ChatId,
    pub(crate) lines: Vec<ChatLine>,
    pub(crate) unread: u32,
}

/// Запись истории звонков (calls.json).
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct CallEntry {
    /// PeerId hex (для повторного звонка).
    pub(crate) peer: String,
    /// Имя на момент звонка.
    pub(crate) name: String,
    /// true — исходящий, false — входящий.
    pub(crate) dir_out: bool,
    /// answered | missed | declined | cancelled | no_answer
    pub(crate) outcome: String,
    /// В звонке было видео.
    pub(crate) video: bool,
    /// Unix-время начала звонка/ринга.
    pub(crate) at: u64,
    /// Длительность разговора (сек), 0 если не соединились.
    pub(crate) dur: u32,
}

/// Формат длительности: 1:05 / 12:34 / 1:02:03.
pub(crate) fn format_dur(secs: u32) -> String {
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

pub(crate) struct App {
    pub(crate) mesh: Mesh,
    /// Window insets Android (физ. px) — отступы шапки/нижней панели под
    /// статус-бар/вырез/навигацию; десктоп: всегда нули.
    pub(crate) insets: Insets,
    pub(crate) my_name: String,
    pub(crate) name_draft: String,
    pub(crate) my_id: PeerId,
    pub(crate) peers: HashMap<PeerId, PeerState>,
    /// Отдельные чаты: системный лог, личка по пирам, группы по коду.
    pub(crate) chats: Vec<ChatMeta>,
    pub(crate) active_chat: usize,
    /// Текущий активный нижний таб (0 — Чаты, 1 — Группы, 2 — Настройки).
    pub(crate) bottom_tab: usize,
    /// раскрыто подменю «⋯» в шапке чата
    pub(crate) menu_open: bool,
    /// Выделенное сообщение в активном чате (тап по пузырю): панель
    /// действий «Копировать»/«Удалить». None — ничего не выделено.
    pub(crate) selected_line: Option<usize>,
    /// Квитанции доставки своих личных сообщений: msg_id -> (доставлено,
    /// прочитано). Рендер ✓/✓✓ в пузыре; персист в chats.json.
    pub(crate) receipts: HashMap<u64, (bool, bool)>,
    /// QR-панель в текущем чате открыта
    pub(crate) qr_open: bool,
    /// Данные QR текущего чата (живут тут — widget borrows them)
    pub(crate) qr_data: Option<qr_code::Data>,
    /// Ссылка-приглашение текущего чата (текст под QR, копируется)
    pub(crate) invite: Option<String>,
    /// код группы в поле ввода (создать/войти)
    pub(crate) group_code: String,
    /// ссылка-приглашение в поле «Подключить» (сайдбар)
    pub(crate) connect_draft: String,
    /// Свои имена чатов: ключ (ChatId::key) -> имя (chatnames.txt)
    pub(crate) chat_names: HashMap<String, String>,
    /// инлайн-поле переименования открыто (меню «⋯»)
    pub(crate) rename_open: bool,
    pub(crate) rename_draft: String,
    /// поисковый запрос: фильтрует пиров и чаты в сайдбаре
    pub(crate) search_query: String,
    /// черновики публичного профиля (настройки)
    pub(crate) first_draft: String,
    pub(crate) last_draft: String,
    pub(crate) phone_draft: String,
    /// DHT: черновик bootstrap-узла + включён ли (dht_on.txt)
    pub(crate) dht_boot_draft: String,
    pub(crate) dht_on: bool,
    /// мой публичный адрес (host:port) для ссылок-приглашений; None — только LAN
    pub(crate) my_addr: Option<String>,
    /// черновик «Мой адрес» в настройках
    pub(crate) my_addr_draft: String,
    /// черновик email (задел на будущее регистрации по почте)
    pub(crate) email_draft: String,
    /// черновик Peer ID для верификации другого пользователя
    pub(crate) verify_target_draft: String,
    /// выбранный уровень для верификации (1 или 2)
    pub(crate) verify_level: u8,
    /// мы основатель (валидный vouche от root-ключа VPS) — ✅ на своих строках
    pub(crate) my_founder: bool,
    /// черновик секрета «входа основателя» (Настройки → Профиль)
    pub(crate) founder_secret_draft: String,
    pub(crate) input: String,
    pub(crate) muted: bool,
    /// Активный звонок (пир): баннер «Идём звонок» + «Завершить».
    pub(crate) call: Option<PeerId>,
    /// Исходящий звонок: Ring отправлен, ждём RingAck («Отменить звонок»).
    pub(crate) calling: Option<PeerId>,
    /// Входящий звонок: рингтон, «Ответить/Отклонить».
    pub(crate) incoming: Option<PeerId>,
    /// Когда зазвонил входящий — авто-отмена через 30с (Tick).
    pub(crate) ring_since: Option<Instant>,
    /// Ring дёрнут через relay повторно (при «мёртвых» QUIC-коннектах):
    /// момент последней ретранслированной попытки (Tick, ~6с шаг).
    pub(crate) ring_retried: Option<Instant>,
    /// Тосты на экране: (текст, момент создания) — тухнут через 5с.
    pub(crate) toasts: Vec<(String, Instant)>,
    /// Чаты изменены, chats.json не записан — Tick пишет в фоне (не UI-поток).
    pub(crate) persist_dirty: bool,
    /// Задача записи chats.json выполняется — вторую не запускаем.
    pub(crate) persist_running: bool,
    /// Момент последней записи chats.json — дебаунс 1с.
    pub(crate) last_persist: Instant,
    /// Сколько последних сообщений рендерить в ленте; «Загрузить ещё» +80.
    pub(crate) chat_window: usize,
    /// Мьют микрофона до звонка — вернуть после завершения (без персиста).
    pub(crate) muted_before_call: Option<bool>,
    /// История звонков (calls.json), новые — первыми.
    pub(crate) call_log: Vec<CallEntry>,
    /// Текущий звонок исходящий (направление для истории).
    pub(crate) call_outgoing: bool,
    /// Когда звонок соединился (для таймера и длительности в истории).
    pub(crate) call_started: Option<Instant>,
    /// Когда начался ринг (unix) — время в истории.
    pub(crate) call_ring_unix: u64,
    /// Исходящий звонок запрошен с видео (CallPeerVideo).
    pub(crate) call_video_request: bool,
    /// Входящий ринг — видеозвонок.
    pub(crate) incoming_video: bool,
    /// Локальная камера включена в звонке.
    pub(crate) video_on: bool,
    /// Видео использовалось в этом звонке (для истории).
    pub(crate) video_ever: bool,
    /// Собеседник сообщил, что его видео включено.
    pub(crate) remote_video_on: bool,
    /// Последний видеокадр собеседника (seq, handle).
    pub(crate) remote_video: Option<(u32, iced::widget::image::Handle)>,
    /// Последний локальный кадр для превью (seq, handle).
    pub(crate) local_video: Option<(u32, iced::widget::image::Handle)>,
    pub(crate) mic_level: f32,
    pub(crate) mic_devices: Vec<String>,
    pub(crate) spk_devices: Vec<String>,
    pub(crate) mic_selected: String,
    pub(crate) spk_selected: String,
    pub(crate) recover_pass: String,
    pub(crate) recover_code: String,
    /// забаненные за имперсонацию госорганов — не спамим чат повторами
    pub(crate) banned: HashSet<PeerId>,
    /// в настройках чата разрешена нецензурная лексика (мат не прячется и не блокируется)
    pub(crate) allow_profanity: bool,
    /// отправка ссылок разрешена юзером (по умолчанию запрещена)
    pub(crate) allow_links: bool,
    pub(crate) screen: Screen,
    /// масштаб интерфейса 0.75..=2.0 (Ctrl+= / Ctrl+- / Ctrl+0)
    pub(crate) ui_scale: f32,
    /// Текущий размер окна (логические px) — источник breakpoint'ов.
    pub(crate) win_size: Size,
    /// Экран до перехода в Настройки — системная «Назад» возвращает сюда.
    pub(crate) prev_screen: Screen,
    /// Инлайн-панель «Новый чат» в колонке чатов открыта.
    pub(crate) new_chat_open: bool,
    /// Какое поле ввода в фокусе (для маршрутизации IME-коммитов в Settings).
    pub(crate) focused_field: FocusedFieldKind,
    /// Собственный уровень верификации (0 = не верифицирован, 1 = пользователь, 2 = модератор).
    pub(crate) verification_level: u8,
    /// Статус последней попытки верификации (сообщение об ошибке или успех).
    pub(crate) verification_status: Option<String>,
    /// Имя аккаунта (один аккаунт — все устройства); None — не в аккаунте.
    pub(crate) account_name: Option<String>,
    /// Ник аккаунта (сменю сам; другие устройства получают AccountEvent).
    pub(crate) account_nickname: Option<String>,
    /// Уровень аккаунта (0 — не верифицирован: гейт relay отклоняет запись).
    pub(crate) account_level: u8,
    /// Соль с relay — ключ истории выводится из пароля + соли.
    pub(crate) account_salt: [u8; 16],
    /// Ключ E2EE-истории (argon2id из пароля+соли); None — история не шифруется.
    pub(crate) account_key: Option<[u8; 32]>,
    /// Пароль для текущей Create/Login — забирается при AccountResult.
    pub(crate) account_pass_pending: Option<String>,
    /// Черновики аккаунт-форм (настройки).
    pub(crate) account_name_draft: String,
    pub(crate) account_pass_draft: String,
    pub(crate) account_nickname_draft: String,
    /// Черновик «верифицировать аккаунт по имени» (основатель).
    pub(crate) verify_account_draft: String,
    /// Выбранный уровень для верификации аккаунта (1 или 2).
    pub(crate) verify_account_level: u8,
    /// Статус аккаунт-операций (ошибка или успех).
    pub(crate) account_status: Option<String>,
    /// Курсор выборки истории: последний seq на relay.
    pub(crate) sync_cursor: u64,
    /// Идёт пагинация истории (после логина тянем страницы до пустой).
    pub(crate) sync_fetching: bool,
    // ─── онбординг (жёсткий гейт: аккаунт уровнем 0 → экран онбординга) ───
    /// Статус онбординга (ошибка/успех; отображается на экране).
    pub(crate) onboard_status: Option<String>,
    /// Сгенерированный код-приглашения (наш IssueInvite): код + QR.
    pub(crate) onboard_invite_code: Option<String>,
    /// QR из кода-приглашения (живёт в App, чтобы виджет qr_code не borrows local).
    pub(crate) onboard_qr_data: Option<qr_code::Data>,
    /// Черновик поля «код-приглашение» (активация).
    pub(crate) onboard_invite_draft: String,
    /// Черновики заявки основателю (имя/фамилия/телефон/email).
    pub(crate) onboard_req_name: String,
    pub(crate) onboard_req_surname: String,
    pub(crate) onboard_req_phone: String,
    pub(crate) onboard_req_email: String,
    /// Заявки на верификацию (основатель: ListVerifyRequests + пуш).
    pub(crate) verify_requests: Vec<mc_relay::VerifyRequest>,
}

/// Масштаб интерфейса: читается из ui_scale.txt, clamp 0.75..=2.0.
pub(crate) fn load_ui_scale() -> f32 {
    read_saved_device("ui_scale.txt")
        .and_then(|s| s.parse::<f32>().ok())
        .map(|v| v.clamp(0.75, 2.0))
        .unwrap_or(1.0)
}

/// Свои имена чатов: chatnames.txt — строки «ключ имя» (режем по первому
/// пробелу, без serde). Ключи: dm:<hex> / group:<code> — см. ChatId::key.
pub(crate) fn load_chat_names() -> HashMap<String, String> {
    read_saved_device("chatnames.txt")
        .map(|s| {
            s.lines()
                .filter_map(|l| {
                    let (k, v) = l.split_once(' ')?;
                    let k = k.trim();
                    let v = v.trim();
                    (!k.is_empty() && !v.is_empty()).then(|| (k.to_string(), v.to_string()))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn save_chat_names(names: &HashMap<String, String>) {
    let mut lines: Vec<String> = names
        .iter()
        .map(|(k, v)| format!("{k} {v}"))
        .collect();
    lines.sort();
    save_device("chatnames.txt", Some(&lines.join("\n")));
}

/// Загрузить чаты с диска (chats.json) + квитанции своих сообщений
/// (msg_id -> delivered/read). System-чат всегда на индексе 0.
/// Битый/отсутствующий файл — просто пустой список (кроме System).
pub(crate) fn load_chats() -> (Vec<ChatMeta>, HashMap<u64, (bool, bool)>) {
    let mut chats = vec![ChatMeta {
        id: ChatId::System,
        lines: Vec::new(),
        unread: 0,
    }];
    let mut receipts = HashMap::new();
    let saved = match load_chats_file() {
        Some(s) => s,
        None => return (chats, receipts),
    };
    for c in saved {
        let id = match ChatId::from_key(&c.key) {
            Some(id) => id,
            None => continue, // неизвестный ключ — пропускаем
        };
        for l in &c.lines {
            if l.mine && (l.delivered || l.read) {
                if let Some(mid) = l.msg_id {
                    receipts.insert(mid, (l.delivered, l.read));
                }
            }
        }
        let lines = c
            .lines
            .iter()
            .map(|l| ChatLine {
                who: l.who.clone(),
                ts: l.ts.clone(),
                system: l.system,
                text: l.text.clone(),
                mine: l.mine,
                sent_at: None,
                sent_unix: l.sent_unix,
                msg_id: l.msg_id,
            })
            .collect();
        chats.push(ChatMeta {
            id,
            lines,
            unread: c.unread,
        });
    }
    (chats, receipts)
}

/// Снапшот чатов для записи (chats.json): все, кроме System.
pub(crate) fn build_saved_chats(app: &App) -> Vec<SavedChat> {
    app.chats
        .iter()
        .filter(|c| !matches!(c.id, ChatId::System))
        .filter_map(|c| {
            let key = c.id.key()?;
            let lines = c
                .lines
                .iter()
                .map(|l| {
                    let (delivered, read) = l
                        .msg_id
                        .and_then(|id| app.receipts.get(&id))
                        .copied()
                        .unwrap_or((false, false));
                    SavedLine {
                        who: l.who.clone(),
                        ts: l.ts.clone(),
                        system: l.system,
                        text: l.text.clone(),
                        mine: l.mine,
                        sent_unix: l.sent_unix,
                        msg_id: l.msg_id,
                        delivered,
                        read,
                    }
                })
                .collect();
            Some(SavedChat {
                key,
                unread: c.unread,
                lines,
            })
        })
        .collect()
}

/// Сохранить чаты на диск (chats.json): все, кроме System.
pub(crate) fn persist_chats(app: &App) {
    let saved = build_saved_chats(app);
    if let Err(e) = save_chats_file(&saved) {
        tracing::warn!("chats.json: {e}");
    }
}

#[derive(Clone)]
pub(crate) enum Message {
    InputChanged(String),
    Send,
    ToggleMic,
    Tick,
    /// Фоновая запись chats.json завершена.
    Persisted,
    /// Показать ещё 80 исторических сообщений в ленте (окно).
    MoreHistory,
    MeshEvent(MeshEvent),
    MicDevice(String),
    SpkDevice(String),
    NameChanged(String),
    SaveName,
    RecoverPassChanged(String),
    RecoverCodeChanged(String),
    ExportRecovery,
    ImportRecovery,
    CopyName,
    CopyPeerId,
    ToggleProfanity,
    ToggleLinks,
    ToggleMenu,
    /// Новый размер окна (логические px) — от подписки на Window::Resized.
    WindowResized(Size),
    /// Новые window insets (физ. px) — Android JNI-мост, перерисовка по факту.
    InsetsChanged(Insets),
    /// Инлайн-панель «Новый чат» в колонке чатов.
    ToggleNewChat,
    /// Системная клавиша «Назад» (Android): закрыть оверлей/экран или
    /// вернуться на предыдущий; в корне — свернуть приложение.
    Back,
    /// Удалить своё сообщение (<60с): индекс строки в текущем чате.
    DeleteLine(usize),
    /// Выделить сообщение (тап по пузырю): панель «Копировать»/«Удалить».
    /// Повторный тап по тому же индексу — снять выделение.
    SelectLine(usize),
    /// Скопировать текст выделенного сообщения в буфер обмена.
    CopySelected,
    /// Показ/скрытие QR-панели (QR + ссылка-приглашение) в текущем чате.
    ToggleQr,
    /// Скопировать ссылку-приглашение текущего чата.
    CopyInvite,
    /// Черновик поля «Подключить по ссылке» (сайдбар).
    ConnectChanged(String),
    /// Подключиться по вставленной ссылке-приглашению.
    ConnectInvite,
    /// Итог ручного подключения (async dial).
    ConnectDone(Result<InviteKind, String>),
    /// Черновик «Мой адрес» (настройки).
    MyAddrChanged(String),
    /// Сохранить «Мой адрес» — подставляется в ссылки-приглашения.
    MyAddrSave,
    /// Черновик секрета основателя (вход через VPS).
    FounderSecretChanged(String),
    /// Вход как основатель: VPS сверяет секрет и подписывает vouche.
    FounderLogin,
    OpenChat(usize),
    /// Позвонить пиру (личка): Ring + ожидание ответа.
    CallPeer(PeerId),
    /// Позвонить с видео (VideoRing).
    CallPeerVideo(PeerId),
    /// Вкл/выкл локальное видео в активном звонке.
    ToggleVideo,
    /// Ответить на входящий звонок (RingAck).
    AnswerCall,
    /// Отклонить входящий звонок (RingEnd).
    DeclineCall,
    /// Отменить исходящий звонок (RingEnd).
    CancelCall,
    /// Завершить активный звонок (RingEnd).
    EndCall,
    /// Удалить текущий чат (личка/группа) — только локально.
    DeleteChat,
    OpenDm(PeerId),
    CreateGroup,
    GroupCodeChanged(String),
    JoinGroup,
    SwitchScreen(Screen),
    ScaleUp,
    ScaleDown,
    ScaleReset,
    ScaleSet(f32),
    /// Публичный профиль: черновики имя/фамилия/телефон/email + сохранение.
    FirstChanged(String),
    LastChanged(String),
    PhoneChanged(String),
    EmailChanged(String),
    SaveProfile,
    /// Переименование чата: открыть инлайн-поле / черновик / сохранить.
    OpenRename,
    RenameChanged(String),
    SaveRename,
    CancelRename,
    /// Поисковый запрос: фильтрует пиров и чаты в сайдбаре.
    SearchChanged(String),
    /// DHT: черновик bootstrap-узла + включение (односторонее за сессию).
    DhtBootChanged(String),
    ImeEvent(ImeEvent),
    /// Android: итог диалога RECORD_AUDIO (JNI-мост perm_bridge). true —
    /// перезапуск захвата; false — только лог (микрофон по дефолту выключен).
    MicPermissionResult(bool),
    ToggleDht,
    /// Запрос уровня верификации своего аккаунта (отправляется на relay).
    CheckMyVerification,
    /// Черновик Peer ID для верификации.
    VerifyTargetChanged(String),
    /// Выбран уровень для верификации другого пользователя.
    VerifyLevelSelected(u8),
    /// Отправить запрос верификации на relay.
    DoVerifyUser,
    /// Черновик имени аккаунта.
    AccountNameChanged(String),
    /// Черновик пароля аккаунта.
    AccountPassChanged(String),
    /// Черновик ника аккаунта.
    AccountNicknameChanged(String),
    /// Создать аккаунт (имя+пароль → relay).
    AccountCreate,
    /// Войти в аккаунт (имя+пароль → relay).
    AccountLogin,
    /// Выйти из аккаунта (локально: account.txt + состояние).
    AccountLogout,
    /// Сохранить новый ник аккаунта (→ relay SetNickname).
    AccountNicknameSave,
    /// Черновик имени аккаунта для верификации (основатель).
    VerifyAccountNameChanged(String),
    /// Выбран уровень верификации аккаунта.
    VerifyAccountLevelSelected(u8),
    /// Верифицировать аккаунт по имени (→ relay VerifyAccount).
    VerifyAccountDo,
    /// Черновик поля «код-приглашение» (онбординг).
    OnboardInviteChanged(String),
    /// Сгенерировать одноразовый код-приглашение (→ relay IssueInvite).
    IssueInvite,
    /// Активировать введённый код-приглашение (→ relay RedeemInvite).
    RedeemInvite,
    /// Черновик заявки основателю: имя.
    OnboardReqNameChanged(String),
    /// Черновик заявки основателю: фамилия.
    OnboardReqSurnameChanged(String),
    /// Черновик заявки основателю: телефон.
    OnboardReqPhoneChanged(String),
    /// Черновик заявки основателю: email.
    OnboardReqEmailChanged(String),
    /// Отправить заявку основателю (→ relay RequestVerification).
    RequestVerification,
    /// Обновить список заявок на верификацию (→ relay ListVerifyRequests).
    RefreshVerifyRequests,
    /// Одобрить заявку: верифицировать её аккаунт уровнем 1.
    ApproveVerifyRequest(String),
    /// Сканировать QR-код-приглашения камерой (только Android).
    ScanQr,
    /// Смена нижнего таба навигации (Telegram-style).
    BottomTabSelected(usize),
    /// Какое поле ввода в фокусе (для маршрутизации IME-коммитов в Settings).
    /// Используется вместо вечного записи в app.input, чтобы письма от Gboard/клавиатуры
    /// попадали в нужное настройка-поле, а не всегда в композитор чатов.
    FocusedField(FocusedFieldKind),
}

/// Какой тип поля в фокусе.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FocusedFieldKind {
    None,
    Name,          // name_draft
    First,         // first_draft
    Last,          // last_draft
    Phone,         // phone_draft
    Email,         // email_draft
    GroupCode,     // group_code
    ConnectDraft,  // connect_draft
    MyAddr,        // my_addr_draft
    RecoverPass,   // recover_pass
    RecoverCode,   // recover_code
    DhtBoot,       // dht_boot_draft
    Search,        // search_query
    FounderSecret, // founder_secret_draft
    VerifyTarget,  // verify_target_draft
    Rename,        // rename_draft
    AccountName,       // account_name_draft
    AccountPass,       // account_pass_draft
    AccountNickname,   // account_nickname_draft
    VerifyAccountName, // verify_account_draft
    OnboardInvite,     // onboard_invite_draft
    OnboardReqName,    // onboard_req_name
    OnboardReqSurname, // onboard_req_surname
    OnboardReqPhone,   // onboard_req_phone
    OnboardReqEmail,   // onboard_req_email
    Composer,      // input (композер чата)
}

impl App {
    pub(crate) fn new(mesh: Mesh) -> Self {
        let devices = mc_audio::list_devices();
        let mic_devices: Vec<String> = devices
            .iter()
            .filter(|(_, i, _)| *i)
            .map(|(n, _, _)| n.clone())
            .collect();
        let spk_devices: Vec<String> = devices
            .iter()
            .filter(|(_, _, o)| *o)
            .map(|(n, _, _)| n.clone())
            .collect();
        let mic_selected = mesh
            .audio
            .mic_device
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| mc_audio::input_device_name().unwrap_or_default());
        let spk_selected = mesh
            .audio
            .spk_device
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| mc_audio::output_device_name().unwrap_or_default());
        let saved_account = load_account();
        let my_name = mesh.my_name.lock().unwrap().clone();
        let my_founder = mesh.is_me_founder();
        let my_muted = mesh.mute.load(Ordering::Relaxed);
        let (chats, receipts) = load_chats();
        Self {
            my_id: mesh.my_id,
            my_name: my_name.clone(),
            name_draft: my_name,
            mesh,
            insets: insets_current(),
            peers: HashMap::new(),
            chats,
            receipts,
            active_chat: 0,
            bottom_tab: 0,
            menu_open: false,
            selected_line: None,
            qr_open: false,
            qr_data: None,
            invite: None,
            group_code: String::new(),
            connect_draft: String::new(),
            my_addr: read_saved_device("myaddr.txt"),
            my_addr_draft: read_saved_device("myaddr.txt").unwrap_or_default(),
            my_founder,
            founder_secret_draft: String::new(),
            input: String::new(),
            muted: my_muted,
            focused_field: FocusedFieldKind::None,
            verification_level: 0,
            call: None,
            calling: None,
            incoming: None,
            ring_since: None,
            ring_retried: None,
            toasts: Vec::new(),
            persist_dirty: false,
            persist_running: false,
            last_persist: Instant::now(),
            chat_window: 80,
            muted_before_call: None,
            call_log: load_calls_file(),
            call_outgoing: false,
            call_started: None,
            call_ring_unix: 0,
            call_video_request: false,
            incoming_video: false,
            video_on: false,
            video_ever: false,
            remote_video_on: false,
            remote_video: None,
            local_video: None,
            mic_level: 0.0,
            mic_devices,
            spk_devices,
            mic_selected,
            spk_selected,
            recover_pass: String::new(),
            recover_code: String::new(),
            banned: HashSet::new(),
            // Фильтр нецензурной лексики по умолчанию ВЫКЛЮЧЕН (ложные срабатывания);
            // включается явно в Настройках → Контент («0» в profanity.txt).
            allow_profanity: read_saved_device("profanity.txt")
                .map(|s| s == "1")
                .unwrap_or(true),
            allow_links: read_saved_device("links.txt").is_some_and(|s| s == "1"),
            screen: Screen::Chats,
            ui_scale: load_ui_scale(),
            // Совпадает с initial size окна в run_gui; дальше — из Resized.
            win_size: Size::new(960.0, 800.0),
            prev_screen: Screen::Chats,
            new_chat_open: false,
            verification_status: None,
            account_name: saved_account.as_ref().map(|c| c.name.clone()),
            account_nickname: None,
            account_level: 0,
            account_salt: [0u8; 16],
            account_key: None,
            account_pass_pending: None,
            account_name_draft: String::new(),
            account_pass_draft: String::new(),
            account_nickname_draft: String::new(),
            verify_account_draft: String::new(),
            verify_account_level: 1,
            account_status: None,
            sync_cursor: 0,
            sync_fetching: false,
            onboard_status: None,
            onboard_invite_code: None,
            onboard_qr_data: None,
            onboard_invite_draft: String::new(),
            onboard_req_name: String::new(),
            onboard_req_surname: String::new(),
            onboard_req_phone: String::new(),
            onboard_req_email: String::new(),
            verify_requests: Vec::new(),
            chat_names: load_chat_names(),
            rename_open: false,
            rename_draft: String::new(),
            search_query: String::new(),
            first_draft: read_saved_device("first.txt").unwrap_or_default(),
            last_draft: read_saved_device("last.txt").unwrap_or_default(),
            phone_draft: read_saved_device("phone.txt").unwrap_or_default(),
            email_draft: read_saved_device("email.txt").unwrap_or_default(),
            verify_target_draft: String::new(),
            verify_level: 0,
            dht_boot_draft: String::new(),
            dht_on: read_saved_device("dht_on.txt").is_some_and(|s| s == "1"),
        }
    }

    /// Линии активного чата.
    pub(crate) fn chat_mut(&mut self) -> &mut Vec<ChatLine> {
        &mut self.chats[self.active_chat].lines
    }

    /// Индекс чата по id; если нет — создать в конце списка.
    pub(crate) fn ensure_chat(&mut self, id: ChatId) -> usize {
        if let Some(i) = self.chats.iter().position(|c| c.id == id) {
            return i;
        }
        self.chats.push(ChatMeta {
            id,
            lines: Vec::new(),
            unread: 0,
        });
        self.chats.len() - 1
    }

    /// Открыть чат и сбросить непрочитанное.
    pub(crate) fn open_chat(&mut self, id: ChatId) {
        let i = self.ensure_chat(id);
        self.active_chat = i;
        self.chats[i].unread = 0;
        self.menu_open = false;
        self.selected_line = None;
        self.mark_chat_read(i);
    }

    /// Личка: отправить watermark прочтения (max msg_id входящих) — у
    /// собеседника загорается вторая галочка. Группы/система — пропускаем.
    pub(crate) fn mark_chat_read(&mut self, idx: usize) {
        let peer = match self.chats.get(idx).map(|c| c.id.clone()) {
            Some(ChatId::Dm(p)) => p,
            _ => return,
        };
        let last = self.chats[idx]
            .lines
            .iter()
            .filter(|l| !l.mine && !l.system)
            .filter_map(|l| l.msg_id)
            .max();
        if let Some(id) = last {
            self.mesh.send_read(peer, &ChatTag::Personal(peer), id);
        }
    }

    /// Тост на экране (тухнет через 5с — чистит Tick).
    pub(crate) fn toast(&mut self, text: impl Into<String>) {
        self.toasts.push((text.into(), Instant::now()));
        if self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
    }

    /// Отображаемое имя пира (баннер/тосты).
    pub(crate) fn peer_name(&self, id: PeerId) -> String {
        self.peers
            .get(&id)
            .map(|ps| ps.name.clone())
            .unwrap_or_else(|| short_id(id))
    }

    /// Идёт звонок/ринг (любая фаза) — оболочка прячет табы и показывает
    /// полноэкранный экран звонка.
    pub(crate) fn in_call(&self) -> bool {
        self.call.is_some() || self.calling.is_some() || self.incoming.is_some()
    }

    /// Звонок занят — новые звонки не принимаем.
    pub(crate) fn call_busy(&self) -> bool {
        self.in_call()
    }

    /// Включить/выключить локальное видео в активном звонке и сообщить пиру.
    pub(crate) fn set_video_local(&mut self, on: bool) {
        self.video_on = on;
        self.mesh.video_on.store(on, Ordering::Relaxed);
        if on {
            self.video_ever = true;
        } else {
            self.local_video = None;
        }
        if let Some(p) = self.call {
            self.mesh.send_video_state(p, on);
        }
    }

    /// Завершить звонок/ринг: записать итог в историю (calls.json), сбросить
    /// стейт звонка/видео и вернуть мьют микрофона.
    pub(crate) fn finish_call(&mut self, outcome: &str) {
        if let Some(peer) = self.call.or(self.calling).or(self.incoming) {
            let dur = self
                .call_started
                .map(|t| t.elapsed().as_secs().min(u32::MAX as u64) as u32)
                .unwrap_or(0);
            let at = if self.call_ring_unix > 0 {
                self.call_ring_unix
            } else {
                now_unix()
            };
            let entry = CallEntry {
                peer: peer.to_hex(),
                name: self.peer_name(peer),
                dir_out: self.call_outgoing,
                outcome: outcome.to_string(),
                video: self.video_ever || self.call_video_request || self.incoming_video,
                at,
                dur,
            };
            self.call_log.insert(0, entry);
            if self.call_log.len() > 100 {
                self.call_log.truncate(100);
            }
            if let Err(e) = save_calls_file(&self.call_log) {
                tracing::warn!("calls.json: {e}");
            }
        }
        self.end_call();
    }

    /// Полный сброс состояния звонка/ринга/видео + возврат мьюта микрофона.
    /// mic_mute.txt не трогаем — там и так состояние «до звонка».
    pub(crate) fn end_call(&mut self) {
        *self.mesh.call.lock().unwrap() = None;
        *self.mesh.incoming.lock().unwrap() = None;
        self.call = None;
        self.calling = None;
        self.incoming = None;
        self.ring_since = None;
        self.ring_retried = None;
        self.call_started = None;
        self.call_ring_unix = 0;
        self.call_outgoing = false;
        self.call_video_request = false;
        self.incoming_video = false;
        self.video_on = false;
        self.video_ever = false;
        self.remote_video_on = false;
        self.remote_video = None;
        self.local_video = None;
        self.mesh.video_on.store(false, Ordering::Relaxed);
        if let Some(m) = self.muted_before_call.take() {
            self.muted = m;
            self.mesh.mute.store(m, Ordering::Relaxed);
        }
    }

    pub(crate) fn chat_title(&self, id: &ChatId) -> String {
        // Свое имя чата важнее автогенерируемого.
        if let Some(key) = id.key() {
            if let Some(name) = self.chat_names.get(&key) {
                return name.clone();
            }
        }
        match id {
            ChatId::System => "Система".into(),
            ChatId::Dm(p) => self
                .peers
                .get(p)
                .map(|ps| {
                    if ps.is_founder {
                        format!("@{}", ps.name)
                    } else {
                        format!("@{}", ps.name)
                    }
                })
                .unwrap_or_else(|| format!("@{}", short_id(*p))),
            ChatId::Group(g) => format!("чат {}", g),
        }
    }
}
