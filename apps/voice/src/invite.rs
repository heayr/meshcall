//! Парсинг и формирование ссылок-приглашений (`meshcall:peer:...`, `meshcall:group:...`).

use mc_protocol::PeerId;
use std::net::SocketAddr;

/// Что за приглашение: личный пир или группа.
#[derive(Clone)]
pub enum InviteKind {
    Peer(PeerId),
    Group(String),
}

/// Разобранная ссылка-приглашение.
pub struct ParsedInvite {
    pub kind: InviteKind,
    pub addr: Option<SocketAddr>,
    pub cert_der: Option<Vec<u8>>,
}

/// Разбор ссылки-приглашения.
pub fn parse_invite(s: &str) -> anyhow::Result<ParsedInvite> {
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
            cert_der = Some(hex_decode(cert).context("сертификат в ссылке повреждён (не hex)")?);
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
            anyhow::bail!("пустой код чата в ссылке");
        }
        InviteKind::Group(code.to_string())
    } else {
        anyhow::bail!("в ссылке нет ни «peer:», ни «group:»");
    };

    Ok(ParsedInvite { kind, addr, cert_der })
}

fn hex_decode(hex: &str) -> anyhow::Result<Vec<u8>> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
        .collect::<anyhow::Result<Vec<_>, _>>()
        .context("неверный hex")
}

/// Формирование payload ссылки-приглашения чата.
pub fn invite_payload(
    id: &crate::app_state::ChatId,
    my_id: PeerId,
    my_addr: Option<&str>,
    cert_hex: &str,
) -> Option<String> {
    use mc_protocol::ChatTag;
    let mut payload = match id {
        crate::app_state::ChatId::System => return None,
        crate::app_state::ChatId::Group(code) => format!("meshcall:group:{code}"),
        crate::app_state::ChatId::Dm(_) => format!("meshcall:peer:{}", my_id.to_hex()),
    };
    if let Some(addr) = my_addr {
        payload.push_str(&format!("@{addr}"));
    }
    payload.push_str(&format!("?cert={cert_hex}"));
    Some(payload)
}