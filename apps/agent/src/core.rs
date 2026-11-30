//! Cœur de l'agent : trouver le relais, rejoindre la séance, envoyer les
//! miniatures, revenir à l'état d'origine (SPEC.md, chap. 1).
//!
//! L'agent est autonome pendant une coupure : il garde la séance et ses
//! restrictions jusqu'à son heure de fin, marge comprise, et la quitte de
//! lui-même ensuite (RESTR-1, RESTR-2). Au démarrage, il est toujours hors
//! séance (RESTR-3, DEMAR-2) ; la console le relie à la séance ouverte de
//! sa salle dès qu'il se connecte (REJ-1), et lui renvoie ses restrictions
//! ([`crate::restrict`]), son TP, ses fichiers et le sondage
//! ([`crate::peda`]), sa conversation et la diffusion en cours
//! ([`crate::comm`]).
//!
//! Le poste n'exécute une commande que si la console émettrice détient le
//! rôle qu'elle demande (CONF-3) ; une mise à jour s'installe hors séance
//! ([`crate::update`], MAJ-4). Le module de détection de harcèlement et de
//! détresse, quand l'établissement l'active, analyse pendant les séances
//! ([`crate::vigil`]).

use crate::comm::{Comm, CommView};
use crate::games::{GameWatch, Observed};
use crate::peda::{PanelView, Peda};
use crate::restrict::{Restrictor, RestrictionsView};
use crate::setup;
use crate::update::{Ready, Updater};
use crate::vigil::{self, Vigil};
use anyhow::{anyhow, Result};
use futures_util::{SinkExt, StreamExt};
use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use surveo_identity::{Identity, Package, Trust, VerifyingKey};
use surveo_net::{discovery, handshake, ClientWs, Refused, WsMessage};
use surveo_platform::capture::{self, Capture, CaptureEvent, CaptureOptions};
use surveo_platform::proxy::{SystemProxy, UserProxy};
use surveo_protocol::*;
use tokio::sync::mpsc;
use tokio::time::Instant;

/// Sans nouvelles du relais pendant ce délai, la connexion est tenue pour
/// perdue (le relais envoie un ping toutes les 10 s).
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Durée d'écoute des réponses à une recherche du relais.
const SEARCH_WAIT: Duration = Duration::from_millis(1500);
const MAX_BACKOFF: Duration = Duration::from_secs(10);
/// Période des vérifications des restrictions : fin du mode examen,
/// applications interdites, réglage du proxy.
const CHECK_PERIOD: Duration = Duration::from_secs(2);
/// Note, sous Linux, le réglage d'accessibilité posé pendant l'analyse des
/// textes, à rétablir après un arrêt brutal (SENS-8).
pub const A11Y_MARKER: &str = "accessibilite-a-retablir";

/// Ce que l'indicateur de séance affiche (REJ-4).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SessionView {
    pub teacher: String,
    /// Autres consoles jointes à la séance (MULTI-9).
    pub with: Vec<String>,
    /// Heure de fin prévue, sur l'horloge du poste (ms depuis 1970).
    pub ends_at_ms: u64,
}

/// Affichage côté élève, fourni par l'application.
pub trait Ui: Send + Sync + 'static {
    /// Le poste entre dans une séance, en change l'heure de fin, ou la
    /// quitte (`None`).
    fn session(&self, s: Option<&SessionView>);
    /// Afficher un grand numéro pendant quelques secondes (SALLE-4).
    fn identify(&self, number: &str, seconds: u32);
    /// Restrictions en cours, énoncées par l'indicateur (MAIT-1, EXAM-1).
    fn restrictions(&self, r: &RestrictionsView);
    /// Recouvrir chaque écran avec ce message, ou lever la pause (`None`)
    /// (ECRAN-1, ECRAN-2).
    fn pause(&self, message: Option<&str>) -> Result<(), String>;
    /// Notification discrète à l'élève (AGENT-4) : site bloqué,
    /// application fermée, fichier reçu.
    fn notify(&self, text: &str);
    /// Contenu à jour du panneau élève (AGENT-3) et du sondage au premier
    /// plan (SONDAGE-2).
    fn panel(&self, _v: &PanelView) {}
    /// Ouvrir le panneau élève, sans prendre le premier plan : lancement
    /// d'un TP, consignes d'une étape en retard (MODELE-2), fin du TP.
    fn show_panel(&self) {}
    /// Messages au premier plan (MSG-2), conversation, demande d'aide et
    /// diffusion (chap. 4).
    fn comm(&self, _v: &CommView) {}
    /// Image de la diffusion reçue (DIFF-2).
    fn cast_frame(&self, _jpeg: &[u8]) {}
    /// Informer l'élève que l'analyse des textes commence, dans la séance
    /// de cet enseignant, ou fermer l'information (`None`) (SENS-16).
    fn vigil_notice(&self, _teacher: Option<&str>) {}
}

