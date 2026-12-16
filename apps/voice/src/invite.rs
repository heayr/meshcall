//! Приглашения: формат ссылок meshcall:peer/group, разбор и ручное подключение.

use crate::*;
use anyhow::{bail, Context, Result};
use mc_net::dial;
use std::net::SocketAddr;
use std::sync::Arc;

/// Ссылка-приглашение чата: `meshcall:peer:<id>[@host:port][?cert=<hex>]`
/// или `meshcall:group:<code>[@host:port][?cert=<hex>]`. Адрес и сертификат
/// опциональны: без адреса пир ищется только в LAN (broadcast/DHT), сертификат
/// пинит пира при прямом dial-е. У лобби приглашений нет.
pub(crate) fn invite_payload(
    id: &ChatId,
    my_id: PeerId,
    my_addr: Option<&str>,
    cert_hex: &str,
) -> Option<String> {
    let mut payload = match id {
        ChatId::System => return None,
        ChatId::Group(code) => format!("meshcall:group:{code}"),
        ChatId::Dm(_) => format!("meshcall:peer:{}", my_id.to_hex()),
    };
    if let Some(addr) = my_addr {
        payload.push_str(&format!("@{addr}"));
    }
    payload.push_str(&format!("?cert={cert_hex}"));
    Some(payload)
}

/// Что за приглашение: личный пир или группа.
#[derive(Clone)]
pub(crate) enum InviteKind {
    Peer(PeerId),
    Group(String),
}

/// Разобранная ссылка-приглашение.
pub(crate) struct ParsedInvite {
    pub(crate) kind: InviteKind,
    pub(crate) addr: Option<SocketAddr>,
    pub(crate) cert_der: Option<Vec<u8>>,
}

/// Разбор ссылки-приглашения (см. invite_payload про формат).
pub(crate) fn parse_invite(s: &str) -> Result<ParsedInvite> {
    let s = s.trim();
    let rest = s
        .strip_prefix("meshcall:")
        .context("это не ссылка meshcall — должна начинаться с «meshcall:»")?;
    let (base, query) = match rest.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (rest, None),
    };
    let (core, addr_str) = match base.split_once('@') {
        Some((c, a)) => (c, Some(a)),
        None => (base, None),
    };

    let mut cert_der = None;
    if let Some(q) = query {
        if let Some(cert) = q.strip_prefix("cert=") {
            cert_der =
                Some(hex_decode(cert).context("сертификат в ссылке повреждён (не hex)")?);
        }
    }

    let addr = match addr_str {
        Some(a) => Some(
            a.parse::<SocketAddr>()
                .with_context(|| format!("адрес «{a}» неверный — нужен host:port"))?,
        ),
        None => None,
    };

    let kind = if let Some(pid) = core.strip_prefix("peer:") {
        InviteKind::Peer(PeerId::from_hex(pid).context("peer-id в ссылке неверный")?)
    } else if let Some(code) = core.strip_prefix("group:") {
        if code.is_empty() {
            bail!("пустой код чата в ссылке");
        }
        InviteKind::Group(code.to_string())
    } else {
        bail!("в ссылке нет ни «peer:», ни «group:»");
    };
    Ok(ParsedInvite {
        kind,
        addr,
        cert_der,
    })
}

/// Ручное подключение по ссылке: DNS + dial с таймаутом 10с + hello.
/// Cert из ссылки — якорь доверия (наш CA пира), без него dial не пройти.
pub(crate) async fn connect_manual(mesh: Mesh, inv: ParsedInvite) -> Result<InviteKind> {
    let addr = inv
        .addr
        .context("в ссылке нет адреса — такой пир ищется только в LAN")?;
    let cert_der = inv
        .cert_der
        .context("в ссылке нет сертификата — не с чем свериться")?;

    // Адрес может быть доменом, не только IP — резолвим.
    let target = tokio::net::lookup_host(&addr)
        .await
        .with_context(|| format!("«{addr}» не резолвится"))?
        .next()
        .context("«{addr}» не резолвится")?;

    let conn = tokio::time::timeout(std::time::Duration::from_secs(10), dial(&mesh.endpoint, target, &cert_der))
        .await
        .context("пир не ответил за 10 секунд (порт закрыт или фильтруется)")?
        .with_context(|| format!("не вышло на связи с {target}"))?;

    let conn = Arc::new(conn);
    let hello = mesh.hello_bytes();
    let _ = conn.send_datagram(bytes::Bytes::from(hello));
    // hello-хендлер сам привяжет addr->peer_id и поднимет PeerJoined.
    spawn_reader(mesh.clone(), conn);

    Ok(inv.kind)
}
