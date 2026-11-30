//! Moteur du relais (SPEC.md, chap. 7 ; IMPL.md, « Architecture »).
//!
//! Le même moteur sert aux trois emplacements du relais (RELAIS-1,
//! RELAIS-2) ; dans la console, celle-ci s'y attache directement
//! ([`Relay::attach_console`]) au lieu de passer par le réseau.
//!
//! Le relais est mince : il authentifie (CONF-3), route entre membres de
//! son établissement (CONF-4) et ne garde rien de durable. Ses files sont
//! bornées : pour les miniatures et les images d'une diffusion, seule la
//! plus récente de chaque source attend d'être remise à un destinataire
//! lent ; les morceaux de fichier passent par la file des messages de
//! contrôle, dans l'ordre, et le destinataire, qui les tire un par un,
//! redemande celui qui se perd (IMPL.md, 3.1). Une image de diffusion
//! arrive de la console une seule fois, avec la liste des postes visés
//! (IMPL.md, 4.1).
//!
//! Chaque commande remise à un poste porte les rôles de la console
//! émettrice, lus dans son certificat (CONF-3). Un poste d'une version
//! plus ancienne du protocole ne reçoit que sa mise à jour (MAJ-6).
//!
//! Appairage (IMPL.md, 6.4) : une console du rôle établissement ouvre
//! l'appairage ; le relais répond alors aux recherches d'une nouvelle
//! console et remet chaque étape de l'échange à la console qui attend,
//! sans rien y lire. Les consoles retirées (PAIR-5) sont déconnectées et
//! refusées, d'après la liste signée la plus récente qu'il ait reçue.
//!
//! Configuration de l'établissement (IMPL.md, 7.6) : il garde la plus
//! récente, signée par l'établissement, et la remet à chaque console qui
//! arrive ; il remet les demandes de modification des autres consoles à la
//! console qui l'embarque, qui tient la configuration (RECONF-7).
//!
//! Plusieurs consoles sur une séance (IMPL.md, 6.5) : il remet les
//! messages d'une console à une autre, ou à toutes les autres, sans les
//! lire, avec le nom et les rôles de l'émettrice.
//!
//! Alertes du module de harcèlement et de détresse (IMPL.md, 5.3) : il ne
//! les remet qu'aux consoles qu'elles nomment, et non à toutes.
//!
//! Mise à jour des consoles (IMPL.md, 7.7) : il remet la version et ses
//! morceaux de la console qui l'embarque à une console jointe, et les
//! demandes de celle-ci à la première. Une console jointe d'une version
//! plus ancienne du protocole ne reçoit que sa mise à jour (MAJ-10).

use anyhow::{bail, Result};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use surveo_identity::{Identity, Revocations, Role, SignedConfig, Trust, Verified};
use surveo_net::{discovery, handshake, Refused, ServerWs, WsMessage};
use surveo_protocol::*;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, Notify};
use tokio_util::sync::CancellationToken;

/// Intervalle des ping du relais vers chaque client.
pub const PING_INTERVAL: Duration = Duration::from_secs(10);
/// Un client dont rien n'est reçu pendant ce délai est tenu pour parti.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Profondeur de la file de messages de contrôle de chaque client.
const CONTROL_QUEUE: usize = 256;
/// Motif d'une demande de modification sans console pour la recevoir.
const NO_HOLDER: &str = "La console qui tient la configuration de l'établissement n'est pas connectée.";

/// Trame remise à une console embarquée.
#[derive(Debug, Clone)]
pub enum Frame {
    Text(String),
    Binary(Bytes),
}

pub struct RelayConfig {
    pub identity: Identity,
    pub trust: Trust,
    /// Port TCP souhaité ; un port libre est pris s'il est occupé.
    pub port: u16,
    /// Port UDP sur lequel répondre aux recherches des postes du réseau
    /// local ([`DISCOVERY_PORT`]) ; aucun : pas de réponse.
    pub discovery: Option<u16>,
    /// Consoles retirées connues au démarrage (PAIR-5).
    pub revocations: Option<Revocations>,
}

/// Relais en fonctionnement.
#[derive(Clone)]
pub struct Relay {
    inner: Arc<Inner>,
    port: u16,
    discovery_error: Option<String>,
}