/// Installe le programme vérifié d'une mise à jour et relance l'agent ;
/// ne rend la main qu'en cas d'échec ([`setup::install_update`]).
pub type Installer = Arc<dyn Fn(&Path) -> Result<()> + Send + Sync>;

pub struct AgentSetup {
    pub dir: PathBuf,
    pub package: Package,
    pub identity: Identity,
    pub info: AgentInfo,
    /// Miniatures de démonstration au lieu de l'écran réel (essais).
    pub synthetic_screen: Option<usize>,
    /// Port de recherche du relais (tests).
    pub discovery_port: u16,
    /// Réglage du proxy de l'utilisateur (simulé pour les essais).
    pub proxy: Arc<dyn UserProxy>,
    /// Dossier Surveo de l'élève, où arrivent les fichiers distribués
    /// (DISTRIB-2).
    pub files_dir: PathBuf,
    /// Clé qui signe les mises à jour : celle du projet Surveo (MAJ-2).
    pub update_key: VerifyingKey,
    pub installer: Installer,
    /// Classifieur et lecture du texte pour l'analyse (SENS-8) : par
    /// défaut, ONNX Runtime et l'accessibilité du système (essais : autre
    /// chose).
    pub vigil_engine: Option<vigil::Engine>,
    /// Rythme de lecture du champ où l'élève écrit.
    pub vigil_period: Duration,
}

impl AgentSetup {
    pub fn new(dir: PathBuf, package: Package, identity: Identity) -> Self {
        let info = AgentInfo {
            label: surveo_platform::hostname(),
            os: surveo_platform::os_label(),
            version: env!("CARGO_PKG_VERSION").into(),
            kind: package.kind,
            mode: DeployMode::SansAdmin,
            platform: this_platform(),
        };
        let files_dir = surveo_platform::files::documents_dir().join("Surveo");
        Self {
            dir,
            package,
            identity,
            info,
            synthetic_screen: None,
            discovery_port: DISCOVERY_PORT,
            proxy: Arc::new(SystemProxy),
            files_dir,
            update_key: surveo_identity::release::project_key(),
            installer: Arc::new(|p: &Path| setup::install_update(p)),
            vigil_engine: None,
            vigil_period: vigil::READ_PERIOD,
        }
    }
}

/// Ce que l'élève fait depuis le panneau élève et les fenêtres de
/// l'agent (AGENT-3).
#[derive(Clone)]
pub struct Student {
    peda: Arc<Mutex<Peda>>,
    comm: Arc<Mutex<Comm>>,
}

impl Student {
    pub fn view(&self) -> PanelView {
        self.peda.lock().unwrap().view(now_ms())
    }

    pub fn set_step(&self, step: u16, done: bool) {
        self.peda.lock().unwrap().set_step(step, done, now_ms());
    }

    /// Dépose un rendu ; rend le refus, en mots simples (RENDU-7, RENDU-8).
    pub fn submit(&self, path: &Path) -> Result<(), String> {
        crate::peda::submit(&self.peda, path, now_ms)
    }

    pub fn answer(&self, choices: Vec<u16>) {
        self.peda.lock().unwrap().answer(choices, now_ms());
    }

    pub fn dismiss_poll(&self) {
        self.peda.lock().unwrap().dismiss_poll(now_ms());
    }

    pub fn file_path(&self, id: &str) -> Option<PathBuf> {
        self.peda.lock().unwrap().file_path(id)
    }

    pub fn folder(&self) -> Option<PathBuf> {
        self.peda.lock().unwrap().folder()
    }

    pub fn comm(&self) -> CommView {
        self.comm.lock().unwrap().view()
    }

    pub fn dismiss_message(&self, id: &str) {
        self.comm.lock().unwrap().dismiss_message(id);
    }

    /// Écrit à l'enseignant ; rend le refus, en mots simples (CHAT-5).
    pub fn say(&self, text: &str) -> Result<(), String> {
        self.comm.lock().unwrap().say(text, now_ms())
    }

    pub fn read_chat(&self) {
        self.comm.lock().unwrap().read_chat();
    }

    pub fn ask_help(&self) {
        self.comm.lock().unwrap().ask_help();
    }

    pub fn cancel_help(&self) {
        self.comm.lock().unwrap().cancel_help();
    }

    pub fn hide_cast(&self, hidden: bool) {
        self.comm.lock().unwrap().hide_cast(hidden);
    }

    /// Accord ou refus de l'élève d'un poste personnel (DIFF-4).
    pub fn consent(&self, accept: bool) {
        self.comm.lock().unwrap().consent(accept);
    }
}

/// Ce que la capture de l'écran sert.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Capturing {
    /// Miniatures pour la console (AFF-4).
    Thumbs,
    /// Écran du poste diffusé à la classe (DIFF-3).
    Share(String),
    /// Vue en grand sur la console seule (FOCUS-1), à la qualité d'une
    /// diffusion.
    Focus(String),
}

