//! Authentification mutuelle à la connexion (IMPL.md, 6.1), après la
//! négociation TLS :
//! 1. le relais envoie sa version, son certificat et un défi ;
//! 2. le client vérifie le certificat du relais, puis renvoie sa version,
//!    son certificat, son propre défi et sa signature du défi du relais ;
//! 3. le relais vérifie le client et signe le défi du client ;
//! 4. le client vérifie cette signature.
//!
//! Chaque signature porte aussi sur une valeur exportée de la session TLS :
//! un intermédiaire qui ouvrirait deux sessions TLS ne pourrait pas faire
//! accepter une signature d'une session sur l'autre.
//!
//! Versions (SPEC.md, MAJ-6, MAJ-10) : un poste d'une version plus
//! ancienne du protocole, à partir de [`MIN_UPDATABLE_PROTOCOL`], est
//! accepté pour sa seule mise à jour, de même qu'une console jointe à
//! partir de [`MIN_UPDATABLE_CONSOLE_PROTOCOL`] ; un poste ou une console
//! plus récents que le relais sont refusés. Cet échange garde donc sa
//! forme d'une version à l'autre.
//!
//! Une nouvelle console, qui n'a pas encore de certificat, répond au défi
//! par une demande d'appairage (IMPL.md, 6.4) : le relais la remet à la
//! console qui attend un appairage ([`Incoming::Pairing`], [`pair`]).

use crate::tls::{self, EKM_LABEL};
use crate::{recv_json, send_json, ClientWs, Refused, ServerWs};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use surveo_identity::pairing::{Exchange, PairGrant, PairRequest};
use surveo_identity::{new_nonce, verify_hex, Credential, Identity, Role, Trust, Verified};
use surveo_protocol::{AgentInfo, ConsoleInfo, PairStep, MIN_UPDATABLE_CONSOLE_PROTOCOL, MIN_UPDATABLE_PROTOCOL, PROTOCOL_VERSION};
use tokio::net::TcpStream;

/// Délai d'établissement d'une connexion TCP.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// Délai de l'authentification, TLS compris.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "t", rename_all = "snake_case")]
enum Handshake {
    Hello { v: u16, credential: Credential, nonce: String },
    Auth {
        v: u16,
        credential: Credential,
        nonce: String,
        sig: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        info: Option<AgentInfo>,
        /// Version d'une console (MAJ-9), depuis le protocole 10.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        console: Option<ConsoleInfo>,
    },
    AuthOk { sig: String },
    Denied { reason: String },
    /// Nouvelle console : demande d'appairage, à la place de `Auth`.
    Pair { v: u16, spake: String },
    /// Étapes suivantes de l'appairage, dans les deux sens.
    Pairing { step: PairStep },
}

/// Délai d'un appairage complet, une fois la connexion établie.
pub const PAIRING_TIMEOUT: Duration = Duration::from_secs(30);

fn auth_message(side: &str, ekm: &[u8], first: &str, second: &str) -> Vec<u8> {
    let mut m = format!("surveo-auth-v1|{side}|").into_bytes();
    m.extend_from_slice(ekm);
    m.extend_from_slice(format!("|{first}|{second}").as_bytes());
    m
}

/// Connexion d'un client au relais `addr`, avec authentification mutuelle.
/// Un agent joint sa description ([`AgentInfo`]).
pub async fn connect(addr: &str, me: &Identity, trust: &Trust, info: Option<&AgentInfo>) -> Result<(ClientWs, Verified)> {
    connect_as(addr, me, trust, info, PROTOCOL_VERSION).await
}

/// [`connect`] en se présentant avec la version `protocol` du protocole
/// (essais).
pub async fn connect_as(addr: &str, me: &Identity, trust: &Trust, info: Option<&AgentInfo>, protocol: u16) -> Result<(ClientWs, Verified)> {
    let (ws, relay, _) = connect_full(addr, me, trust, info, None, protocol).await?;
    Ok((ws, relay))
}

/// Connexion d'une console jointe, qui dit sa version (MAJ-9). Rend aussi
/// la version du protocole du relais : plus récente, la console n'est
/// admise que pour sa mise à jour (MAJ-10).
pub async fn connect_console(addr: &str, me: &Identity, trust: &Trust, console: &ConsoleInfo) -> Result<(ClientWs, Verified, u16)> {
    connect_console_as(addr, me, trust, console, PROTOCOL_VERSION).await
}

/// [`connect_console`] en se présentant avec la version `protocol` du
/// protocole (essais).
pub async fn connect_console_as(addr: &str, me: &Identity, trust: &Trust, console: &ConsoleInfo, protocol: u16) -> Result<(ClientWs, Verified, u16)> {
    connect_full(addr, me, trust, None, Some(console), protocol).await
}