struct Inner {
    me: Identity,
    trust: Trust,
    peers: Mutex<Peers>,
    next_conn: AtomicU64,
    revoked: Mutex<Option<Revocations>>,
    /// Console qui attend un appairage (PAIR-1).
    pairing: Mutex<Option<MemberId>>,
    /// Vrai pendant un appairage : le relais répond alors aux recherches
    /// d'une nouvelle console.
    pairing_open: Arc<AtomicBool>,
    /// Configuration de l'établissement la plus récente (RECONF-6).
    config: Mutex<Option<SignedConfig>>,
    /// Console qui embarque le relais : elle tient la configuration.
    host: Mutex<Option<MemberId>>,
}

#[derive(Default)]
struct Peers {
    agents: HashMap<MemberId, AgentPeer>,
    consoles: HashMap<MemberId, Peer>,
    /// Connexions d'appairage en cours, et leur file vers la nouvelle
    /// console.
    pairings: HashMap<u64, mpsc::Sender<PairStep>>,
}

struct AgentPeer {
    presence: AgentPresence,
    peer: Peer,
    /// Dernier état annoncé par le poste, remis à une console qui arrive
    /// après lui (RELAIS-7).
    status: Option<String>,
}

/// Une connexion vue du relais.
struct Peer {
    conn: u64,
    out: Outbox,
    /// Rôles d'une console, d'après son certificat (ROLE-1).
    rights: Vec<Right>,
    /// Nom d'une console, d'après son certificat (PAIR-11).
    name: String,
    /// Version d'une console (MAJ-12).
    info: ConsoleInfo,
    /// Version du protocole du client.
    protocol: u16,
}

impl Peer {
    /// Console d'une version plus ancienne du protocole : elle n'est là que
    /// pour sa mise à jour (MAJ-10).
    fn outdated(&self) -> bool {
        self.protocol < PROTOCOL_VERSION
    }

    /// Message de contrôle vers cette console ; une console plus ancienne
    /// ne reçoit que sa mise à jour, qu'elle seule comprend encore.
    fn send(&self, m: &ToConsole, text: &str) -> bool {
        if self.outdated() && !matches!(m, ToConsole::Update { .. }) {
            return true;
        }
        self.out.control.try_send(Frame::Text(text.to_string())).is_ok()
    }
}

/// Un poste d'une version plus ancienne ne reçoit que sa mise à jour :
/// il ne comprendrait pas le reste, et ne doit rejoindre aucune séance
/// (MAJ-6).
fn deliverable(presence: &AgentPresence, cmd: &Command) -> bool {
    !presence.outdated() || matches!(cmd, Command::Update { .. })
}

/// Ce qui attend d'être envoyé à un client.
#[derive(Clone)]
struct Outbox {
    control: mpsc::Sender<Frame>,
    latest: Arc<LatestSlot>,
    closed: CancellationToken,
}

/// Dernière trame de chaque nature et de chaque source (miniature d'un
/// poste, image d'une diffusion), en attente de remise.
#[derive(Default)]
struct LatestSlot {
    latest: Mutex<HashMap<(u8, MemberId), Bytes>>,
    ready: Notify,
}

impl LatestSlot {
    fn put(&self, kind: BinKind, source: &str, frame: Bytes) {
        self.latest.lock().unwrap().insert((kind as u8, source.to_string()), frame);
        self.ready.notify_one();
    }

    fn take(&self) -> Vec<Bytes> {
        self.latest.lock().unwrap().drain().map(|(_, f)| f).collect()
    }
}

fn new_outbox() -> (Outbox, mpsc::Receiver<Frame>) {
    let (control, rx) = mpsc::channel(CONTROL_QUEUE);
    (Outbox { control, latest: Arc::default(), closed: CancellationToken::new() }, rx)
}