impl Capturing {
    /// Capture à la qualité d'une diffusion : passer de l'une à l'autre
    /// ne change que l'identifiant porté par les images (IMPL.md, 4.2).
    fn cast_quality(&self) -> bool {
        matches!(self, Capturing::Share(_) | Capturing::Focus(_))
    }
}

struct Active {
    info: SessionInfo,
    /// Fin prévue plus la marge : la séance se termine d'elle-même.
    deadline: Instant,
    view: SessionView,
}

struct Agent {
    setup: AgentSetup,
    trust: Trust,
    ui: Arc<dyn Ui>,
    session: Option<Active>,
    /// L'enseignant affiche les écrans (AFF-4).
    screens: bool,
    /// Vues en grand demandées par les consoles (FOCUS-1, MULTI-7) :
    /// console → identifiant de la vue et fin de son bail.
    focus: BTreeMap<MemberId, (String, Instant)>,
    capture: Option<(Capturing, Capture)>,
    /// Numéro de la capture en cours, pour écarter les images d'une
    /// capture déjà arrêtée.
    generation: u64,
    screen: ScreenState,
    /// État de la capture de l'écran partagé (DIFF-3).
    share: ShareState,
    /// Capture qui a échoué : elle n'est pas relancée en boucle, mais à la
    /// prochaine demande ou à la prochaine connexion.
    failed: Option<Capturing>,
    frames_tx: mpsc::Sender<(u64, CaptureEvent)>,
    frames_rx: mpsc::Receiver<(u64, CaptureEvent)>,
    restrictor: Arc<Mutex<Restrictor>>,
    /// Repérage des jeux (CLASS-5).
    games: Arc<Mutex<GameWatch>>,
    peda: Arc<Mutex<Peda>>,
    comm: Arc<Mutex<Comm>>,
    updater: Arc<Mutex<Updater>>,
    /// Module de détection de harcèlement et de détresse (SENS-12).
    vigil: Arc<Mutex<Vigil>>,
    /// Messages du TP, des rendus, du sondage, de la conversation et de la
    /// mise à jour à envoyer.
    peda_rx: mpsc::UnboundedReceiver<AgentMsg>,
    /// Signale un changement de l'état annoncé, trouvé par les
    /// vérifications périodiques ou venu de l'élève.
    changes_rx: mpsc::Receiver<()>,
}

/// Réponse du poste à une commande.
enum Reply {
    Msg(AgentMsg),
    /// Morceau d'un rendu ([`Command::Fetch`]).
    Chunk(Vec<u8>),
}

/// Ce qu'un événement de capture fait partir vers le relais.
enum Outgoing {
    Status,
    Frame(BinKind, Vec<u8>),
}

/// Prépare l'agent : rend la poignée du panneau élève, et la tâche qui
/// fait tourner l'agent indéfiniment.
pub fn prepare(setup: AgentSetup, ui: Arc<dyn Ui>) -> Result<(Student, impl Future<Output = Result<()>> + Send)> {
    let trust = Trust::new(setup.package.etab.clone())?;
    // Retour à l'état d'origine avant toute connexion (DEMAR-2) ; les
    // fichiers distribués d'une séance finie sont retirés (DISTRIB-6).
    crate::restrict::restore_leftovers(&setup.dir, setup.proxy.as_ref());
    let (changes_tx, changes_rx) = mpsc::channel(4);
    let (peda_tx, peda_rx) = mpsc::unbounded_channel();
    let comm = Arc::new(Mutex::new(Comm::new(ui.clone(), setup.info.kind, peda_tx.clone(), changes_tx.clone())));
    let peda = Peda::new(ui.clone(), setup.dir.clone(), setup.files_dir.clone(), setup.info.kind, peda_tx.clone(), changes_tx.clone(), now_ms());
    let peda = Arc::new(Mutex::new(peda));
    let restrictor = Arc::new(Mutex::new(Restrictor::new(ui.clone(), setup.dir.clone(), setup.proxy.clone())));
    let games = Arc::new(Mutex::new(GameWatch::default()));
    let updater = Updater::new(&setup.dir, setup.update_key, surveo_identity::release::Product::Agent, &setup.info.version, &setup.info.platform, peda_tx.clone());
    let updater = Arc::new(Mutex::new(updater));
    // Le fil d'analyse pose le réglage d'accessibilité tant que le module est
    // prêt, et rétablit celui d'un arrêt brutal (SENS-8). Les essais, avec
    // leur propre lecture du texte, n'y touchent pas.
    let marker = setup.dir.join(A11Y_MARKER);
    let vigil = Vigil::new(setup.dir.join("vigilance"), setup.update_key, &setup.info.platform, setup.info.kind, peda_tx.clone(), changes_tx.clone());
    let vigil = Arc::new(Mutex::new(vigil));
    let (engine, a11y) = match setup.vigil_engine.clone() {
        Some(e) => (e, None),
        None => (vigil::system_engine(marker.clone()), Some(marker)),
    };
    vigil::spawn(vigil.clone(), restrictor.clone(), ui.clone(), peda_tx, engine, setup.vigil_period, a11y);
    let student = Student { peda: peda.clone(), comm: comm.clone() };
    let run = async move {
        let (frames_tx, frames_rx) = mpsc::channel(2);
        {
            let (r, p, u, g, v) = (restrictor.clone(), peda.clone(), updater.clone(), games.clone(), vigil.clone());
            tokio::spawn(async move {
                let mut every = tokio::time::interval(CHECK_PERIOD);
                loop {
                    every.tick().await;
                    u.lock().unwrap().tick(now_ms());
                    v.lock().unwrap().tick(now_ms());
                    let restricted = r.lock().unwrap().tick();
                    let taught = p.lock().unwrap().tick(now_ms());
                    // Le repérage des jeux observe la session hors de tout
                    // autre verrou (CLASS-5).
                    let (active, sites) = {
                        let r = r.lock().unwrap();
                        (r.games_active(), r.open_sites())
                    };
                    let spotted = g.lock().unwrap().tick(active, std::time::Instant::now(), || Observed::now(sites));
                    if restricted || taught || spotted {
                        let _ = changes_tx.try_send(());
                    }
                }
            });
        }
        let mut agent = Agent {
            setup,
            trust,
            ui,
            session: None,
            screens: false,
            focus: BTreeMap::new(),
            capture: None,
            generation: 0,
            screen: ScreenState::Off,
            share: ShareState::Off,
            failed: None,
            frames_tx,
            frames_rx,
            restrictor,
            games,
            peda,
            comm,
            updater,
            vigil,
            peda_rx,
            changes_rx,
        };
        // Une version prête d'un démarrage précédent s'installe avant toute
        // connexion (MAJ-4).
        if let Some(r) = agent.update_due() {
            agent.install(&r);
        }
        agent.run().await
    };
    Ok((student, run))
}