async fn connect_full(addr: &str, me: &Identity, trust: &Trust, info: Option<&AgentInfo>, console: Option<&ConsoleInfo>, protocol: u16) -> Result<(ClientWs, Verified, u16)> {
    tokio::time::timeout(HANDSHAKE_TIMEOUT, connect_inner(addr, me, trust, info, console, protocol))
        .await
        .map_err(|_| anyhow!("pas de réponse du relais {addr}"))?
}

async fn connect_inner(addr: &str, me: &Identity, trust: &Trust, info: Option<&AgentInfo>, console: Option<&ConsoleInfo>, protocol: u16) -> Result<(ClientWs, Verified, u16)> {
    let tcp = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr))
        .await
        .map_err(|_| anyhow!("relais {addr} injoignable"))?
        .with_context(|| format!("connexion à {addr}"))?;
    tcp.set_nodelay(true)?;
    let tls_stream = tls::client_connector()?.connect(tls::server_name(), tcp).await?;
    let ekm: [u8; 32] = tls_stream.get_ref().1.export_keying_material([0u8; 32], EKM_LABEL, None)?;
    let (mut ws, _) = tokio_tungstenite::client_async("ws://surveo-relay/", tls_stream).await?;

    let (relay_cred, relay_nonce, relay_v) = match recv_json(&mut ws).await? {
        Handshake::Hello { v, credential, nonce } => {
            // Un poste se présente quel que soit le relais : un relais plus
            // récent le mettra à jour, un plus ancien le refusera et le
            // signalera à sa console. Une console jointe se présente à un
            // relais plus récent, qui la mettra à jour (MAJ-10).
            if v < protocol && console.is_some() {
                bail!(Refused(format!(
                    "la console qui porte le relais est d'une version plus ancienne (protocole {v}, cette console {protocol}) : installer sur la console qui porte le relais la même version que celle-ci"
                )));
            }
            if v != protocol && info.is_none() && !(v > protocol && console.is_some()) {
                bail!(Refused(format!("relais d'une autre version du protocole ({v}, attendu {protocol})")));
            }
            (credential, nonce, v)
        }
        Handshake::Denied { reason } => bail!(Refused(reason)),
        other => bail!("le relais n'a pas ouvert l'authentification ({other:?})"),
    };
    let relay = relay_cred.verify(trust).map_err(|e| Refused(format!("relais non reconnu : {e}")))?;
    if relay.role != Role::Relay {
        bail!(Refused("le pair n'est pas un relais".into()));
    }

    let my_nonce = new_nonce();
    let sig = me.sign(&auth_message("client", &ekm, &relay_nonce, &my_nonce));
    let auth = Handshake::Auth {
        v: protocol,
        credential: me.credential.clone(),
        nonce: my_nonce.clone(),
        sig,
        info: info.cloned(),
        console: console.cloned(),
    };
    send_json(&mut ws, &auth).await?;

    match recv_json(&mut ws).await? {
        Handshake::AuthOk { sig } => {
            verify_hex(&relay.key, &auth_message("relay", &ekm, &my_nonce, &relay_nonce), &sig)
                .map_err(|_| Refused("signature du relais invalide".into()))?;
        }
        Handshake::Denied { reason } => bail!(Refused(reason)),
        other => bail!("réponse inattendue du relais : {other:?}"),
    }
    Ok((ws, relay, relay_v))
}

/// Versions admises par un relais de protocole `current` : la sienne, et
/// celles qu'il sait mettre à jour, à partir de `agents` pour un poste
/// (MAJ-6) et de `consoles` pour une console (MAJ-10).
fn admit(role: Role, v: u16, current: u16, agents: u16, consoles: u16) -> Result<()> {
    let console = role == Role::Console;
    if v > current && console {
        bail!("console d'une version plus récente que celle qui porte le relais (protocole {v}, relais {current}) : installer la même version sur la console qui porte le relais");
    }
    if v > current {
        bail!("poste d'une version plus récente que la console (protocole {v}, console {current}) : installer la même version sur la console");
    }
    if v < current && console && v < consoles {
        bail!("console d'une version incompatible (protocole {v}, attendu {current}) : installer sur cette console la même version que la console qui porte le relais");
    }
    if v < current && !console && !(role == Role::Agent && v >= agents) {
        bail!("version incompatible (protocole {v}, attendu {current}) : installer sur ce poste la même version que la console");
    }
    Ok(())
}

/// Ce que le relais admet en plus de l'authentification.
pub trait Gate: Sync {
    /// Un membre authentifié peut-il se connecter ? Une console retirée
    /// ne le peut plus (PAIR-5).
    fn admit(&self, peer: &Verified) -> Result<()>;
    /// Une console attend-elle un appairage (PAIR-1) ?
    fn pairing(&self) -> bool;
}