impl Relay {
    /// Démarre le relais : écoute TCP, authentification, réponse aux
    /// recherches du réseau local.
    pub async fn start(cfg: RelayConfig) -> Result<Relay> {
        let listener = match TcpListener::bind(("0.0.0.0", cfg.port)).await {
            Ok(l) => l,
            Err(e) if cfg.port != 0 => {
                log::warn!("port {} indisponible ({e}) : port libre choisi", cfg.port);
                TcpListener::bind(("0.0.0.0", 0)).await?
            }
            Err(e) => return Err(e.into()),
        };
        let port = listener.local_addr()?.port();
        let inner = Arc::new(Inner {
            me: cfg.identity,
            trust: cfg.trust,
            peers: Mutex::default(),
            next_conn: AtomicU64::new(1),
            revoked: Mutex::new(cfg.revocations),
            pairing: Mutex::new(None),
            pairing_open: Arc::new(AtomicBool::new(false)),
            config: Mutex::new(None),
            host: Mutex::new(None),
        });
        let discovery_error = if let Some(udp) = cfg.discovery {
            match discovery::respond(inner.trust.etab_id().to_string(), port, udp, inner.pairing_open.clone()).await {
                Ok(_) => None,
                Err(e) => {
                    log::warn!("recherche locale indisponible : {e:#}");
                    Some(format!("{e:#}"))
                }
            }
        } else {
            None
        };
        let acceptor = surveo_net::tls::server_acceptor()?;
        let st = inner.clone();
        tokio::spawn(async move {
            loop {
                let Ok((tcp, addr)) = listener.accept().await else { continue };
                let (st, acceptor) = (st.clone(), acceptor.clone());
                tokio::spawn(async move {
                    match handshake::accept(tcp, &acceptor, &st.me, &st.trust, st.as_ref()).await {
                        Ok(handshake::Incoming::Member(a)) => st.serve(a).await,
                        Ok(handshake::Incoming::Pairing { ws, spake }) => st.serve_pairing(ws, spake).await,
                        Err(e) => {
                            if let Some(r) = e.downcast_ref::<Refused>() {
                                log::warn!("connexion de {addr} refusée : {}", r.0);
                                st.to_consoles(&ToConsole::Refused { peer: addr.ip().to_string(), reason: r.0.clone() });
                            } else {
                                log::debug!("connexion de {addr} interrompue : {e:#}");
                            }
                        }
                    }
                });
            }
        });
        log::info!("relais « {} » à l'écoute sur le port {port}", inner.me.member());
        Ok(Relay { inner, port, discovery_error })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Motif pour lequel le relais ne répond pas aux recherches locales.
    pub fn discovery_error(&self) -> Option<&str> {
        self.discovery_error.as_deref()
    }

    pub fn agent_count(&self) -> usize {
        self.inner.peers.lock().unwrap().agents.len()
    }

    /// Attache une console embarquée (RELAIS-1, relais dans la classe),
    /// avec son nom, ses rôles et sa version. Elle reçoit les mêmes trames
    /// qu'une console distante, les demandes de modification de la
    /// configuration des autres consoles (RECONF-7), et les demandes des
    /// consoles qu'elle met à jour (MAJ-9).
    pub fn attach_console(&self, member: &str, name: &str, rights: &[Right], info: &ConsoleInfo) -> LocalConsole {
        *self.inner.host.lock().unwrap() = Some(member.to_string());
        let (out, rx) = new_outbox();
        let conn = self.inner.register_console(member, name, rights.to_vec(), out.clone(), info.clone(), PROTOCOL_VERSION);
        let (tx, frames) = mpsc::channel(CONTROL_QUEUE);
        let st = self.inner.clone();
        let member = member.to_string();
        let sender = LocalSender { inner: self.inner.clone(), member: member.clone() };
        tokio::spawn(async move {
            pump(rx, out, Dest::Local(tx)).await;
            st.unregister_console(&member, conn);
        });
        LocalConsole { sender, frames }
    }
}

/// Console embarquée, attachée au relais sans passer par le réseau.
pub struct LocalConsole {
    pub sender: LocalSender,
    pub frames: mpsc::Receiver<Frame>,
}

/// Envoi d'une console embarquée vers les postes.
#[derive(Clone)]
pub struct LocalSender {
    inner: Arc<Inner>,
    member: MemberId,
}

impl LocalSender {
    pub fn send(&self, m: &FromConsole) {
        self.inner.from_console(&self.member, m);
    }

    /// Trame binaire vers un poste, codée par [`encode_console_frame`]
    /// avec le poste destinataire, ou vers plusieurs postes, codée par
    /// [`encode_fanout_frame`] (images d'une diffusion). Un morceau de
    /// fichier peut aussi aller à une console jointe (MAJ-9).
    pub fn send_binary(&self, frame: &[u8]) {
        self.inner.from_console_binary(&self.member, frame);
    }
}

impl handshake::Gate for Inner {
    fn admit(&self, peer: &Verified) -> Result<()> {
        if peer.role == Role::Console && self.revoked.lock().unwrap().as_ref().is_some_and(|r| r.contains(&peer.member)) {
            bail!("console retirée de l'établissement");
        }
        Ok(())
    }