/// Fait tourner l'agent indéfiniment.
pub async fn run(setup: AgentSetup, ui: Arc<dyn Ui>) -> Result<()> {
    prepare(setup, ui)?.1.await
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

impl Agent {
    async fn run(&mut self) -> Result<()> {
        let mut backoff = Duration::from_secs(1);
        loop {
            let deadline = self.deadline();
            if let Some(r) = self.update_due() {
                self.install(&r);
            }
            let attempt = tokio::select! {
                r = self.connect() => r,
                _ = sleep_until(deadline) => { self.leave_session(); continue; }
            };
            match attempt {
                Ok(ws) => {
                    backoff = Duration::from_secs(1);
                    if let Err(e) = self.serve(ws).await {
                        log::info!("connexion au relais perdue : {e:#}");
                    }
                    self.peda.lock().unwrap().set_connected(false, now_ms());
                    self.comm.lock().unwrap().set_connected(false);
                    // La console renvoie la vue en grand au retour du poste.
                    self.focus.clear();
                    self.stop_capture();
                    self.failed = None;
                }
                Err(e) => {
                    log::info!("relais non joint : {e:#}");
                    let deadline = self.deadline();
                    tokio::select! {
                        _ = tokio::time::sleep(backoff) => {}
                        _ = sleep_until(deadline) => self.leave_session(),
                    }
                    backoff = (backoff * 2).min(MAX_BACKOFF);
                }
            }
        }
    }

    fn deadline(&self) -> Option<Instant> {
        self.session.as_ref().map(|s| s.deadline)
    }

    /// Chaîne de découverte (DECOUV-1) : dernier relais joint, adresses du
    /// paquet, puis recherche sur le réseau local. Un relais trouvé n'est
    /// suivi que s'il s'authentifie au nom de l'établissement (DECOUV-2).
    async fn connect(&self) -> Result<ClientWs> {
        let dir = &self.setup.dir;
        let mut tried = Vec::new();
        let known = setup::last_relay(dir).into_iter().chain(self.setup.package.relays.iter().cloned());
        for addr in known {
            if tried.contains(&addr) {
                continue;
            }
            if let Some(ws) = self.try_relay(&addr).await? {
                return Ok(ws);
            }
            tried.push(addr);
        }
        let found = discovery::search(self.trust.etab_id(), SEARCH_WAIT, self.setup.discovery_port).await?;
        for addr in found.iter().map(|a| a.to_string()) {
            if !tried.contains(&addr) {
                if let Some(ws) = self.try_relay(&addr).await? {
                    return Ok(ws);
                }
            }
        }
        Err(anyhow!("aucun relais de l'établissement trouvé"))
    }

    async fn try_relay(&self, addr: &str) -> Result<Option<ClientWs>> {
        match handshake::connect(addr, &self.setup.identity, &self.trust, Some(&self.setup.info)).await {
            Ok((ws, _)) => {
                log::info!("connecté au relais {addr}");
                setup::save_last_relay(&self.setup.dir, addr);
                Ok(Some(ws))
            }
            Err(e) => {
                if let Some(r) = e.downcast_ref::<Refused>() {
                    log::warn!("relais {addr} : {}", r.0);
                } else {
                    log::debug!("relais {addr} : {e:#}");
                }
                Ok(None)
            }
        }
    }

    async fn serve(&mut self, ws: ClientWs) -> Result<()> {
        let (mut sink, mut stream) = ws.split();
        self.sync_capture();
        // Ce qui attendait pendant la coupure est reconstitué à neuf.
        while self.peda_rx.try_recv().is_ok() {}
        send(&mut sink, &self.status()).await?;
        let mut resume = self.peda.lock().unwrap().set_connected(true, now_ms());
        resume.extend(self.comm.lock().unwrap().set_connected(true));
        for m in resume {
            send(&mut sink, &m).await?;
        }
        self.updater.lock().unwrap().set_connected(now_ms());
        self.vigil.lock().unwrap().set_connected(now_ms());
        loop {
            // Hors séance, une version prête s'installe ; la console
            // l'apprend avant que le poste ne redémarre (MAJ-4).
            if let Some(r) = self.update_due() {
                // Ce qui attend part d'abord, dans l'ordre.
                while let Ok(m) = self.peda_rx.try_recv() {
                    send(&mut sink, &m).await?;
                }
                send(&mut sink, &AgentMsg::Updating { version: r.version.clone(), state: UpdateState::Installing }).await?;
                let _ = sink.flush().await;
                self.install(&r);
            }
            let deadline = self.deadline();
            tokio::select! {
                next = tokio::time::timeout(IDLE_TIMEOUT, stream.next()) => {
                    let msg = match next {
                        Ok(Some(Ok(m))) => m,
                        Ok(Some(Err(e))) => return Err(e.into()),
                        Ok(None) => return Err(anyhow!("connexion fermée par le relais")),
                        Err(_) => return Err(anyhow!("plus de nouvelles du relais")),
                    };
                    let t = match msg {
                        WsMessage::Text(t) => t,
                        WsMessage::Binary(b) => {
                            match decode_agent_frame(&b) {
                                // Morceau d'une mise à jour, ou d'un fichier
                                // distribué (DISTRIB-4).
                                Some((BinKind::Chunk, payload)) => {
                                    if let Some((file, offset, data)) = decode_chunk(payload) {
                                        if !self.updater.lock().unwrap().chunk(file, offset, data, now_ms())
                                            && !self.vigil.lock().unwrap().chunk(file, offset, data, now_ms())
                                        {
                                            self.peda.lock().unwrap().chunk(file, offset, data, now_ms());
                                        }
                                    }
                                }
                                // Image de la diffusion reçue (DIFF-2).
                                Some((BinKind::Cast, payload)) => {
                                    if let Some((cast, jpeg)) = decode_cast(payload) {
                                        self.comm.lock().unwrap().cast_frame(cast, jpeg);
                                    }
                                }
                                _ => {}
                            }
                            continue;
                        }
                        _ => continue,
                    };
                    let Ok(ToAgent::Command { from, id, cmd, rights }) = serde_json::from_str::<ToAgent>(t.as_str()) else {
                        log::debug!("message illisible : {t}");
                        continue;
                    };
                    let before = self.status();
                    match self.handle(&from, id, cmd, &rights) {
                        Reply::Msg(m) => send(&mut sink, &m).await?,
                        Reply::Chunk(c) => sink.send(WsMessage::Binary(encode_agent_frame(BinKind::Chunk, &c).into())).await?,
                    }
                    self.sync_capture();
                    let after = self.status();
                    if after != before {
                        send(&mut sink, &after).await?;
                    }
                }
                Some((generation, ev)) = self.frames_rx.recv() => {
                    if generation != self.generation {
                        continue;
                    }
                    for out in self.capture_event(ev) {
                        match out {
                            Outgoing::Status => send(&mut sink, &self.status()).await?,
                            Outgoing::Frame(kind, payload) => sink.send(WsMessage::Binary(encode_agent_frame(kind, &payload).into())).await?,
                        }
                    }
                }
                _ = sleep_until(deadline) => {
                    self.leave_session();
                    send(&mut sink, &self.status()).await?;
                }
                // Bail échu : une console ne regarde plus l'écran en grand.
                _ = sleep_until(self.focus.values().map(|f| f.1).min()) => {
                    let now = Instant::now();
                    self.focus.retain(|_, f| f.1 > now);
                    self.sync_capture();
                    send(&mut sink, &self.status()).await?;
                }
                Some(()) = self.changes_rx.recv() => {
                    // L'élève a pu accepter de partager son écran (DIFF-4).
                    self.sync_capture();
                    send(&mut sink, &self.status()).await?;
                }
                Some(m) = self.peda_rx.recv() => {
                    send(&mut sink, &m).await?;
                }
            }
        }
    }

    fn status(&self) -> AgentMsg {
        let (help, share) = {
            let c = self.comm.lock().unwrap();
            (c.help_id(), c.share_state(&self.share))
        };
        let (web, games) = {
            let r = self.restrictor.lock().unwrap();
            (r.web_state(), r.games_active())
        };
        // Une indication de jeu tombe dès que le repérage cesse : fin de la
        // séance, examen, réglage (CLASS-9, CLASS-10).
        let game = if games && self.session.is_some() { self.games.lock().unwrap().hint() } else { None };
        let vigil = self.vigil.lock().unwrap().state();
        let p = self.peda.lock().unwrap();
        AgentMsg::Status {
            session: self.session.as_ref().map(|s| s.info.id.clone()),
            screen: self.screen.clone(),
            web,
            tp: p.progress(now_ms()),
            files: p.received_ids(),
            help,
            share,
            game,
            vigil,
        }
    }

    fn in_session(&self, session: &str) -> bool {
        self.session.as_ref().is_some_and(|s| s.info.id == session)
    }

    /// Exécute une commande de la console `from`, si elle détient l'un des
    /// rôles qu'elle demande (CONF-3) ; rend la réponse, en général
    /// l'acquittement (RETOUR-1).
    fn handle(&mut self, from: &str, id: u64, cmd: Command, rights: &[Right]) -> Reply {
        let needed = cmd.rights();
        if !needed.iter().any(|r| rights.contains(r)) {
            let label = needed[0].label();
            log::warn!("commande refusée : la console n'a pas le rôle {label}");
            return Reply::Msg(AgentMsg::Ack { id, ok: false, detail: Some(format!("la console n'a pas le rôle {label}")) });
        }
        if let Command::Focus { session, focus } = cmd {
            return Reply::Msg(self.focus(from, id, &session, focus));
        }
        // Les alertes vont à la console responsable de la séance, celle qui
        // y relie le poste (SENS-14).
        if let Command::Session { session } = &cmd {
            self.vigil.lock().unwrap().begin(&session.id, &session.teacher, from);
        }
        let (ok, detail) = match cmd {
            Command::ListApps => return Reply::Msg(AgentMsg::Apps { id, apps: self.restrictor.lock().unwrap().list_apps() }),
            Command::Fetch { file, offset, len } => match self.peda.lock().unwrap().rendu_chunk(&file, offset, len, now_ms()) {
                Some(c) => return Reply::Chunk(c),
                None => (false, Some("rendu inconnu".into())),
            },
            cmd => self.execute(cmd),
        };
        Reply::Msg(AgentMsg::Ack { id, ok, detail })
    }

    fn execute(&mut self, cmd: Command) -> (bool, Option<String>) {
        match cmd {
            Command::Session { session } => {
                self.join_session(session);
                (true, None)
            }
            Command::EndSession { session } => {
                if self.session.as_ref().is_some_and(|s| s.info.id == session) {
                    self.leave_session();
                }
                (true, None)
            }
            Command::Screens { on } => {
                if self.session.is_none() {
                    return (false, Some("hors séance".into()));
                }
                // La capture suit après la commande (`sync_capture`).
                self.screens = on;
                (true, None)
            }
            Command::Identify { number, seconds } => {
                self.ui.identify(&number, seconds.clamp(1, 30));
                (true, None)
            }
            Command::Restrict { session, restrictions } => {
                if self.session.as_ref().is_none_or(|s| s.info.id != session) {
                    return (false, Some("hors séance".into()));
                }
                // Sur un poste personnel, Surveo observe et signale
                // seulement (PERSO-3, EXAM-5).
                if self.setup.info.kind == PosteKind::Personnel {
                    let any = restrictions != Restrictions::default();
                    return (!any, any.then(|| "poste personnel : aucune restriction ne s'y applique".into()));
                }
                let errors = self.restrictor.lock().unwrap().apply(restrictions);
                (errors.is_empty(), (!errors.is_empty()).then(|| errors.join(" · ")))
            }
            Command::CloseApp { app } => {
                if self.session.is_none() {
                    return (false, Some("hors séance".into()));
                }
                match self.restrictor.lock().unwrap().close_app(&app) {
                    Ok(()) => (true, None),
                    Err(e) => (false, Some(e)),
                }
            }
            Command::Tp { session, tp } if self.in_session(&session) => {
                self.peda.lock().unwrap().set_tp(tp, now_ms());
                (true, None)
            }
            Command::Files { session, files } if self.in_session(&session) => {
                self.peda.lock().unwrap().set_files(files, now_ms());
                (true, None)
            }
            Command::Poll { session, poll } if self.in_session(&session) => {
                self.peda.lock().unwrap().set_poll(poll, now_ms());
                (true, None)
            }
            Command::Message { session, message } if self.in_session(&session) => {
                self.comm.lock().unwrap().message(message, now_ms());
                (true, None)
            }
            Command::Chat { session, lines } if self.in_session(&session) => {
                self.comm.lock().unwrap().chat(lines, now_ms());
                (true, None)
            }
            Command::Help { session, request, state } if self.in_session(&session) => {
                self.comm.lock().unwrap().help_state(&request, state, now_ms());
                (true, None)
            }
            Command::Cast { session, cast } if self.in_session(&session) => {
                self.comm.lock().unwrap().cast(cast);
                (true, None)
            }
            Command::Tp { .. }
            | Command::Files { .. }
            | Command::Poll { .. }
            | Command::Message { .. }
            | Command::Chat { .. }
            | Command::Help { .. }
            | Command::Cast { .. } => {
                (false, Some("hors séance".into()))
            }
            Command::Update { update } => match self.updater.lock().unwrap().offer(update, now_ms()) {
                Ok(()) => (true, None),
                Err(e) => (false, Some(e)),
            },
            Command::Vigil { vigil } => match self.vigil.lock().unwrap().set(vigil, now_ms()) {
                Ok(()) => (true, None),
                Err(e) => (false, Some(e)),
            },
            // Un rendu reçu après la séance est accusé quand même (RENDU-3).
            Command::Receipt { rendu, error } => {
                self.peda.lock().unwrap().receipt(&rendu, error, now_ms());
                (true, None)
            }
            Command::ListApps | Command::Fetch { .. } | Command::Focus { .. } => unreachable!("traitée par handle"),
        }
    }

    /// Vue en grand de la console `from`, ou sa fin : chaque console a son
    /// bail (MULTI-7). Rien ne s'affiche chez l'élève (FOCUS-5) ; la
    /// capture suit après la commande (`sync_capture`).
    fn focus(&mut self, from: &str, id: u64, session: &str, focus: Option<String>) -> AgentMsg {
        if !self.in_session(session) {
            return AgentMsg::Ack { id, ok: false, detail: Some("hors séance".into()) };
        }
        match focus {
            Some(f) => {
                self.focus.insert(from.to_string(), (f, Instant::now() + Duration::from_millis(FOCUS_LEASE_MS)));
            }
            None => {
                self.focus.remove(from);
            }
        }
        AgentMsg::Ack { id, ok: true, detail: None }
    }

    /// Version prête à installer, si le poste n'est dans aucune séance
    /// (MAJ-4).
    fn update_due(&self) -> Option<Ready> {
        if self.session.is_some() {
            return None;
        }
        self.updater.lock().unwrap().ready().cloned()
    }

    /// Installe la version prête et relance l'agent ; en cas d'échec, la
    /// version est oubliée et la console en est prévenue.
    fn install(&mut self, r: &Ready) {
        log::info!("installation de la version {}", r.version);
        match (self.setup.installer)(&r.path) {
            Ok(()) => self.updater.lock().unwrap().installed(),
            Err(e) => {
                log::error!("mise à jour {} impossible à installer : {e:#}", r.version);
                self.updater.lock().unwrap().failed(format!("{e:#}"));
            }
        }
    }

    /// Entrée dans la séance (REJ-1), ou mise à jour de son heure de fin
    /// (SEANCE-3) et resynchronisation après une coupure (RESTR-2).
    fn join_session(&mut self, info: SessionInfo) {
        if self.session.as_ref().is_some_and(|s| s.info.id != info.id) {
            self.leave_session();
        }
        let remaining = Duration::from_millis(info.remaining_ms);
        let view = SessionView { teacher: info.teacher.clone(), with: info.with.clone(), ends_at_ms: now_ms() + info.remaining_ms };
        let deadline = Instant::now() + remaining + Duration::from_millis(info.margin_ms);
        let changed = self
            .session
            .as_ref()
            .is_none_or(|s| s.view.teacher != view.teacher || s.view.with != view.with || s.view.ends_at_ms.abs_diff(view.ends_at_ms) > 30_000);
        if self.session.is_none() {
            log::info!("séance {} rejointe, fin prévue dans {} min", info.id, remaining.as_secs() / 60);
        }
        let view = match &self.session {
            // Même heure de fin à quelques secondes près : l'affichage ne bouge pas.
            Some(s) if !changed => s.view.clone(),
            _ => view,
        };
        if changed {
            self.ui.session(Some(&view));
        }
        {
            let mut r = self.restrictor.lock().unwrap();
            r.begin(&info.teacher);
            r.set_games(info.games);
        }
        self.peda.lock().unwrap().begin(&info, now_ms());
        self.comm.lock().unwrap().begin(&info);
        self.session = Some(Active { info, deadline, view });
    }

    /// Fin de la séance, sur ordre de la console (SEANCE-5) ou à
    /// l'échéance (SEANCE-6) : toutes les restrictions sont levées et le
    /// poste revient à son état d'origine.
    fn leave_session(&mut self) {
        self.restrictor.lock().unwrap().clear();
        self.peda.lock().unwrap().end(now_ms());
        self.comm.lock().unwrap().end();
        self.vigil.lock().unwrap().end();
        if let Some(s) = self.session.take() {
            log::info!("séance {} quittée : poste dans son état d'origine", s.info.id);
        }
        self.screens = false;
        self.focus.clear();
        self.stop_capture();
        self.ui.session(None);
    }

    /// Ce que la capture doit servir : l'écran partagé à la classe
    /// (DIFF-3), sinon la vue en grand (FOCUS-1), sinon les miniatures si
    /// l'enseignant affiche les écrans (AFF-4), sinon rien. Sous Wayland,
    /// une seule capture à la fois reprend l'accord mémorisé par le jeton.
    fn sync_capture(&mut self) {
        let wanted = if self.session.is_none() {
            None
        } else if let Some(id) = self.comm.lock().unwrap().wanted_share() {
            Some(Capturing::Share(id))
        } else if let Some((id, _)) = self.focus.values().next() {
            Some(Capturing::Focus(id.clone()))
        } else if self.screens {
            Some(Capturing::Thumbs)
        } else {
            None
        };
        if self.capture.as_ref().map(|c| &c.0) == wanted.as_ref() {
            return;
        }
        // Une capture devenue impossible n'est pas relancée en boucle.
        if wanted.is_some() && self.failed == wanted && self.capture.is_none() {
            return;
        }
        self.failed = None;
        // De la vue en grand à la diffusion, ou l'inverse : même capture,
        // sans repasser par le portail sous Wayland.
        if let (Some((what, _)), Some(next)) = (&mut self.capture, &wanted) {
            if what.cast_quality() && next.cast_quality() {
                *what = next.clone();
                self.set_capture_state(next);
                return;
            }
        }
        self.stop_capture();
        match wanted {
            Some(what) => self.start_capture(what),
            None => {}
        }
    }

    fn start_capture(&mut self, what: Capturing) {
        self.generation += 1;
        let (tx, generation) = (self.frames_tx.clone(), self.generation);
        let token = self.setup.dir.join(setup::TOKEN_FILE);
        let mut opts = match what {
            Capturing::Thumbs => CaptureOptions::thumbnails(token),
            Capturing::Share(_) | Capturing::Focus(_) => CaptureOptions::cast(token),
        };
        opts.synthetic = self.setup.synthetic_screen;
        self.set_capture_state(&what);
        let cap = capture::start(
            opts,
            Arc::new(move |ev| {
                // Une image en retard est perdue plutôt que d'encombrer la file.
                let _ = tx.try_send((generation, ev));
            }),
        );
        self.capture = Some((what, cap));
    }

    fn stop_capture(&mut self) {
        self.capture = None;
        self.screen = ScreenState::Off;
        self.share = ShareState::Off;
    }

    /// État annoncé au début d'une capture. La vue en grand est la vue de
    /// l'écran (PERSO-1), comme les miniatures ; la diffusion, un partage.
    fn set_capture_state(&mut self, what: &Capturing) {
        match what {
            Capturing::Thumbs | Capturing::Focus(_) => {
                self.screen = ScreenState::Starting;
                self.share = ShareState::Off;
            }
            Capturing::Share(_) => {
                self.screen = ScreenState::Off;
                self.share = ShareState::On;
            }
        }
    }

    /// Image ou échec de la capture en cours : la trame à envoyer, et
    /// l'état du poste s'il a changé.
    fn capture_event(&mut self, ev: CaptureEvent) -> Vec<Outgoing> {
        let Some((what, _)) = &self.capture else { return vec![] };
        let what = what.clone();
        let mut out = vec![];
        match ev {
            CaptureEvent::Frame(jpeg) => match what {
                Capturing::Thumbs | Capturing::Focus(_) => {
                    if self.screen != ScreenState::On {
                        self.screen = ScreenState::On;
                        out.push(Outgoing::Status);
                    }
                    out.push(match what {
                        Capturing::Focus(id) => Outgoing::Frame(BinKind::Cast, encode_cast(&id, &jpeg)),
                        _ => Outgoing::Frame(BinKind::Thumbnail, jpeg),
                    });
                }
                Capturing::Share(id) => out.push(Outgoing::Frame(BinKind::Cast, encode_cast(&id, &jpeg))),
            },
            CaptureEvent::Failed(reason) => {
                self.capture = None;
                self.failed = Some(what.clone());
                match what {
                    Capturing::Thumbs | Capturing::Focus(_) => self.screen = ScreenState::Unavailable { reason },
                    Capturing::Share(_) => self.share = ShareState::Unavailable { reason },
                }
                out.push(Outgoing::Status);
            }
        }
        out
    }
}

async fn send<S>(sink: &mut S, m: &AgentMsg) -> Result<()>
where
    S: futures_util::Sink<WsMessage> + Unpin,
    S::Error: std::error::Error + Send + Sync + 'static,
{
    sink.send(WsMessage::Text(serde_json::to_string(m)?.into())).await?;
    Ok(())
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(d) => tokio::time::sleep_until(d).await,
        None => std::future::pending().await,
    }
}