/// Ce qui se présente au relais.
pub enum Incoming {
    Member(Accepted),
    /// Une nouvelle console à appairer, avec son premier message.
    Pairing { ws: ServerWs, spake: String },
}

/// Un client authentifié par le relais.
pub struct Accepted {
    pub ws: ServerWs,
    pub peer: Verified,
    pub info: Option<AgentInfo>,
    /// Version d'une console (MAJ-9).
    pub console: Option<ConsoleInfo>,
    /// Version du protocole du client : plus ancienne que celle du relais
    /// pour un poste ou une console à mettre à jour.
    pub protocol: u16,
}

/// Côté relais : TLS, WebSocket et authentification d'un client. Un refus
/// est signalé au client avant de fermer, et rendu sous la forme d'une
/// erreur [`Refused`] portant le membre et son motif.
pub async fn accept(tcp: TcpStream, acceptor: &tokio_rustls::TlsAcceptor, me: &Identity, trust: &Trust, gate: &dyn Gate) -> Result<Incoming> {
    tokio::time::timeout(HANDSHAKE_TIMEOUT, accept_inner(tcp, acceptor, me, trust, gate))
        .await
        .map_err(|_| anyhow!("authentification trop longue"))?
}

async fn accept_inner(tcp: TcpStream, acceptor: &tokio_rustls::TlsAcceptor, me: &Identity, trust: &Trust, gate: &dyn Gate) -> Result<Incoming> {
    tcp.set_nodelay(true)?;
    let tls_stream = acceptor.accept(tcp).await?;
    let ekm: [u8; 32] = tls_stream.get_ref().1.export_keying_material([0u8; 32], EKM_LABEL, None)?;
    let mut ws = tokio_tungstenite::accept_async(tls_stream).await?;

    let my_nonce = new_nonce();
    send_json(&mut ws, &Handshake::Hello { v: PROTOCOL_VERSION, credential: me.credential.clone(), nonce: my_nonce.clone() })
        .await?;
    let (v, credential, nonce, sig, info, console) = match recv_json(&mut ws).await? {
        Handshake::Auth { v, credential, nonce, sig, info, console } => (v, credential, nonce, sig, info, console),
        Handshake::Pair { v, spake } => {
            let refusal = if v != PROTOCOL_VERSION {
                Some(format!("console d'une autre version (protocole {v}, relais {PROTOCOL_VERSION}) : installer la même version que la console de l'établissement"))
            } else if !gate.pairing() {
                Some("aucun appairage en cours sur ce relais".to_string())
            } else {
                None
            };
            if let Some(reason) = refusal {
                let _ = send_json(&mut ws, &Handshake::Denied { reason: reason.clone() }).await;
                let _ = ws.close(None).await;
                return Err(Refused(format!("appairage : {reason}")).into());
            }
            return Ok(Incoming::Pairing { ws, spake });
        }
        _ => bail!("le client n'a pas répondu au défi"),
    };
    let who = format!("{} ({})", credential.cert.member, credential.cert.etab);
    let checked = (|| {
        admit(credential.cert.role, v, PROTOCOL_VERSION, MIN_UPDATABLE_PROTOCOL, MIN_UPDATABLE_CONSOLE_PROTOCOL)?;
        let peer = credential.verify(trust)?;
        verify_hex(&peer.key, &auth_message("client", &ekm, &my_nonce, &nonce), &sig)
            .map_err(|_| anyhow!("signature du client invalide"))?;
        match peer.role {
            Role::Console => {}
            Role::Agent if info.is_some() => {}
            Role::Agent => bail!("poste sans description"),
            _ => bail!("rôle non admis comme client"),
        }
        gate.admit(&peer)?;
        Ok(peer)
    })();
    match checked {
        Ok(peer) => {
            let reply = me.sign(&auth_message("relay", &ekm, &nonce, &my_nonce));
            send_json(&mut ws, &Handshake::AuthOk { sig: reply }).await?;
            Ok(Incoming::Member(Accepted { ws, peer, info, console, protocol: v }))
        }
        Err(e) => {
            let _ = send_json(&mut ws, &Handshake::Denied { reason: e.to_string() }).await;
            let _ = ws.close(None).await;
            Err(Refused(format!("{who} : {e}")).into())
        }
    }
}

/// Côté relais : étape d'appairage lue dans une trame de la nouvelle
/// console ; rien si la trame n'en est pas une.
pub fn parse_pair_step(text: &str) -> Option<PairStep> {
    match serde_json::from_str(text).ok()? {
        Handshake::Pairing { step } => Some(step),
        _ => None,
    }
}