    fn pairing(&self) -> bool {
        self.pairing.lock().unwrap().is_some()
    }
}

impl Inner {
    /// Connexion d'une nouvelle console à appairer : chaque étape va à la
    /// console qui attend l'appairage, et sa réponse revient ici, jusqu'à
    /// la dernière (IMPL.md, 6.4).
    async fn serve_pairing(self: Arc<Self>, ws: ServerWs, spake: String) {
        let conn = self.next_conn.fetch_add(1, Ordering::Relaxed);
        let (tx, mut rx) = mpsc::channel(4);
        let Some(owner) = self.pairing.lock().unwrap().clone() else { return };
        self.peers.lock().unwrap().pairings.insert(conn, tx);
        log::info!("appairage d'une nouvelle console (connexion {conn})");
        self.to_console(&owner, &ToConsole::Pair { conn, step: PairStep::Start { spake } });
        let (mut sink, mut stream) = ws.split();
        let deadline = tokio::time::Instant::now() + handshake::PAIRING_TIMEOUT;
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => break,
                step = rx.recv() => {
                    let Some(step) = step else { break };
                    if sink.send(WsMessage::Text(handshake::pair_step_frame(&step).into())).await.is_err() || step.last() {
                        break;
                    }
                }
                m = stream.next() => {
                    let Some(Ok(WsMessage::Text(t))) = m else {
                        if matches!(m, Some(Ok(WsMessage::Ping(_) | WsMessage::Pong(_)))) { continue }
                        break;
                    };
                    let (Some(step), Some(owner)) = (handshake::parse_pair_step(t.as_str()), self.pairing.lock().unwrap().clone()) else { break };
                    self.to_console(&owner, &ToConsole::Pair { conn, step });
                }
            }
        }
        self.peers.lock().unwrap().pairings.remove(&conn);
        let _ = sink.close().await;
    }

    async fn serve(self: Arc<Self>, a: handshake::Accepted) {
        let (sink, mut stream) = a.ws.split();
        let (out, rx) = new_outbox();
        let member = a.peer.member.clone();
        let role = a.peer.role;
        let conn = match role {
            Role::Agent => {
                let presence = AgentPresence { member: member.clone(), room: a.peer.room.clone(), info: a.info.expect("poste décrit"), protocol: a.protocol };
                self.register_agent(presence, out.clone())
            }
            _ => self.register_console(&member, &a.peer.name, a.peer.rights.clone(), out.clone(), a.console.clone().unwrap_or_default(), a.protocol),
        };
        let closed = out.closed.clone();
        let writer = tokio::spawn(pump(rx, out, Dest::Ws(sink)));

        loop {
            let next = tokio::select! {
                _ = closed.cancelled() => break,
                n = tokio::time::timeout(IDLE_TIMEOUT, stream.next()) => n,
            };
            let msg = match next {
                Ok(Some(Ok(m))) => m,
                Ok(_) => break,
                Err(_) => {
                    log::info!("{member} : plus de nouvelles depuis {} s, connexion close", IDLE_TIMEOUT.as_secs());
                    break;
                }
            };
            match (role, msg) {
                (Role::Agent, WsMessage::Binary(b)) => self.from_agent_binary(&member, &b),
                (Role::Agent, WsMessage::Text(t)) => match serde_json::from_str::<AgentMsg>(t.as_str()) {
                    // Une alerte ne va qu'aux consoles qu'elle nomme : la
                    // responsable de la séance et les consoles désignées
                    // (SPEC.md, SENS-14).
                    Ok(AgentMsg::Alert { to, alert }) => {
                        let msg = ToConsole::FromAgent { from: member.clone(), msg: AgentMsg::Alert { to: to.clone(), alert } };
                        for c in &to {
                            self.to_console(c, &msg);
                        }
                    }
                    Ok(m) => {
                        let msg = ToConsole::FromAgent { from: member.clone(), msg: m };
                        if matches!(msg, ToConsole::FromAgent { msg: AgentMsg::Status { .. }, .. }) {
                            let text = serde_json::to_string(&msg).unwrap();
                            if let Some(a) = self.peers.lock().unwrap().agents.get_mut(&member).filter(|a| a.peer.conn == conn) {
                                a.status = Some(text);
                            }
                        }
                        self.to_consoles(&msg)
                    }
                    Err(e) => log::debug!("{member} : message illisible ({e})"),
                },
                // Une console plus ancienne n'est là que pour sa mise à jour
                // (MAJ-10) : le reste de ce qu'elle dit est ignoré.
                (Role::Console, WsMessage::Text(t)) => match serde_json::from_str::<FromConsole>(t.as_str()) {
                    Ok(m) if a.protocol < PROTOCOL_VERSION && !matches!(m, FromConsole::Update { .. }) => {}
                    Ok(m) => self.from_console(&member, &m),
                    Err(e) => log::debug!("{member} : message illisible ({e})"),
                },
                (Role::Console, WsMessage::Binary(_)) if a.protocol < PROTOCOL_VERSION => {}
                (Role::Console, WsMessage::Binary(b)) => self.from_console_binary(&member, &b),
                (_, WsMessage::Close(_)) => break,
                _ => {}
            }
        }
        closed.cancel();
        let _ = writer.await;
        match role {
            Role::Agent => self.unregister_agent(&member, conn),
            _ => self.unregister_console(&member, conn),
        }
    }

    fn register_agent(&self, presence: AgentPresence, out: Outbox) -> u64 {
        let conn = self.next_conn.fetch_add(1, Ordering::Relaxed);
        let member = presence.member.clone();
        let notice = ToConsole::Online { agent: presence.clone() };
        let peer = Peer { conn, out, rights: vec![], name: String::new(), info: ConsoleInfo::default(), protocol: presence.protocol };
        let old = self.peers.lock().unwrap().agents.insert(member.clone(), AgentPeer { presence, peer, status: None });
        // Un poste qui se reconnecte remplace son ancienne connexion.
        if let Some(old) = old {
            old.peer.out.closed.cancel();
        }
        log::info!("poste {member} connecté");
        self.to_consoles(&notice);
        conn
    }

    fn unregister_agent(&self, member: &str, conn: u64) {
        let removed = {
            let mut p = self.peers.lock().unwrap();
            if p.agents.get(member).is_some_and(|a| a.peer.conn == conn) {
                p.agents.remove(member);
                true
            } else {
                false
            }
        };
        if removed {
            log::info!("poste {member} déconnecté");
            self.to_consoles(&ToConsole::Offline { member: member.to_string() });
        }
    }

    fn register_console(&self, member: &str, name: &str, rights: Vec<Right>, out: Outbox, info: ConsoleInfo, protocol: u16) -> u64 {
        let conn = self.next_conn.fetch_add(1, Ordering::Relaxed);
        let peer = Peer { conn, out: out.clone(), rights, name: name.into(), info, protocol };
        {
            let mut p = self.peers.lock().unwrap();
            if peer.outdated() {
                log::info!("console {member} ({name}) d'une version plus ancienne (protocole {protocol}) : pour sa mise à jour");
                if let Some(old) = p.consoles.insert(member.to_string(), peer) {
                    old.out.closed.cancel();
                }
                drop(p);
                self.consoles_changed();
                return conn;
            }
            let roster = ToConsole::Roster { agents: p.agents.values().map(|a| a.presence.clone()).collect() };
            let _ = out.control.try_send(Frame::Text(serde_json::to_string(&roster).unwrap()));
            for status in p.agents.values().filter_map(|a| a.status.clone()) {
                let _ = out.control.try_send(Frame::Text(status));
            }
            if let Some(r) = self.revoked.lock().unwrap().as_ref() {
                let revoked = ToConsole::Revoked { revocations: serde_json::to_string(r).unwrap() };
                let _ = out.control.try_send(Frame::Text(serde_json::to_string(&revoked).unwrap()));
            }
            if let Some(c) = self.config.lock().unwrap().as_ref() {
                let config = ToConsole::Config { config: serde_json::to_string(c).unwrap() };
                let _ = out.control.try_send(Frame::Text(serde_json::to_string(&config).unwrap()));
            }
            if let Some(old) = p.consoles.insert(member.to_string(), peer) {
                old.out.closed.cancel();
            }
        }
        log::info!("console {member} ({name}) connectée");
        self.consoles_changed();
        conn
    }

    fn unregister_console(&self, member: &str, conn: u64) {
        let removed = {
            let mut p = self.peers.lock().unwrap();
            let mine = p.consoles.get(member).is_some_and(|c| c.conn == conn);
            if mine {
                p.consoles.remove(member);
            }
            mine
        };
        if removed {
            let mut pairing = self.pairing.lock().unwrap();
            if pairing.as_deref() == Some(member) {
                *pairing = None;
                self.pairing_open.store(false, Ordering::Relaxed);
            }
            drop(pairing);
            self.consoles_changed();
        }
    }

    /// Dit aux consoles lesquelles sont connectées (PAIR-11).
    fn consoles_changed(&self) {
        let mut consoles: Vec<ConsolePresence> = {
            let p = self.peers.lock().unwrap();
            p.consoles
                .iter()
                .map(|(m, c)| ConsolePresence {
                    member: m.clone(),
                    name: c.name.clone(),
                    rights: c.rights.clone(),
                    version: c.info.version.clone(),
                    platform: c.info.platform.clone(),
                    protocol: c.protocol,
                })
                .collect()
        };
        consoles.sort_by(|a, b| a.member.cmp(&b.member));
        self.to_consoles(&ToConsole::Consoles { consoles });
    }

    fn to_console(&self, member: &str, m: &ToConsole) {
        if let Some(c) = self.peers.lock().unwrap().consoles.get(member) {
            if !c.send(m, &serde_json::to_string(m).unwrap()) {
                log::warn!("console {member} saturée : message perdu");
            }
        }
    }

    fn to_consoles(&self, m: &ToConsole) {
        let text = serde_json::to_string(m).unwrap();
        for (member, c) in self.peers.lock().unwrap().consoles.iter() {
            if !c.send(m, &text) {
                log::warn!("console {member} saturée : message perdu");
            }
        }
    }

    fn from_console(&self, console: &str, m: &FromConsole) {
        match m {
            FromConsole::Send { id, to, cmd } => self.command(console, *id, to, cmd),
            FromConsole::PairWindow { open } => {
                let allowed = self.peers.lock().unwrap().consoles.get(console).is_some_and(|c| c.rights.contains(&Right::Establishment));
                let mut pairing = self.pairing.lock().unwrap();
                if *open && allowed {
                    *pairing = Some(console.to_string());
                } else if pairing.as_deref() == Some(console) {
                    *pairing = None;
                }
                self.pairing_open.store(pairing.is_some(), Ordering::Relaxed);
            }
            FromConsole::Pair { conn, step } => {
                if self.pairing.lock().unwrap().as_deref() != Some(console) {
                    return;
                }
                if let Some(tx) = self.peers.lock().unwrap().pairings.get(conn) {
                    let _ = tx.try_send(step.clone());
                }
            }
            FromConsole::Revoke { revocations } => self.revoke(revocations),
            FromConsole::Config { config } => self.config(config),
            FromConsole::Edit { id, edit } => {
                let host = self.host.lock().unwrap().clone().filter(|h| h != console);
                let forward = {
                    let p = self.peers.lock().unwrap();
                    let sender = p.consoles.get(console);
                    host.filter(|h| p.consoles.contains_key(h)).zip(sender.map(|c| (c.name.clone(), c.rights.clone())))
                };
                match forward {
                    Some((h, (name, rights))) => self.to_console(&h, &ToConsole::Edit { from: console.to_string(), name, rights, id: *id, edit: edit.clone() }),
                    None => self.to_console(console, &ToConsole::Edited { id: *id, error: Some(NO_HOLDER.into()) }),
                }
            }
            FromConsole::Edited { to, id, error } => {
                if self.host.lock().unwrap().as_deref() == Some(console) {
                    self.to_console(to, &ToConsole::Edited { id: *id, error: error.clone() });
                }
            }
            FromConsole::Peer { to, msg } => self.peer(console, to.as_deref(), msg),
            FromConsole::Update { to, msg } => {
                // De la console qui porte le relais vers une console jointe,
                // ou d'une console jointe vers elle (MAJ-9).
                let host = self.host.lock().unwrap().clone();
                let from_host = host.as_deref() == Some(console);
                let m = ToConsole::Update { from: console.to_string(), msg: msg.clone() };
                match (to, host) {
                    (Some(to), _) if from_host && to != console => self.to_console(to, &m),
                    (None, Some(h)) if !from_host => self.to_console(&h, &m),
                    _ => {}
                }
            }
        }
    }

    /// Message d'une console à une autre, ou à toutes les autres, à propos
    /// d'une séance (MULTI-1) : remis sans être lu, avec le nom et les
    /// rôles de l'émettrice, lus dans son certificat.
    fn peer(&self, console: &str, to: Option<&str>, msg: &PeerMsg) {
        let p = self.peers.lock().unwrap();
        let Some(sender) = p.consoles.get(console) else { return };
        let m = ToConsole::Peer { from: console.to_string(), name: sender.name.clone(), rights: sender.rights.clone(), msg: msg.clone() };
        let text = serde_json::to_string(&m).unwrap();
        for (member, c) in p.consoles.iter().filter(|(m, _)| m.as_str() != console && to.is_none_or(|t| t == m.as_str())) {
            if !c.send(&m, &text) {
                log::warn!("console {member} saturée : message perdu");
            }
        }
    }

    /// Nouvelle configuration de l'établissement : vérifiée, gardée si elle
    /// est plus récente, remise à toutes les consoles (RECONF-6).
    fn config(&self, text: &str) {
        let c = match serde_json::from_str::<SignedConfig>(text).map_err(anyhow::Error::from).and_then(|c| c.verify(&self.trust).map(|_| c)) {
            Ok(c) => c,
            Err(e) => {
                log::warn!("configuration écartée : {e:#}");
                return;
            }
        };
        {
            let mut cur = self.config.lock().unwrap();
            if cur.as_ref().is_some_and(|x| x.serial >= c.serial) {
                return;
            }
            *cur = Some(c);
        }
        self.to_consoles(&ToConsole::Config { config: text.to_string() });
    }

    /// Nouvelle liste des consoles retirées : vérifiée, gardée si elle est
    /// plus récente, appliquée aux consoles connectées (PAIR-5).
    fn revoke(&self, text: &str) {
        let r = match serde_json::from_str::<Revocations>(text).map_err(anyhow::Error::from).and_then(|r| r.verify(&self.trust).map(|_| r)) {
            Ok(r) => r,
            Err(e) => {
                log::warn!("liste de retraits écartée : {e:#}");
                return;
            }
        };
        {
            let mut cur = self.revoked.lock().unwrap();
            if cur.as_ref().is_some_and(|c| c.serial >= r.serial) {
                return;
            }
            *cur = Some(r.clone());
        }
        for m in &r.members {
            if let Some(c) = self.peers.lock().unwrap().consoles.get(m) {
                log::info!("console {m} retirée de l'établissement : déconnectée");
                c.out.closed.cancel();
            }
        }
        self.to_consoles(&ToConsole::Revoked { revocations: text.to_string() });
    }

    fn command(&self, console: &str, id: u64, to: &Target, cmd: &Command) {
        let peers = self.peers.lock().unwrap();
        let rights = peers.consoles.get(console).map(|c| c.rights.clone()).unwrap_or_default();
        let text = serde_json::to_string(&ToAgent::Command { from: console.to_string(), rights, id, cmd: cmd.clone() }).unwrap();
        let targets = peers.agents.values().filter(|a| deliverable(&a.presence, cmd)).filter(|a| match to {
            Target::All => true,
            Target::Room(r) => a.presence.room.as_ref() == Some(r),
            Target::Members(ms) => ms.contains(&a.presence.member),
        });
        for a in targets {
            if a.peer.out.control.try_send(Frame::Text(text.clone())).is_err() {
                log::warn!("poste {} saturé : commande perdue", a.presence.member);
            }
        }
    }

    fn from_agent_binary(&self, member: &str, frame: &[u8]) {
        let Some((kind, payload)) = decode_agent_frame(frame) else { return };
        let out = Bytes::from(encode_console_frame(kind, member, payload));
        for (console, c) in self.peers.lock().unwrap().consoles.iter().filter(|(_, c)| !c.outdated()) {
            match kind {
                BinKind::Thumbnail | BinKind::Cast => c.out.latest.put(kind, member, out.clone()),
                BinKind::Chunk => {
                    if c.out.control.try_send(Frame::Binary(out.clone())).is_err() {
                        log::warn!("console {console} saturée : morceau de fichier perdu");
                    }
                }
            }
        }
    }

    /// Morceau de fichier d'une console vers un poste, ou de la console qui
    /// porte le relais vers une console jointe (MAJ-9), ou image d'une
    /// diffusion vers plusieurs postes ; une console n'envoie pas de
    /// miniature.
    fn from_console_binary(&self, console: &str, frame: &[u8]) {
        if frame.first() == Some(&(BinKind::Cast as u8)) {
            let Some((BinKind::Cast, members, payload)) = decode_fanout_frame(frame) else { return };
            let out = Bytes::from(encode_agent_frame(BinKind::Cast, payload));
            let peers = self.peers.lock().unwrap();
            for m in members {
                if let Some(a) = peers.agents.get(m).filter(|a| !a.presence.outdated()) {
                    a.peer.out.latest.put(BinKind::Cast, "", out.clone());
                }
            }
            return;
        }
        let Some((BinKind::Chunk, member, payload)) = decode_console_frame(frame) else { return };
        let peers = self.peers.lock().unwrap();
        if let Some(c) = peers.consoles.get(member) {
            if self.host.lock().unwrap().as_deref() == Some(console) && member != console {
                let out = Bytes::from(encode_console_frame(BinKind::Chunk, console, payload));
                if c.out.control.try_send(Frame::Binary(out)).is_err() {
                    log::warn!("console {member} saturée : morceau de fichier perdu");
                }
            }
            return;
        }
        let Some(a) = peers.agents.get(member) else { return };
        let out = Bytes::from(encode_agent_frame(BinKind::Chunk, payload));
        if a.peer.out.control.try_send(Frame::Binary(out)).is_err() {
            log::warn!("poste {member} saturé : morceau de fichier perdu");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_station_receives_only_its_update() {
        let info = AgentInfo { label: "PC".into(), os: "test".into(), version: "0.4.0".into(), kind: PosteKind::Salle, mode: DeployMode::SansAdmin, platform: String::new() };
        let old = AgentPresence { member: "p".into(), room: None, info, protocol: PROTOCOL_VERSION - 1 };
        let file = FileOffer { id: "f".into(), name: "a".into(), size: 1, sha256: "x".into() };
        let update = Command::Update { update: UpdateOffer { manifest: "{}".into(), sig: "s".into(), file } };
        assert!(deliverable(&old, &update));
        assert!(!deliverable(&old, &Command::Screens { on: true }));
        let current = AgentPresence { protocol: PROTOCOL_VERSION, ..old };
        assert!(deliverable(&current, &Command::Screens { on: true }));
    }

    #[test]
    fn an_older_console_receives_only_its_update() {
        let (out, mut rx) = new_outbox();
        let old = Peer { conn: 1, out, rights: vec![], name: "Mme Martin".into(), info: ConsoleInfo::default(), protocol: PROTOCOL_VERSION - 1 };
        let file = FileOffer { id: "f".into(), name: "c".into(), size: 1, sha256: "x".into() };
        let update = ToConsole::Update { from: "console-1".into(), msg: ConsoleUpdate::Offer { update: UpdateOffer { manifest: "{}".into(), sig: "s".into(), file } } };
        let roster = ToConsole::Roster { agents: vec![] };
        for m in [&roster, &update] {
            assert!(old.send(m, &serde_json::to_string(m).unwrap()));
        }
        assert!(matches!(rx.try_recv(), Ok(Frame::Text(t)) if t.contains("offer")));
        assert!(rx.try_recv().is_err(), "rien d'autre");
    }
}

/// Où une connexion remet ses trames.
enum Dest {
    /// Console embarquée.
    Local(mpsc::Sender<Frame>),
    /// Client réseau.
    Ws(futures_util::stream::SplitSink<surveo_net::ServerWs, WsMessage>),
}

impl Dest {
    async fn deliver(&mut self, f: Frame) -> bool {
        match self {
            Dest::Local(tx) => tx.send(f).await.is_ok(),
            Dest::Ws(sink) => {
                let m = match f {
                    Frame::Text(t) => WsMessage::Text(t.into()),
                    Frame::Binary(b) => WsMessage::Binary(b),
                };
                sink.send(m).await.is_ok()
            }
        }
    }

    async fn ping(&mut self) -> bool {
        match self {
            Dest::Local(_) => true,
            Dest::Ws(sink) => sink.send(WsMessage::Ping(Bytes::new())).await.is_ok(),
        }
    }
}

/// Remet à un client ce qui l'attend : messages de contrôle d'abord, puis
/// les dernières miniatures et images de diffusion, et un ping régulier pour une connexion
/// réseau. S'arrête quand le client part ou que la remise échoue.
async fn pump(mut rx: mpsc::Receiver<Frame>, out: Outbox, mut dest: Dest) {
    let mut ticker = tokio::time::interval(PING_INTERVAL);
    ticker.tick().await;
    loop {
        let ok = tokio::select! {
            biased;
            _ = out.closed.cancelled() => break,
            f = rx.recv() => match f {
                Some(f) => dest.deliver(f).await,
                None => break,
            },
            _ = out.latest.ready.notified() => {
                let mut ok = true;
                for f in out.latest.take() {
                    ok = ok && dest.deliver(Frame::Binary(f)).await;
                }
                ok
            }
            _ = ticker.tick() => dest.ping().await,
        };
        if !ok {
            break;
        }
    }
    out.closed.cancel();
}
