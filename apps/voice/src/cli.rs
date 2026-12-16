//! CLI-аргументы и headless-режим (--cli).

use crate::*;
use anyhow::Result;
use tokio::io::{AsyncBufReadExt, BufReader};

// ─────────────── аргументы ───────────────

pub(crate) struct Args {
    pub(crate) name: String,
    pub(crate) port: u16,
    pub(crate) discovery_port: u16,
    pub(crate) dht_enabled: bool,
    pub(crate) no_lan: bool,
    pub(crate) dht_port: u16,
    pub(crate) bootstraps_cli: Vec<String>,
    pub(crate) connect: Vec<PeerId>,
    pub(crate) cli: bool,
    pub(crate) mic: Option<String>,
    pub(crate) spk: Option<String>,
    /// Relay URL (--relay / сохранённый relay.txt); --no-relay выключает.
    pub(crate) relay: Option<String>,
}

pub(crate) fn parse_args() -> Args {
    let args: Vec<String> = std::env::args().collect();
    let explicit_name = args
        .iter()
        .position(|a| a == "--name")
        .and_then(|i| args.get(i + 1).cloned());
    // нет --name: берём сохранённое имя из config dir (GUI его туда пишет).
    // Имя под запретом фильтра не принимается ни от CLI, ни из файла.
    let name = match explicit_name {
        Some(n) => match name_blocked(&n) {
            Some(reason) => {
                eprintln!("имя «{n}» запрещено фильтром ({reason}) — использую сохранённое имя");
                read_saved_device("name.txt").unwrap_or_else(|| "anonymous".into())
            }
            None => {
                save_device("name.txt", Some(&n)); // CLI-имя тоже запоминается
                n
            }
        },
        None => {
            let saved = read_saved_device("name.txt").unwrap_or_else(|| "anonymous".into());
            match name_blocked(&saved) {
                Some(reason) => {
                    eprintln!(
                        "сохранённое имя «{saved}» запрещено фильтром ({reason}) — начинаю как anonymous"
                    );
                    "anonymous".into()
                }
                None => saved,
            }
        }
    };
    let port: u16 = args
        .iter()
        .position(|a| a == "--port")
        .and_then(|i| args.get(i + 1).cloned())
        .and_then(|p| p.parse().ok())
        .unwrap_or(DEFAULT_PORT);
    let discovery_port: u16 = args
        .iter()
        .position(|a| a == "--discovery-port")
        .and_then(|i| args.get(i + 1).cloned())
        .and_then(|p| p.parse().ok())
        .unwrap_or(mc_net::DISCOVERY_PORT);
    let dht_enabled = args.iter().any(|a| a == "--dht");
    let no_lan = args.iter().any(|a| a == "--no-lan");
    let dht_port: u16 = args
        .iter()
        .position(|a| a == "--dht-port")
        .and_then(|i| args.get(i + 1).cloned())
        .and_then(|p| p.parse().ok())
        .unwrap_or(mc_net::dht::DHT_DEFAULT_PORT);
    let bootstraps_cli: Vec<String> = args
        .iter()
        .enumerate()
        .filter(|(_, a)| *a == "--bootstrap")
        .filter_map(|(i, _)| args.get(i + 1).cloned())
        .collect();
    let mut connect: Vec<PeerId> = Vec::new();
    for i in 0..args.len() {
        if args[i] == "--connect" {
            match args.get(i + 1) {
                Some(s) => match PeerId::from_hex(s) {
                    Some(id) => connect.push(id),
                    None => eprintln!("--connect: невалидный peer id: {s}"),
                },
                None => eprintln!("--connect: нужно значение (peer id hex)"),
            }
        }
    }
    let cli = args.iter().any(|a| a == "--cli");
    let mic = args
        .iter()
        .position(|a| a == "--mic")
        .and_then(|i| args.get(i + 1).cloned());
    let spk = args
        .iter()
        .position(|a| a == "--spk")
        .and_then(|i| args.get(i + 1).cloned());
    // relay: --relay <url> запоминается в relay.txt; --no-relay стирает его.
    let no_relay = args.iter().any(|a| a == "--no-relay");
    let relay_cli = args
        .iter()
        .position(|a| a == "--relay")
        .and_then(|i| args.get(i + 1).cloned())
        .filter(|s| s.starts_with("ws://") || s.starts_with("wss://"));
    if let Some(url) = &relay_cli {
        save_device("relay.txt", Some(url));
    } else if no_relay {
        save_device("relay.txt", Some(""));
    }
    let relay = relay_cli;
    Args {
        name,
        port,
        discovery_port,
        dht_enabled,
        no_lan,
        dht_port,
        bootstraps_cli,
        connect,
        cli,
        mic,
        spk,
        relay,
    }
}

// ─────────────── CLI-режим (--cli) ───────────────

pub(crate) async fn run_cli() -> Result<()> {
    let mut rx = EVENTS.get().unwrap().subscribe();
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    loop {
        tokio::select! {
            line = lines.next_line() => {
                match line {
                    // Массовой рассылки больше нет — stdin CLI игнорируем.
                    Ok(Some(_)) => {}
                    Ok(None) | Err(_) => break,
                }
            }
            ev = rx.recv() => match ev {
                Ok(MeshEvent::Chat { from, text, .. }) => println!("[{}] {text}", short_id(from)),
                Ok(MeshEvent::PeerJoined { peer_id, name, .. }) => {
                    println!("== на связи: {name} [{}] ==", short_id(peer_id));
                }
                Ok(MeshEvent::PeerLeft { peer_id }) => {
                    println!("== пир [{}] отключился ==", short_id(peer_id));
                }
                Ok(_) => {}
                Err(_) => break,
            },
        }
    }
    Ok(())
}