/// Côté relais : trame qui remet une étape d'appairage à la nouvelle
/// console.
pub fn pair_step_frame(step: &PairStep) -> String {
    serde_json::to_string(&Handshake::Pairing { step: step.clone() }).expect("sérialisation d'une étape d'appairage")
}

/// Côté nouvelle console : appairage avec ce code par le relais `addr`
/// (PAIR-2, PAIR-4). Rend ce que la console qui appaire a accordé, une
/// fois vérifié que le relais est bien celui de l'établissement accordé.
pub async fn pair(addr: &str, code: &str, request: &PairRequest) -> Result<PairGrant> {
    tokio::time::timeout(PAIRING_TIMEOUT, pair_inner(addr, code, request))
        .await
        .map_err(|_| anyhow!("pas de réponse du relais {addr}"))?
}

async fn pair_inner(addr: &str, code: &str, request: &PairRequest) -> Result<PairGrant> {
    let tcp = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr))
        .await
        .map_err(|_| anyhow!("relais {addr} injoignable"))?
        .with_context(|| format!("connexion à {addr}"))?;
    tcp.set_nodelay(true)?;
    let tls_stream = tls::client_connector()?.connect(tls::server_name(), tcp).await?;
    let (mut ws, _) = tokio_tungstenite::client_async("ws://surveo-relay/", tls_stream).await?;
    let relay_cred = match recv_json(&mut ws).await? {
        Handshake::Hello { v, credential, .. } if v == PROTOCOL_VERSION => credential,
        Handshake::Hello { v, .. } => bail!(Refused(format!("relais d'une autre version (protocole {v}, console {PROTOCOL_VERSION}) : installer la même version que la console de l'établissement"))),
        Handshake::Denied { reason } => bail!(Refused(reason)),
        other => bail!("le relais n'a pas ouvert l'authentification ({other:?})"),
    };
    let (exchange, spake) = Exchange::start(code)?;
    send_json(&mut ws, &Handshake::Pair { v: PROTOCOL_VERSION, spake }).await?;
    let PairStep::Reply { spake } = next_step(&mut ws).await? else { bail!("réponse d'appairage inattendue") };
    let sealer = exchange.finish(&spake)?;
    send_json(&mut ws, &Handshake::Pairing { step: PairStep::Request { sealed: sealer.seal_request(request) } }).await?;
    let PairStep::Grant { sealed } = next_step(&mut ws).await? else { bail!("réponse d'appairage inattendue") };
    let grant = sealer.open_grant(&sealed).map_err(|_| Refused("réponse d'appairage illisible".into()))?;
    let _ = ws.close(None).await;
    // Le relais auquel on a parlé est bien celui de l'établissement accordé.
    let relay = relay_cred.verify(&Trust::new(grant.etab.clone())?).map_err(|e| Refused(format!("relais non reconnu : {e}")))?;
    if relay.role != Role::Relay {
        bail!(Refused("le pair n'est pas un relais".into()));
    }
    Ok(grant)
}

/// Étape d'appairage reçue par la nouvelle console ; un refus devient
/// une erreur [`Refused`].
async fn next_step(ws: &mut ClientWs) -> Result<PairStep> {
    match recv_json(ws).await? {
        Handshake::Pairing { step: PairStep::Failed { reason } } | Handshake::Denied { reason } => bail!(Refused(reason)),
        Handshake::Pairing { step } => Ok(step),
        other => bail!("réponse inattendue du relais : {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_stations_are_admitted_for_their_update_only() {
        // Relais de protocole 7, qui sait mettre à jour à partir du 5.
        assert!(admit(Role::Agent, 7, 7, 5, 6).is_ok());
        assert!(admit(Role::Agent, 5, 7, 5, 6).is_ok());
        assert!(admit(Role::Agent, 4, 7, 5, 6).unwrap_err().to_string().contains("installer sur ce poste"));
        assert!(admit(Role::Agent, 8, 7, 5, 6).unwrap_err().to_string().contains("plus récente que la console"));
    }

    #[test]
    fn older_consoles_are_admitted_for_their_update_only() {
        // Relais de protocole 12, qui sait mettre à jour une console à partir du 10.
        assert!(admit(Role::Console, 12, 12, 5, 10).is_ok());
        assert!(admit(Role::Console, 10, 12, 5, 10).is_ok());
        assert!(admit(Role::Console, 9, 12, 5, 10).unwrap_err().to_string().contains("installer sur cette console"));
        let newer = admit(Role::Console, 13, 12, 5, 10).unwrap_err().to_string();
        assert!(newer.contains("installer la même version sur la console qui porte le relais"), "{newer}");
    }
}
