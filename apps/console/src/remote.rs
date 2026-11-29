//! Console jointe au relais d'une autre (SPEC.md, RELAIS-7), et
//! appairage vu de la nouvelle console (PAIR-8 ; IMPL.md, 6.4).
//!
//! Une console appairée n'a pas de relais intégré : elle retrouve le
//! relais de l'établissement comme un poste (DECOUV-1), par les adresses
//! qu'elle connaît puis par une recherche sur le réseau local, s'y
//! authentifie, et reçoit les mêmes messages qu'une console embarquée.

use crate::engine::Link;
use anyhow::{anyhow, bail, Result};
use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use surveo_identity::pairing::{new_key, normalize_code, PairGrant, PairRequest};
use surveo_identity::{Identity, Trust};
use surveo_net::{discovery, handshake, ClientWs, Refused, WsMessage};
use surveo_protocol::{this_platform, ConsoleInfo, FromConsole, RELAY_PORT};
use surveo_relay_core::{Frame, IDLE_TIMEOUT};
use tokio::sync::mpsc;

/// Durée d'une recherche du relais sur le réseau local.
const SEARCH_WAIT: Duration = Duration::from_millis(1500);
/// File des trames vers le relais ; au-delà, une trame est perdue.
const OUT_QUEUE: usize = 1024;

/// Envoi vers le relais d'une console jointe.
pub struct NetLink(mpsc::Sender<WsMessage>);

impl Link for NetLink {
    fn send(&self, m: &FromConsole) {
        let text = serde_json::to_string(m).expect("sérialisation d'un message de console");
        if self.0.try_send(WsMessage::Text(text.into())).is_err() {
            log::warn!("relais saturé : message perdu");
        }
    }

    fn send_binary(&self, frame: &[u8]) {
        if self.0.try_send(WsMessage::Binary(frame.to_vec().into())).is_err() {
            log::warn!("relais saturé : trame perdue");
        }
    }
}

/// Ajoute le port du relais à une adresse qui n'en a pas.
fn with_port(addr: &str) -> String {
    let addr = addr.trim();
    if addr.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok()) {
        addr.into()
    } else {
        format!("{addr}:{RELAY_PORT}")
    }
}

/// Rejoint le relais de l'établissement : adresses connues, puis
/// recherche sur le réseau local (DECOUV-1), en disant la version de cette
/// console (MAJ-9). Rend la connexion, l'adresse jointe et la version du
/// protocole du relais ; un refus du relais (console retirée, version) est
/// rendu tel quel.
pub async fn connect(me: &Identity, trust: &Trust, known: &[String], version: &str, discovery_port: u16) -> Result<(ClientWs, String, u16)> {
    let info = ConsoleInfo { version: version.into(), platform: this_platform() };
    let mut tried: Vec<String> = Vec::new();
    let mut refused = None;
    let found = |v: Vec<std::net::SocketAddr>| v.into_iter().map(|a| a.to_string());
    for pass in 0..2 {
        let addrs: Vec<String> = if pass == 0 { known.to_vec() } else { found(discovery::search(trust.etab_id(), SEARCH_WAIT, discovery_port).await?).collect() };
        for addr in addrs {
            if tried.contains(&addr) {
                continue;
            }
            tried.push(addr.clone());
            match handshake::connect_console(&addr, me, trust, &info).await {
                Ok((ws, _, protocol)) => return Ok((ws, addr, protocol)),
                Err(e) => match e.downcast::<Refused>() {
                    Ok(r) => {
                        log::warn!("relais {addr} : {}", r.0);
                        refused = Some(r);
                    }
                    Err(e) => log::debug!("relais {addr} : {e:#}"),
                },
            }
        }
    }
    match refused {
        Some(r) => Err(r.into()),
        None => Err(anyhow!("relais de l'établissement introuvable sur le réseau local")),
    }
}

/// Liaison établie : ce que la console envoie, et les trames reçues, qui
/// s'arrêtent quand la liaison se perd.
pub fn link(ws: ClientWs) -> (NetLink, mpsc::Receiver<Frame>) {
    let (mut sink, mut stream) = ws.split();
    let (out, mut out_rx) = mpsc::channel::<WsMessage>(OUT_QUEUE);
    let (frames, rx) = mpsc::channel(OUT_QUEUE);
    tokio::spawn(async move {
        while let Some(m) = out_rx.recv().await {
            if sink.send(m).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });
    tokio::spawn(async move {
        loop {
            let f = match tokio::time::timeout(IDLE_TIMEOUT, stream.next()).await {
                Ok(Some(Ok(WsMessage::Text(t)))) => Frame::Text(t.to_string()),
                Ok(Some(Ok(WsMessage::Binary(b)))) => Frame::Binary(b),
                Ok(Some(Ok(WsMessage::Close(_)))) | Ok(Some(Err(_))) | Ok(None) | Err(_) => break,
                Ok(Some(Ok(_))) => continue,
            };
            if frames.send(f).await.is_err() {
                break;
            }
        }
    });
    (NetLink(out), rx)
}

/// Appairage par ce code (PAIR-2, PAIR-8) : par l'adresse indiquée, ou par
/// les relais qui attendent un appairage sur le réseau local. Rend ce qui a
/// été accordé, la clé privée de la nouvelle console et l'adresse du
/// relais.
pub async fn pair(code: &str, teacher: &str, address: Option<&str>, version: &str, discovery_port: u16) -> Result<(PairGrant, String, String)> {
    let code = normalize_code(code).ok_or_else(|| anyhow!("Ce code n'a pas la forme attendue : huit caractères, comme K7QM-4TZP."))?;
    let teacher = teacher.trim();
    if teacher.is_empty() {
        bail!("Indiquez votre nom, tel que les élèves le verront.");
    }
    let addrs: Vec<String> = match address.map(str::trim).filter(|a| !a.is_empty()) {
        Some(a) => vec![with_port(a)],
        None => discovery::search_pairing(SEARCH_WAIT, discovery_port).await?.into_iter().map(|a| a.to_string()).collect(),
    };
    if addrs.is_empty() {
        bail!("Aucune console n'attend d'appairage sur ce réseau. Vérifiez que le code est affiché sur la console de l'établissement, ou indiquez l'adresse de son relais.");
    }
    let (secret, pubkey) = new_key();
    let request = PairRequest { pubkey, name: teacher.into(), version: version.into() };
    let mut last = None;
    for addr in addrs {
        match handshake::pair(&addr, &code, &request).await {
            Ok(grant) => return Ok((grant, secret, addr)),
            Err(e) => {
                log::info!("appairage par {addr} : {e:#}");
                last = Some(match e.downcast::<Refused>() {
                    Ok(r) if r.0.contains("incorrect") => anyhow!("Code d'appairage incorrect ou expiré."),
                    Ok(r) => anyhow!("Appairage refusé : {}", r.0),
                    Err(e) => anyhow!("Relais {addr} injoignable : {e:#}"),
                });
            }
        }
    }
    Err(last.unwrap_or_else(|| anyhow!("Appairage impossible.")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_gets_the_relay_port() {
        assert_eq!(with_port(" 192.168.1.20 "), format!("192.168.1.20:{RELAY_PORT}"));
        assert_eq!(with_port("10.0.0.1:5000"), "10.0.0.1:5000");
        assert_eq!(with_port("relais.lycee.fr"), format!("relais.lycee.fr:{RELAY_PORT}"));
    }
}
