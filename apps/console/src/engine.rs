//! Salles, séance, restrictions et retours poste par poste (SPEC.md,
//! chap. 1, 2, 9.5) ; la pédagogie (chap. 3) est dans [`peda`], la
//! communication (chap. 4) dans [`comm`], les mises à jour des postes
//! (7.6) dans [`update`], les consoles de l'établissement (6.5) dans
//! [`consoles`], la configuration de l'établissement — salles, plans et
//! listes communes (RECONF-6) — dans [`config`], plusieurs consoles sur
//! une séance (MULTI-1 à MULTI-11) dans [`multi`], la détection de
//! harcèlement et de détresse (5.4) dans [`vigil`]. Les actions sensibles
//! sont consignées au journal d'audit (AUDIT-1), que lit le rôle
//! établissement.
//!
//! Plusieurs consoles peuvent partager un relais (RELAIS-7) : chacune ne
//! touche qu'à la séance qu'elle a ouverte (MULTI-5), et ses commandes
//! portent des numéros tirés au hasard, pour qu'elle ne prenne pas pour
//! siennes les réponses faites à une autre.
//!
//! Le moteur est synchrone et ne connaît ni l'interface ni le réseau :
//! il reçoit les messages du relais ([`Engine::handle`]), les gestes de
//! l'enseignant, et l'heure courante en paramètre, et envoie ses
//! commandes par un [`Link`]. Il est appelé toutes les secondes par
//! [`Engine::tick`] pour les échéances.

mod comm;
mod config;
mod consoles;
mod games;
mod multi;
mod peda;
mod selfupdate;
mod update;
mod vigil;

pub use comm::StationFrame;
pub use update::{load_packages, Package, CONSOLE_VERSION};
pub use vigil::{load_module, VigilModule};

use crate::library::Library;
use crate::store::{AppList, Archive, ExamState, JournalEntry, Lists, PairedConsole, Pos, Profile, Room, Session, SessionRestrictions, SiteList, Station, Store, UpdatePolicy};
use crate::view::*;
use crate::*;
use anyhow::{anyhow, bail, ensure, Result};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use surveo_identity::{new_member_id, random_id, Establishment, Identity, Revocations, Role, SignedConfig, Trust};
use surveo_protocol::*;

/// Envoi des commandes vers les postes, par le relais.
pub trait Link: Send {
    fn send(&self, m: &FromConsole);
    /// Trame binaire vers un poste, codée par [`encode_console_frame`].
    fn send_binary(&self, frame: &[u8]);
}

impl Link for surveo_relay_core::LocalSender {
    fn send(&self, m: &FromConsole) {
        surveo_relay_core::LocalSender::send(self, m)
    }

    fn send_binary(&self, frame: &[u8]) {
        surveo_relay_core::LocalSender::send_binary(self, frame)
    }
}

/// De quoi démarrer le relais intégré et y attacher la console (RELAIS-1).
pub struct RelaySetup {
    pub relay: Identity,
    pub trust: Trust,
    pub console: MemberId,
    /// Nom de la console, que les autres consoles voient (PAIR-11).
    pub name: String,
    pub rights: Vec<Right>,
    /// Consoles retirées, que le relais refuse (PAIR-5).
    pub revocations: Option<Revocations>,
}

/// Un poste connecté au relais.
struct Online {
    presence: AgentPresence,
    session: Option<SessionId>,
    screen: ScreenState,
    web: WebState,
    /// Demande d'aide annoncée par le poste (AIDE-1).
    help: Option<String>,
    /// Partage de son écran, s'il est diffusé (DIFF-3, DIFF-4).
    share: ShareState,
    /// Jeu repéré sur le poste (CLASS-5).
    game: Option<GameHint>,
    /// Module de détection de harcèlement et de détresse (SENS-13).
    vigil: Option<VigilState>,
}

/// Action envoyée à plusieurs postes, en attente de leurs réponses
/// (RETOUR-1).
struct Pending {
    label: String,
    /// Commande → poste.
    ids: BTreeMap<u64, MemberId>,
    acked: BTreeSet<MemberId>,
    refused: Vec<(MemberId, String)>,
    /// Postes absents au moment de l'envoi.
    offline: Vec<MemberId>,
    /// Les postes absents recevront l'action à leur retour (RETOUR-2).
    deferred: bool,
    /// Ce qui se passe au retour d'un poste absent : « appliqué à son
    /// retour », « remis à son retour ».
    later: &'static str,
    /// Retour quand tous les postes ont répondu, à la place du décompte.
    done_text: Option<String>,
    /// L'action peut être annulée (RETOUR-3).
    undo: Option<u64>,
    deadline_ms: u64,
    /// Faite pour cette console jointe, à qui revient le retour (MULTI-8).
    guest: Option<MemberId>,
}

impl Pending {
    fn new(label: impl Into<String>, deadline_ms: u64) -> Self {
        Self {
            label: label.into(),
            ids: BTreeMap::new(),
            acked: BTreeSet::new(),
            refused: vec![],
            offline: vec![],
            deferred: false,
            later: "appliqué à son retour",
            done_text: None,
            undo: None,
            deadline_ms,
            guest: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Restore {
    Pending,
    Restored,
    Unreachable,
}

/// Sortie de restriction signalée à l'enseignant (MODE-3, MODE-5).
struct Exit {
    at_ms: u64,
    member: MemberId,
    /// Connexion perdue, et l'heure du retour du poste ; sinon, filtrage
    /// coupé sur le poste.
    lost: Option<Option<u64>>,
}

/// Remise en état des postes après la clôture (RESTR-5).
struct Closure {
    session: SessionId,
    ended_at_ms: u64,
    auto: bool,
    restore_by_ms: u64,
    deadline_ms: u64,
    entries: BTreeMap<MemberId, Restore>,
}

pub struct Engine {
    store: Store,
    /// Clé d'établissement, si cette console la détient (PAIR-10).
    etab: Option<Establishment>,
    trust: Option<Trust>,
    profile: Option<Profile>,
    /// Salles et plans de la configuration de l'établissement (RECONF-6).
    rooms: Vec<Room>,
    /// Listes communes de l'établissement (RECONF-8).
    common: Lists,
    /// Repérage des jeux désactivé pour l'établissement (CLASS-9).
    games_off: bool,
    /// Détection de harcèlement et de détresse activée par l'établissement,
    /// et ses consoles désignées (SENS-12, SENS-14).
    vigil: Option<vigil::VigilConfig>,
    /// Configuration signée la plus récente, d'où viennent `rooms`,
    /// `common`, `games_off` et `vigil`.
    config: Option<SignedConfig>,
    /// Modifications demandées à la console qui tient la configuration, en
    /// attente de sa réponse (RECONF-7).
    edits: HashMap<u64, ConfigEdit>,
    /// Salle demandée par cette console, choisie dès qu'elle arrive.
    awaited_room: Option<RoomId>,
    room: Option<RoomId>,
    session: Option<Session>,
    online: HashMap<MemberId, Online>,
    pending: Vec<Pending>,
    closure: Option<Closure>,
    refused: VecDeque<String>,
    /// Sorties de restriction et pertes de connexion d'un poste restreint
    /// (MODE-3, MODE-5).
    alerts: VecDeque<Exit>,
    /// Restrictions d'avant la dernière action, pour « Annuler » (RETOUR-3).
    undo: Option<(u64, SessionRestrictions)>,
    lists: Lists,
    /// Dernière liste des applications ouvertes de chaque poste (APP-1).
    apps: HashMap<MemberId, Vec<OpenApp>>,
    library: Library,
    archive: Archive,
    /// Avancement annoncé par chaque poste dans son TP (TP-8).
    progress: HashMap<MemberId, TpProgress>,
    /// Fichiers distribués que chaque poste a reçus (DISTRIB-4).
    received: HashMap<MemberId, BTreeSet<String>>,
    /// Rendus en cours de réception, par identifiant.
    incoming: HashMap<String, peda::Incoming>,
    /// Envois de messages en attente d'acquittement : commande → message
    /// et poste (MSG-5).
    deliveries: HashMap<u64, (String, MemberId)>,
    /// Messages de l'élève pas encore lus, par poste (CHAT-4).
    unread: HashMap<MemberId, u32>,
    /// Heures des derniers messages de chaque élève (CHAT-5).
    said: HashMap<MemberId, VecDeque<u64>>,
    /// Dernier rang envoyé à chaque poste dans la file d'aide, sur sa
    /// connexion actuelle (AIDE-2).
    help_sent: HashMap<MemberId, (String, Option<u32>)>,
    /// Vue en grand de l'écran d'un poste (FOCUS-1) : état de l'affichage,
    /// pas de la séance, et donc pas dans `seance.json`.
    focus: Option<comm::FocusRun>,
    link: Option<Box<dyn Link>>,
    next_id: u64,
    /// Agents et consoles livrés avec la console, et ceux écartés (MAJ-1,
    /// MAJ-9).
    packages: Vec<Package>,
    package_problems: Vec<String>,
    policy: UpdatePolicy,
    /// Mise à jour de chaque poste, sur sa connexion actuelle.
    tracks: HashMap<MemberId, update::Track>,
    /// Commandes de mise à jour en attente de réponse : commande → poste.
    update_ids: HashMap<u64, MemberId>,
    /// Mise à jour de chaque console jointe, sur sa connexion actuelle
    /// (MAJ-12), et dernière version vue de chacune.
    console_tracks: HashMap<MemberId, update::Track>,
    console_seen: HashMap<MemberId, String>,
    /// Console jointe : sa propre mise à jour (MAJ-9).
    own_update: Option<selfupdate::SelfUpdate>,
    /// Console jointe : le relais parle une version plus récente du
    /// protocole ; elle n'est plus là que pour sa mise à jour (MAJ-10).
    relay_newer: bool,
    /// Dernières entrées du journal d'audit, la plus récente d'abord.
    audit: VecDeque<JournalEntry>,
    /// Module de vigilance livré avec la console, ou pourquoi il a été
    /// écarté (SENS-13).
    vigil_module: Option<VigilModule>,
    vigil_problem: Option<String>,
    /// Alertes reçues, en mémoire seulement (SENSC-1).
    vigil_alerts: VecDeque<vigil::Received>,
    /// Code d'appairage en attente (PAIR-1).
    pairing: Option<consoles::Pairing>,
    /// Consoles appairées par celle-ci, et consoles retirées (PAIR-11).
    paired: Vec<PairedConsole>,
    revocations: Option<Revocations>,
    /// Consoles connectées au relais.
    consoles: Vec<ConsolePresence>,
    /// Console jointe : adresses du relais de l'établissement.
    relays: Vec<String>,
    /// Consoles jointes à la séance de celle-ci (MULTI-1).
    guests: BTreeMap<MemberId, multi::Guest>,
    /// Dernier état de la séance envoyé aux consoles jointes.
    shared_sent: Option<String>,
    /// Séances des autres consoles, par salle (MULTI-6).
    announced: HashMap<RoomId, multi::Announced>,
    /// Séance d'une autre console à laquelle celle-ci est jointe.
    joined: Option<multi::Joined>,
    /// État du relais intégré, tenu par l'application.
    pub relay: RelayView,
    notices: Vec<Notice>,
}

/// Entrées du journal d'audit gardées pour l'affichage ; l'export les
/// reprend toutes (AUDITC-3).
const AUDIT_SHOWN: usize = 300;

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n > 1 { "s" } else { "" })
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn dedup(v: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    v.into_iter().filter(|x| seen.insert(x.to_lowercase())).collect()
}

/// Sites d'une liste, ramenés à leur nom (WEB-1) ; au moins un.
fn sites_list(sites: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for x in sites.iter().filter(|x| !x.trim().is_empty()) {
        out.push(normalize_site(x).ok_or_else(|| anyhow!("« {} » n'est pas un nom de site.", x.trim()))?);
    }
    ensure!(!out.is_empty(), "Indiquez au moins un site.");
    Ok(dedup(out))
}

/// Noms d'applications tels que l'enseignant les écrit, sans doublon.
fn names_list(names: &[String]) -> Vec<String> {
    dedup(names.iter().map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
}

/// « wikipedia.org et cisco.com », « 4 sites (wikipedia.org…) ».
fn sites_text(sites: &[String]) -> String {
    match sites {
        [a] => a.clone(),
        [a, b] => format!("{a} et {b}"),
        [a, ..] => format!("{} sites ({a}…)", sites.len()),
        [] => "aucun site".into(),
    }
}

impl Engine {
    pub fn new(store: Store, now: u64) -> Result<Self> {
        let etab = store.establishment().map(|f| Establishment::from_file(&f)).transpose()?;
        let mut profile = store.profile();
        let trust = match (&etab, profile.as_ref().and_then(|p| p.etab.clone())) {
            (Some(e), _) => Some(e.trust()),
            (None, Some(public)) => Some(Trust::new(public)?),
            (None, None) => None,
        };
        // Une console d'avant les rôles, qui a créé l'établissement, reçoit
        // les trois (CONF-1).
        if let (Some(etab), Some(p)) = (&etab, profile.as_mut()) {
            if p.console.credential.cert.rights.is_empty() {
                let renewed = etab.recertify_console(&Identity::from_file(&p.console)?, &Right::ALL);
                p.console = renewed.to_file();
                store.save_profile(p)?;
            }
        }
        let (body, config) = Self::load_config(&store, trust.as_ref());
        let (rooms, common, games_off, vigil) = (body.rooms, body.common, body.games_off, body.vigil);
        // Une séance dont l'échéance est passée pendant que la console était
        // fermée est terminée : les postes l'ont quittée d'eux-mêmes.
        let session = store.session().filter(|s| now < s.end_ms + MARGIN_MS);
        if session.is_none() {
            store.save_session(None)?;
        }
        let room = session.as_ref().map(|s| s.room.clone()).or_else(|| rooms.first().map(|r| r.id.clone()));
        let lists = store.lists();
        let library = store.library();
        let archive = store.archive();
        let policy = store.update_policy();
        let audit = store.journal().into_iter().rev().take(AUDIT_SHOWN).collect();
        let (paired, revocations, relays) = (store.paired(), store.revocations(), store.relays());
        let mut e = Self {
            store,
            etab,
            trust,
            profile,
            rooms,
            common,
            games_off,
            vigil,
            config,
            edits: HashMap::new(),
            awaited_room: None,
            room,
            session,
            online: HashMap::new(),
            pending: Vec::new(),
            closure: None,
            refused: VecDeque::new(),
            alerts: VecDeque::new(),
            undo: None,
            lists,
            apps: HashMap::new(),
            library,
            archive,
            progress: HashMap::new(),
            received: HashMap::new(),
            incoming: HashMap::new(),
            deliveries: HashMap::new(),
            unread: HashMap::new(),
            said: HashMap::new(),
            help_sent: HashMap::new(),
            focus: None,
            link: None,
            // Au hasard, sous 2^52 pour rester exact en JavaScript.
            next_id: u64::from_str_radix(&random_id()[..13], 16).unwrap_or(0) + 1,
            packages: vec![],
            package_problems: vec![],
            policy,
            tracks: HashMap::new(),
            update_ids: HashMap::new(),
            console_tracks: HashMap::new(),
            console_seen: HashMap::new(),
            own_update: None,
            relay_newer: false,
            audit,
            vigil_module: None,
            vigil_problem: None,
            vigil_alerts: VecDeque::new(),
            pairing: None,
            paired,
            revocations,
            consoles: Vec::new(),
            relays,
            guests: BTreeMap::new(),
            shared_sent: None,
            announced: HashMap::new(),
            joined: None,
            relay: RelayView::default(),
            notices: Vec::new(),
        };
        e.sweep_blobs();
        // La console qui porte le relais tient la configuration ; celle d'une
        // version précédente la tire de ses salles (`salles.json`).
        if e.config.is_none() && e.hosts_relay() {
            e.config_changed();
        }
        Ok(e)
    }

    pub fn is_set_up(&self) -> bool {
        self.trust.is_some() && self.profile.is_some()
    }

    /// Création d'un établissement, localement et sans réseau (CONF-1,
    /// AUTO-1) : la console en devient le premier membre, avec le relais
    /// qu'elle embarque.
    pub fn create_establishment(&mut self, etab_name: &str, teacher: &str) -> Result<()> {
        ensure!(!self.is_set_up(), "Cette console fait déjà partie d'un établissement.");
        let (etab_name, teacher) = (etab_name.trim(), teacher.trim());
        ensure!(!etab_name.is_empty(), "Indiquez le nom de l'établissement.");
        ensure!(!teacher.is_empty(), "Indiquez votre nom, tel que les élèves le verront.");
        let etab = Establishment::create(etab_name);
        let profile = Profile {
            teacher: teacher.into(),
            console: etab.issue_console(&new_member_id("console"), teacher, &Right::ALL).to_file(),
            relay: Some(etab.issue(&new_member_id("relais"), Role::Relay).to_file()),
            etab: None,
        };
        self.store.save_establishment(&etab.to_file())?;
        self.store.save_profile(&profile)?;
        self.trust = Some(etab.trust());
        self.etab = Some(etab);
        self.profile = Some(profile);
        self.config_changed();
        self.audit("Établissement créé", etab_name, now_ms());
        Ok(())
    }

    /// De quoi démarrer le relais intégré et y attacher la console ; rien
    /// pour une console jointe au relais d'une autre (RELAIS-7).
    pub fn relay_setup(&self) -> Option<RelaySetup> {
        let p = self.profile.as_ref()?;
        let relay = Identity::from_file(p.relay.as_ref()?).ok()?;
        let cert = &p.console.credential.cert;
        Some(RelaySetup {
            relay,
            trust: self.trust.clone()?,
            console: cert.member.clone(),
            name: if cert.name.is_empty() { p.teacher.clone() } else { cert.name.clone() },
            rights: cert.rights.clone(),
            revocations: self.revocations.clone(),
        })
    }

    /// Rôles de cette console (ROLE-1) : elle n'expose que leurs fonctions
    /// (ROLE-3).
    pub fn rights(&self) -> &[Right] {
        self.profile.as_ref().map(|p| p.console.credential.cert.rights.as_slice()).unwrap_or(&[])
    }

    fn need(&self, right: Right) -> Result<()> {
        ensure!(self.rights().contains(&right), "Cette console n'a pas le rôle {}.", right.label());
        Ok(())
    }

    /// Consigne une action au journal d'audit (AUDIT-1, AUDIT-2) : qui,
    /// quoi, quand, sur quoi, et la séance en cours s'il y en a une.
    fn audit(&mut self, action: &str, target: &str, now: u64) {
        let teacher = self.profile.as_ref().map(|p| p.teacher.clone()).unwrap_or_default();
        self.audit_by(&teacher, action, target, now);
    }

    /// Consigne une action d'une autre console, faite ici en son nom
    /// (RECONF-5).
    fn audit_by(&mut self, who: &str, action: &str, target: &str, now: u64) {
        let teacher = who.to_string();
        let (room, session) = match &self.session {
            Some(s) => (self.room_name(&s.room), s.id.clone()),
            None => (String::new(), String::new()),
        };
        let e = JournalEntry { at_ms: now, teacher, room, session, target: target.into(), action: action.into() };
        if let Err(err) = self.store.append_journal(&e) {
            log::error!("journal d'audit impossible à écrire : {err:#}");
        }
        self.audit.push_front(e);
        self.audit.truncate(AUDIT_SHOWN);
    }

    /// Tout le journal d'audit, en CSV pour un tableur (AUDITC-3).
    pub fn audit_csv(&self) -> Result<String> {
        use chrono::TimeZone;
        self.need(Right::Establishment)?;
        let cell = |v: &str| if v.contains([';', '"', '\n']) { format!("\"{}\"", v.replace('"', "\"\"")) } else { v.to_string() };
        let mut out = String::from("Date;Heure;Qui;Action;Sur;Salle de la séance\n");
        for j in self.store.journal() {
            let t = chrono::Local.timestamp_millis_opt(j.at_ms as i64).single();
            let (date, time) = t.map(|t| (t.format("%Y-%m-%d").to_string(), t.format("%H:%M:%S").to_string())).unwrap_or_default();
            let row = [date, time, cell(&j.teacher), cell(&j.action), cell(&j.target), cell(&j.room)];
            out += &row.join(";");
            out.push('\n');
        }
        Ok(out)
    }

    /// Relie la console au relais ; celle qui le porte lui donne la
    /// configuration de l'établissement (RECONF-6). Les autres consoles
    /// apprennent la séance de celle-ci ; une console jointe s'y retrouve
    /// (MULTI-11).
    pub fn attach(&mut self, link: Box<dyn Link>) {
        self.link = Some(link);
        self.send_config();
        self.announce();
        self.rejoin();
    }

    pub fn take_notices(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.notices)
    }

    fn notice(&mut self, text: impl Into<String>, detail: Option<String>, warning: bool) {
        self.notices.push(Notice { text: text.into(), detail, warning, undo: None });
    }

    fn alert(&mut self, now: u64, member: &str, lost: bool) {
        self.alerts.push_front(Exit { at_ms: now, member: member.into(), lost: lost.then_some(None) });
        self.alerts.truncate(20);
    }

    fn send_raw(&self, m: FromConsole) {
        if let Some(link) = &self.link {
            link.send(&m);
        }
    }

    fn send(&mut self, to: Target, cmd: Command) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        if let Some(link) = &self.link {
            link.send(&FromConsole::Send { id, to, cmd });
        }
        id
    }

    fn send_binary(&self, member: &str, kind: BinKind, payload: &[u8]) {
        if let Some(link) = &self.link {
            link.send_binary(&encode_console_frame(kind, member, payload));
        }
    }

    // --- Messages du relais ---------------------------------------------

    pub fn handle(&mut self, msg: ToConsole, now: u64) {
        match msg {
            ToConsole::Roster { agents } => {
                self.online.clear();
                for a in agents {
                    self.agent_online(a, now);
                }
            }
            ToConsole::Online { agent } => self.agent_online(agent, now),
            ToConsole::Offline { member } => {
                self.online.remove(&member);
                self.apps.remove(&member);
                self.help_sent.remove(&member);
                self.tracks.remove(&member);
                self.update_ids.retain(|_, m| *m != member);
                // Sans droits d'administration, un agent arrêté ne restreint
                // plus rien : la console le signale (MODE-5).
                let restricted = self.session.as_ref().is_some_and(|s| s.members.contains(&member) && Self::restrictions_for(&s.restrictions, &member, now) != Restrictions::default());
                if restricted {
                    self.alert(now, &member, true);
                }
            }
            ToConsole::FromAgent { from, msg: AgentMsg::Ack { id, ok, detail } } if self.update_acked(&from, id, ok, detail.as_deref(), now) => {}
            ToConsole::FromAgent { from, msg: AgentMsg::Ack { id, ok, detail } } => {
                if !ok {
                    self.fetch_refused(&from, id, detail.as_deref());
                } else {
                    self.message_acked(&from, id);
                }
                for p in &mut self.pending {
                    if p.ids.get(&id) == Some(&from) {
                        if ok {
                            p.acked.insert(from.clone());
                        } else {
                            p.refused.push((from.clone(), detail.clone().unwrap_or_default()));
                        }
                    }
                }
            }
            ToConsole::FromAgent { from, msg: AgentMsg::Status { session, screen, web, tp, files, help, share, game, vigil } } => {
                self.vigil_status(&from, vigil);
                self.focus_status(&from, session.as_ref());
                self.agent_status(&from, session, screen, web, game, now);
                self.agent_progress(&from, tp, files);
                self.agent_comm(&from, help, share, now);
            }
            ToConsole::FromAgent { from, msg: AgentMsg::Apps { apps, .. } } => {
                self.apps.insert(from, apps);
            }
            ToConsole::FromAgent { from, msg: AgentMsg::Fetch { file, offset, len } } => {
                if !self.update_fetch(&from, &file, offset, len) && !self.vigil_fetch(&from, &file, offset, len) {
                    self.serve_fetch(&from, &file, offset, len);
                }
            }
            ToConsole::FromAgent { from, msg: AgentMsg::Updating { version, state } } => self.agent_updating(&from, &version, state, now),
            ToConsole::FromAgent { from, msg: AgentMsg::Submit { rendu } } => self.offer_rendu(&from, rendu, now),
            ToConsole::FromAgent { from, msg: AgentMsg::Answer { poll, choices } } => self.answer_poll(&from, &poll, choices, now),
            ToConsole::FromAgent { from, msg: AgentMsg::Say { session, id, text } } => self.student_says(&from, &session, id, text, now),
            ToConsole::FromAgent { from, msg: AgentMsg::Alert { to, alert } } => self.vigil_alert(&from, &to, alert, now),
            ToConsole::Refused { peer, reason } => {
                self.refused.push_front(format!("{peer} : {reason}"));
                self.refused.truncate(10);
                let what = if reason.contains("appairage") || reason.contains("console") { "Connexion refusée" } else { "Connexion d'un poste refusée" };
                self.notice(what, Some(format!("{peer} : {reason}")), true);
            }
            ToConsole::Pair { conn, step } => self.pair_step(conn, step, now),
            ToConsole::Consoles { consoles } => {
                self.consoles = consoles;
                self.consoles_changed(now);
                self.console_versions(now);
            }
            ToConsole::Revoked { revocations } => self.revoked(&revocations),
            ToConsole::Config { config } => self.config_received(&config),
            ToConsole::Edit { from, name, rights, id, edit } => self.remote_edit(from, &name, &rights, id, edit, now),
            ToConsole::Edited { id, error } => self.edited(id, error),
            ToConsole::Peer { from, name, rights, msg } => self.peer(from, &name, &rights, msg, now),
            ToConsole::Update { msg: ConsoleUpdate::Offer { update }, .. } => self.console_update_offered(update, now),
            ToConsole::Update { from, msg } => self.console_update_reply(&from, msg, now),
        }
    }

    /// Un poste se connecte : il est ajouté aux postes de sa salle s'il est
    /// nouveau (SALLE-3), et relié à la séance ouverte dans sa salle
    /// (REJ-1, RESTR-2).
    fn agent_online(&mut self, a: AgentPresence, now: u64) {
        // Seule la console qui tient la configuration numérote les postes et
        // range leur libellé et leur version : toutes les consoles voient
        // ainsi les mêmes numéros (RECONF-6).
        if self.hosts_relay() {
            let mut changed = false;
            if let Some(room) = a.room.as_ref().and_then(|r| self.rooms.iter_mut().find(|x| &x.id == r)) {
                match room.stations.iter_mut().find(|s| s.member == a.member) {
                    Some(s) if s.label != a.info.label => {
                        s.label = a.info.label.clone();
                        changed = true;
                    }
                    Some(_) => {}
                    None => {
                        let number = room.stations.iter().map(|s| s.number).max().unwrap_or(0) + 1;
                        room.stations.push(Station { member: a.member.clone(), number, label: a.info.label.clone(), pos: None, version: None });
                        changed = true;
                    }
                }
            }
            if self.station_version(&a.member, &a.info.version, now) || changed {
                self.config_changed();
            }
        }
        let member = a.member.clone();
        // Un poste d'une version plus ancienne ne rejoint pas la séance : il
        // n'est là que pour sa mise à jour (MAJ-6).
        let in_room = !a.outdated() && self.session.as_ref().is_some_and(|s| a.room.as_ref() == Some(&s.room));
        // Retour d'un poste qui avait perdu la connexion pendant la séance.
        if let Some(e) = self.alerts.iter_mut().find(|e| e.member == member && e.lost == Some(None)) {
            e.lost = Some(Some(now));
        }
        self.online.insert(member.clone(), Online { presence: a, session: None, screen: ScreenState::Off, web: WebState::Off, help: None, share: ShareState::Off, game: None, vigil: None });
        self.help_sent.remove(&member);
        // Le module de vigilance activé (SENS-12), d'abord : le poste sait à
        // qui envoyer ses alertes avant la séance.
        if self.vigil.is_some() {
            self.send_vigil(Some(std::slice::from_ref(&member)));
        }
        if in_room {
            let to = Target::Members(vec![member.clone()]);
            self.send_session(to.clone(), now);
            if self.screens_wanted() {
                self.send(to.clone(), Command::Screens { on: true });
            }
            // Le poste réapplique les restrictions de la séance (RESTR-3),
            // et retrouve son TP, ses fichiers et le sondage (TP-2, TP-3,
            // DISTRIB-4).
            let cmds = [self.restrict_cmd(&member, now), self.tp_cmd(&member), self.files_cmd(&member), self.poll_cmd(&member, now)];
            for cmd in cmds.into_iter().flatten() {
                self.send(to.clone(), cmd);
            }
            // Puis sa conversation, la diffusion en cours et les messages
            // qu'il n'a pas reçus (CHAT-1, DIFF-1, MSG-5).
            self.comm_resync(&member, now);
        }
    }

    fn agent_status(&mut self, from: &str, session: Option<SessionId>, screen: ScreenState, web: WebState, game: Option<GameHint>, now: u64) {
        let Some(o) = self.online.get_mut(from) else { return };
        let session = if o.presence.outdated() { None } else { session };
        o.session = session.clone();
        o.screen = screen;
        // Une indication ne vaut que dans une séance (CLASS-8).
        o.game = game.filter(|_| session.is_some());
        let escaped = web == WebState::Escaped && o.web != WebState::Escaped;
        o.web = web;
        // L'élève a coupé le filtrage de sa session : la console le dit
        // plutôt que de le masquer (MODE-3).
        if escaped {
            let name = self.station_name(from);
            self.alert(now, from, false);
            self.notice(
                format!("{} : sorti du filtrage web", capitalize(&name)),
                Some("Le réglage posé par Surveo a été modifié sur le poste. Réappliquez le filtrage pour le rétablir.".into()),
                true,
            );
        }
        let current = self.session.as_ref().map(|s| s.id.clone());
        match &session {
            Some(sid) if Some(sid) == current.as_ref() => {
                let s = self.session.as_mut().expect("séance ouverte");
                if s.members.insert(from.to_string()) {
                    self.save_session();
                }
            }
            // Séance de cette console terminée pendant que le poste était
            // injoignable : il y revient maintenant à son état d'origine. La
            // séance d'une autre console ne la regarde pas (MULTI-5).
            Some(sid) if self.archive.sessions.iter().any(|a| &a.id == sid) => {
                let sid = sid.clone();
                self.send(Target::Members(vec![from.to_string()]), Command::EndSession { session: sid });
            }
            _ => {}
        }
        if let Some(c) = &mut self.closure {
            if session.as_ref() != Some(&c.session) {
                if let Some(e) = c.entries.get_mut(from) {
                    *e = Restore::Restored;
                }
            }
        }
    }

    // --- Salles et plans (SALLE-1 à SALLE-3) ----------------------------
    //
    // Ils font partie de la configuration de l'établissement : chaque geste
    // est une modification de la configuration (RECONF-7, [`config`]).

    /// Crée une salle et la choisit (SALLE-2) ; rôle technicien.
    pub fn create_room(&mut self, name: &str, cols: u8, rows: u8) -> Result<RoomId> {
        let id = random_id();
        self.edit(ConfigEdit::CreateRoom { room: id.clone(), name: name.trim().into(), cols, rows })?;
        if self.hosts_relay() {
            self.room = Some(id.clone());
        } else {
            // Choisie dès que la configuration qui la porte arrive.
            self.awaited_room = Some(id.clone());
        }
        Ok(id)
    }

    pub fn select_room(&mut self, id: &str) -> Result<()> {
        ensure!(self.rooms.iter().any(|r| r.id == id), "Salle inconnue.");
        self.room = Some(id.into());
        Ok(())
    }

    /// Change la taille du plan ; les postes qui n'y tiennent plus
    /// retournent dans « postes à placer ». Rôle technicien.
    pub fn resize_room(&mut self, cols: u8, rows: u8) -> Result<()> {
        let room = self.current_room()?;
        self.edit(ConfigEdit::ResizeRoom { room, cols, rows })
    }

    /// Place un poste sur le plan (SALLE-3). Si la place est prise, les
    /// deux postes échangent leurs places.
    pub fn place(&mut self, member: &str, pos: Pos) -> Result<()> {
        let room = self.current_room()?;
        self.edit(ConfigEdit::Place { room, member: member.into(), col: pos.col, row: pos.row })
    }

    pub fn unplace(&mut self, member: &str) -> Result<()> {
        let room = self.current_room()?;
        self.edit(ConfigEdit::Unplace { room, member: member.into() })
    }

    fn current_room(&self) -> Result<RoomId> {
        let id = self.room.clone().ok_or_else(|| anyhow!("Choisissez d'abord une salle."))?;
        ensure!(self.rooms.iter().any(|r| r.id == id), "Salle inconnue.");
        Ok(id)
    }

    // --- Séance (SEANCE-1 à SEANCE-6) -----------------------------------

    /// Ouvre une séance dans la salle choisie, jusqu'à `end_ms` (SEANCE-1).
    pub fn open_session(&mut self, end_ms: u64, now: u64) -> Result<()> {
        let teacher = self.profile.as_ref().map(|p| p.teacher.clone()).ok_or_else(|| anyhow!("Console non configurée."))?;
        if let Some(s) = &self.session {
            bail!("Une séance est déjà ouverte en {}.", self.room_name(&s.room));
        }
        ensure!(self.joined.is_none(), "Quittez d'abord la séance à laquelle cette console est jointe.");
        ensure!(!self.relay_newer, "Cette console doit d'abord être mise à jour : la console qui porte le relais est d'une version plus récente.");
        let room = self.room.clone().ok_or_else(|| anyhow!("Choisissez d'abord une salle."))?;
        ensure!(self.elsewhere_in(&room).is_none(), "Une séance est déjà ouverte dans cette salle par une autre console.");
        ensure!(end_ms > now + 60_000, "L'heure de fin doit être dans le futur.");
        ensure!(
            end_ms <= now + MAX_DURATION_MS,
            "Une séance ne peut pas dépasser {} h, prolongations comprises.",
            MAX_DURATION_MS / 3_600_000
        );
        self.session = Some(Session {
            id: random_id(),
            room: room.clone(),
            teacher,
            opened_at_ms: now,
            end_ms,
            screens: false,
            games_off: false,
            members: BTreeSet::new(),
            restrictions: SessionRestrictions::default(),
            tps: vec![],
            tp: Default::default(),
            files: vec![],
            poll: None,
            messages: vec![],
            chat: vec![],
            help: vec![],
            help_taken: BTreeSet::new(),
            cast: None,
        });
        self.closure = None;
        self.alerts.clear();
        self.undo = None;
        self.progress.clear();
        self.received.clear();
        self.comm_clear();
        self.save_session();
        self.archive_session(now);
        let name = self.room_name(&room);
        self.audit("Séance ouverte", &name, now);
        self.send_session(Target::Room(room), now);
        self.announce();
        Ok(())
    }

    /// Nouvelle heure de fin : prolongation (SEANCE-3) ou retour en arrière
    /// par « Annuler » (RETOUR-3), dans la limite de la durée maximale
    /// (SEANCE-4).
    pub fn set_end(&mut self, end_ms: u64, now: u64) -> Result<()> {
        let s = self.session.as_mut().ok_or_else(|| anyhow!("Aucune séance ouverte."))?;
        ensure!(end_ms > now, "L'heure de fin doit être dans le futur.");
        ensure!(
            end_ms <= s.opened_at_ms + MAX_DURATION_MS,
            "Une séance ne peut pas dépasser {} h, prolongations comprises.",
            MAX_DURATION_MS / 3_600_000
        );
        s.end_ms = end_ms;
        // Le mode examen s'arrête au plus tard à la fin de la séance (EXAM-3).
        let clamped = match &mut s.restrictions.exam {
            Some(e) if e.end_ms > end_ms => {
                e.end_ms = end_ms;
                true
            }
            _ => false,
        };
        let room = s.room.clone();
        self.save_session();
        self.send_session(Target::Room(room), now);
        if clamped {
            self.resend_restrictions(now);
        }
        Ok(())
    }

    /// Clôture (SEANCE-5) ou fin d'elle-même (SEANCE-6) : les postes
    /// reviennent à leur état d'origine ; le récapitulatif dit lesquels
    /// l'ont confirmé et lesquels étaient injoignables (RESTR-5).
    pub fn close_session(&mut self, now: u64, auto: bool) -> Result<()> {
        let s = self.session.take().ok_or_else(|| anyhow!("Aucune séance ouverte."))?;
        self.save_session();
        self.announce_end(&s);
        let mut members = s.members.clone();
        members.extend(self.online.iter().filter(|(_, o)| o.session.as_ref() == Some(&s.id)).map(|(m, _)| m.clone()));
        let entries = members
            .into_iter()
            .map(|m| {
                let state = if self.online.contains_key(&m) { Restore::Pending } else { Restore::Unreachable };
                (m, state)
            })
            .collect();
        self.send(Target::Room(s.room.clone()), Command::EndSession { session: s.id.clone() });
        self.closure = Some(Closure {
            session: s.id,
            ended_at_ms: now,
            auto,
            restore_by_ms: s.end_ms + MARGIN_MS,
            deadline_ms: now + ACK_TIMEOUT_MS,
            entries,
        });
        if auto {
            self.notice("La séance s'est terminée d'elle-même", Some("L'heure de fin prévue et sa marge sont passées.".into()), false);
        }
        let name = self.room_name(&s.room);
        self.audit(if auto { "Séance terminée d'elle-même" } else { "Séance clôturée" }, &name, now);
        // Les fichiers distribués ne servent plus ; les rendus en route
        // continuent d'arriver (RENDU-3). Conversations, demandes d'aide et
        // diffusion disparaissent avec la séance (CHAT-6, DIFF-5).
        self.sweep_blobs();
        self.comm_clear();
        Ok(())
    }

    /// Afficher ou masquer les écrans (AFF-4), pour cette console seule :
    /// les postes envoient leurs miniatures tant qu'une console de la
    /// séance les affiche (MULTI-7).
    pub fn set_screens(&mut self, on: bool) -> Result<()> {
        if self.joined.is_some() {
            return self.guest_screens(on);
        }
        let s = self.session.as_mut().ok_or_else(|| anyhow!("Les écrans ne s'affichent que pendant une séance."))?;
        s.screens = on;
        self.save_session();
        self.send_screens();
        Ok(())
    }

    /// Séance d'une autre console où se trouve un poste de cette salle
    /// (MULTI-5).
    fn elsewhere_in(&self, room: &str) -> Option<&SessionId> {
        self.online.values().filter(|o| o.presence.room.as_deref() == Some(room)).find_map(|o| o.session.as_ref().filter(|s| self.elsewhere(s)))
    }

    /// Séance que cette console n'a pas ouverte, et à laquelle elle n'est
    /// pas jointe.
    fn elsewhere(&self, session: &SessionId) -> bool {
        self.current_session() != Some(session) && !self.archive.sessions.iter().any(|a| &a.id == session)
    }

    fn send_session(&mut self, to: Target, now: u64) {
        let Some(s) = &self.session else { return };
        let info = SessionInfo {
            id: s.id.clone(),
            room: Some(s.room.clone()),
            teacher: s.teacher.clone(),
            remaining_ms: s.end_ms.saturating_sub(now),
            margin_ms: MARGIN_MS,
            with: self.guest_names(),
            games: !self.games_off && !s.games_off,
        };
        self.send(to, Command::Session { session: info });
    }

    fn save_session(&mut self) {
        if let Err(e) = self.store.save_session(self.session.as_ref()) {
            log::error!("enregistrement de la séance impossible : {e:#}");
        }
    }

    // --- Restrictions (SPEC.md, chap. 2) -----------------------------------

    /// Restrictions d'un poste dans la séance, telles que le poste les
    /// reçoit : la valeur de sa sélection, sinon celle de la salle.
    fn restrictions_for(r: &SessionRestrictions, member: &str, now: u64) -> Restrictions {
        Restrictions {
            pause: r.pause.get(member).clone(),
            web: r.web.get(member).clone(),
            banned_apps: r.apps.get(member).clone(),
            exam: r.exam.as_ref().filter(|e| e.end_ms > now).map(|e| Exam { remaining_ms: e.end_ms - now, sites: e.sites.clone() }),
        }
    }

    fn restrict_cmd(&self, member: &str, now: u64) -> Option<Command> {
        let s = self.session.as_ref()?;
        Some(Command::Restrict { session: s.id.clone(), restrictions: Self::restrictions_for(&s.restrictions, member, now) })
    }

    /// Postes visés par une action de la séance : la sélection, ou sans
    /// sélection les postes de la salle présents ou entrés dans la séance
    /// (SEL-2).
    fn session_targets(&self, members: &[MemberId]) -> Vec<MemberId> {
        let Some(s) = &self.session else { return vec![] };
        if !members.is_empty() {
            return members.to_vec();
        }
        let mut all: BTreeSet<MemberId> = s.members.clone();
        all.extend(self.online.iter().filter(|(_, o)| o.presence.room.as_ref() == Some(&s.room) && !o.presence.outdated()).map(|(m, _)| m.clone()));
        all.into_iter().collect()
    }

    /// Applique un changement des restrictions de la séance, l'envoie aux
    /// postes concernés et le consigne (MAIT-2, MAIT-4) ; l'action peut
    /// être annulée (RETOUR-3).
    fn restrict(&mut self, label: String, members: &[MemberId], now: u64, change: impl FnOnce(&mut SessionRestrictions)) -> Result<()> {
        let s = self.session.as_mut().ok_or_else(|| anyhow!("Les restrictions ne s'appliquent que pendant une séance."))?;
        let before = s.restrictions.clone();
        change(&mut s.restrictions);
        let undo = self.next_id;
        self.next_id += 1;
        self.undo = Some((undo, before));
        self.save_session();
        self.journal(&label, members, now);
        let targets = self.session_targets(members);
        self.send_restrictions(label, targets, now, Some(undo));
        Ok(())
    }

    fn send_restrictions(&mut self, label: String, targets: Vec<MemberId>, now: u64, undo: Option<u64>) {
        let mut p = Pending::new(label, now + ACK_TIMEOUT_MS);
        p.deferred = true;
        p.undo = undo;
        for m in targets {
            match self.restrict_cmd(&m, now) {
                Some(cmd) if self.online.contains_key(&m) => {
                    let id = self.send(Target::Members(vec![m.clone()]), cmd);
                    p.ids.insert(id, m);
                }
                _ => p.offline.push(m),
            }
        }
        self.pending.push(p);
    }

    /// Renvoie leurs restrictions à tous les postes de la séance, sans
    /// retour à l'enseignant.
    fn resend_restrictions(&mut self, now: u64) {
        for m in self.session_targets(&[]) {
            if self.online.contains_key(&m) {
                if let Some(cmd) = self.restrict_cmd(&m, now) {
                    self.send(Target::Members(vec![m]), cmd);
                }
            }
        }
    }

    /// Consigne une restriction (MAIT-4).
    fn journal(&mut self, action: &str, members: &[MemberId], now: u64) {
        if self.session.is_none() {
            return;
        }
        let target = if members.is_empty() {
            "toute la salle".to_string()
        } else {
            members.iter().map(|m| self.station_name(m)).collect::<Vec<_>>().join(", ")
        };
        self.audit(action, &target, now);
    }

    /// Met en pause l'écran des postes, avec un message, ou la lève
    /// (`None`) (ECRAN-1 à ECRAN-3). Un message vide donne le message par
    /// défaut (ECRAN-2).
    pub fn set_pause(&mut self, members: &[MemberId], message: Option<String>, now: u64) -> Result<()> {
        let teacher = self.session.as_ref().map(|s| s.teacher.clone()).unwrap_or_default();
        let message = message.map(|m| m.trim().to_string()).map(|m| if m.is_empty() { format!("Écran mis en pause par {teacher}.") } else { m });
        let label = if message.is_some() { "Écran mis en pause" } else { "Écran repris" };
        self.restrict(label.into(), members, now, |r| r.pause.set(members, message))
    }

    /// Filtrage web des postes, ou sa levée (`None`) (WEB-1, WEB-3).
    pub fn set_web(&mut self, members: &[MemberId], policy: Option<WebPolicy>, now: u64) -> Result<()> {
        let policy = match policy {
            Some(WebPolicy::Allow { sites }) => Some(WebPolicy::Allow { sites: sites_list(&sites)? }),
            Some(WebPolicy::Block { sites }) => Some(WebPolicy::Block { sites: sites_list(&sites)? }),
            other => other,
        };
        let label = match &policy {
            None => "Filtrage web levé".to_string(),
            Some(WebPolicy::Allow { sites }) => format!("Filtrage web : liste d'autorisation ({})", sites_text(sites)),
            Some(WebPolicy::Block { sites }) => format!("Filtrage web : liste de blocage ({})", sites_text(sites)),
            Some(WebPolicy::All) => "Filtrage web : tout bloquer".to_string(),
        };
        self.restrict(label, members, now, |r| r.web.set(members, policy))
    }

    /// Applications interdites des postes ; une liste vide lève
    /// l'interdiction (APP-2, APP-5).
    pub fn set_banned_apps(&mut self, members: &[MemberId], apps: Vec<String>, now: u64) -> Result<()> {
        let apps = names_list(&apps);
        let label = if apps.is_empty() { "Applications interdites levées".to_string() } else { format!("Applications interdites : {}", apps.join(", ")) };
        self.restrict(label, members, now, |r| r.apps.set(members, apps))
    }

    /// Passe la séance en mode examen jusqu'à `end_ms`, avec sa liste
    /// d'autorisation, ou en sort (`None`) (EXAM-1 à EXAM-3).
    pub fn set_exam(&mut self, exam: Option<(u64, Vec<String>)>, now: u64) -> Result<()> {
        let s = self.session.as_ref().ok_or_else(|| anyhow!("Le mode examen n'existe que pendant une séance."))?;
        let exam = match exam {
            Some((end_ms, sites)) => {
                ensure!(end_ms > now + 60_000, "L'heure de fin de l'examen doit être dans le futur.");
                ensure!(end_ms <= s.end_ms, "Le mode examen s'arrête au plus tard à la fin de la séance.");
                let sites: Vec<String> = sites.iter().map(|x| normalize_site(x).ok_or_else(|| anyhow!("« {} » n'est pas un nom de site.", x.trim()))).collect::<Result<_>>()?;
                Some(ExamState { end_ms, sites: dedup(sites) })
            }
            None => None,
        };
        let label = match (&exam, s.restrictions.exam.is_some()) {
            (None, _) => "Mode examen désactivé",
            (Some(_), false) => "Mode examen activé",
            (Some(_), true) => "Mode examen modifié",
        };
        self.restrict(label.into(), &[], now, |r| r.exam = exam)
    }

    /// « Annuler » la dernière restriction (RETOUR-3).
    pub fn undo(&mut self, id: u64, now: u64) -> Result<()> {
        let (last, before) = self.undo.take().ok_or_else(|| anyhow!("Il n'y a plus rien à annuler."))?;
        if last != id {
            self.undo = Some((last, before));
            bail!("Une autre action a eu lieu depuis : celle-ci ne peut plus être annulée.");
        }
        let s = self.session.as_mut().ok_or_else(|| anyhow!("Aucune séance ouverte."))?;
        s.restrictions = before;
        self.save_session();
        self.journal("Annulation de la dernière restriction", &[], now);
        let targets = self.session_targets(&[]);
        self.send_restrictions("Action annulée".into(), targets, now, None);
        Ok(())
    }

    /// Demande à un poste ses applications ouvertes (APP-1).
    pub fn list_apps(&mut self, member: &str) -> Result<()> {
        ensure!(self.online.get(member).is_some_and(|o| o.session.is_some()), "Ce poste n'est pas dans la séance.");
        self.send(Target::Members(vec![member.into()]), Command::ListApps);
        Ok(())
    }

    /// Ferme une application d'un poste ; l'élève en est prévenu (APP-1).
    pub fn close_app(&mut self, member: &str, app: &str, now: u64) -> Result<()> {
        ensure!(self.online.get(member).is_some_and(|o| o.session.is_some()), "Ce poste n'est pas dans la séance.");
        let name = self.apps.get(member).and_then(|l| l.iter().find(|a| a.id == app)).map(|a| a.name.clone()).unwrap_or_else(|| app.into());
        let station = self.station_name(member);
        self.journal(&format!("Application fermée : {name}"), &[member.to_string()], now);
        let mut p = Pending::new(format!("Fermer {name}"), now + ACK_TIMEOUT_MS);
        p.done_text = Some(format!("{name} fermée sur le {station}"));
        let id = self.send(Target::Members(vec![member.into()]), Command::CloseApp { app: app.into() });
        p.ids.insert(id, member.into());
        self.pending.push(p);
        if let Some(l) = self.apps.get_mut(member) {
            l.retain(|a| a.id != app);
        }
        Ok(())
    }

    // --- Listes de l'enseignant (WEB-4, APP-4) -----------------------------

    /// Enregistre une liste de sites ; une liste du même nom est remplacée.
    pub fn save_site_list(&mut self, name: &str, sites: &[String]) -> Result<()> {
        let name = name.trim();
        ensure!(!name.is_empty(), "Donnez un nom à la liste.");
        let sites = sites_list(sites)?;
        self.lists.sites.retain(|l| l.name.to_lowercase() != name.to_lowercase());
        self.lists.sites.push(SiteList { name: name.into(), sites });
        self.lists.sites.sort_by_key(|l| l.name.to_lowercase());
        self.save_lists();
        Ok(())
    }

    pub fn delete_site_list(&mut self, name: &str) {
        self.lists.sites.retain(|l| l.name != name);
        self.save_lists();
    }

    pub fn save_app_list(&mut self, name: &str, apps: &[String]) -> Result<()> {
        let name = name.trim();
        ensure!(!name.is_empty(), "Donnez un nom à la liste.");
        let apps = names_list(apps);
        ensure!(!apps.is_empty(), "La liste ne nomme aucune application.");
        self.lists.apps.retain(|l| l.name.to_lowercase() != name.to_lowercase());
        self.lists.apps.push(AppList { name: name.into(), apps });
        self.lists.apps.sort_by_key(|l| l.name.to_lowercase());
        self.save_lists();
        Ok(())
    }

    pub fn delete_app_list(&mut self, name: &str) {
        self.lists.apps.retain(|l| l.name != name);
        self.save_lists();
    }

    fn save_lists(&mut self) {
        if let Err(e) = self.store.save_lists(&self.lists) {
            log::error!("enregistrement des listes impossible : {e:#}");
            self.notice("Les listes n'ont pas pu être enregistrées", Some(format!("{e:#}")), true);
        }
    }

    // --- Actions sur les postes ------------------------------------------

    /// « Identifier » (SALLE-4) : chaque poste affiche le numéro de sa
    /// tuile. Sans sélection, toute la salle.
    pub fn identify(&mut self, members: &[MemberId], now: u64) -> Result<()> {
        let id = self.current_room()?;
        let room = self.rooms.iter().find(|r| r.id == id).expect("salle choisie");
        let targets: Vec<(MemberId, u16)> = room
            .stations
            .iter()
            .filter(|s| members.is_empty() || members.contains(&s.member))
            .map(|s| (s.member.clone(), s.number))
            .collect();
        ensure!(!targets.is_empty(), "Aucun poste dans cette salle.");
        let mut p = Pending::new("Identifier", now + ACK_TIMEOUT_MS);
        for (member, number) in targets {
            if self.online.contains_key(&member) {
                let id = self.send(
                    Target::Members(vec![member.clone()]),
                    Command::Identify { number: format!("{number:02}"), seconds: IDENTIFY_SECONDS },
                );
                p.ids.insert(id, member);
            } else {
                p.offline.push(member);
            }
        }
        self.pending.push(p);
        Ok(())
    }

    /// Échéances : fin de la séance d'elle-même (SEANCE-6), retours
    /// d'action (RETOUR-1), postes injoignables à la clôture (RESTR-5).
    /// Rend `true` si l'affichage a changé.
    pub fn tick(&mut self, now: u64) -> bool {
        let mut changed = false;
        if self.session.as_ref().is_some_and(|s| now >= s.end_ms + MARGIN_MS) {
            let _ = self.close_session(now, true);
            changed = true;
        }
        // Fin du mode examen à son heure (EXAM-3) ; les postes la
        // connaissent aussi et n'attendent pas la console.
        if let Some(s) = self.session.as_mut() {
            if s.restrictions.exam.as_ref().is_some_and(|e| now >= e.end_ms) {
                s.restrictions.exam = None;
                self.save_session();
                self.resend_restrictions(now);
                self.notice("Le mode examen est terminé", Some("Son heure de fin est atteinte.".into()), false);
                changed = true;
            }
        }
        changed |= self.poll_tick(now);
        self.push_state(false);
        changed |= self.pairing_tick(now);
        self.focus_tick(now);
        self.rendus_tick(now);
        self.offer_updates(now);
        self.offer_console_updates(now);
        self.self_update_tick(now);
        let (done, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending)
            .into_iter()
            .partition(|p| now >= p.deadline_ms || p.ids.values().all(|m| p.acked.contains(m) || p.refused.iter().any(|(r, _)| r == m)));
        self.pending = waiting;
        for p in done {
            let n = self.report(&p);
            match &p.guest {
                Some(g) => self.report_to_guest(g, n),
                None => {
                    self.notices.push(n);
                    changed = true;
                }
            }
        }
        if let Some(c) = &mut self.closure {
            if now >= c.deadline_ms && c.entries.values().any(|e| *e == Restore::Pending) {
                for e in c.entries.values_mut() {
                    if *e == Restore::Pending {
                        *e = Restore::Unreachable;
                    }
                }
                changed = true;
            }
        }
        changed
    }

    /// Retour poste par poste d'une action (RETOUR-1) :
    /// « Envoyé à 23 postes · 1 injoignable (poste 07) ».
    fn report(&self, p: &Pending) -> Notice {
        let unreachable: Vec<&MemberId> = p
            .offline
            .iter()
            .chain(p.ids.values().filter(|m| !p.acked.contains(*m) && !p.refused.iter().any(|(r, _)| r == *m)))
            .collect();
        let detail = (!p.refused.is_empty()).then(|| {
            p.refused.iter().map(|(m, why)| format!("{} : {why}", self.station_name(m))).collect::<Vec<_>>().join(" · ")
        });
        let warning = !unreachable.is_empty() || !p.refused.is_empty();
        if let (Some(done), false) = (&p.done_text, warning) {
            return Notice { text: done.clone(), detail: None, warning, undo: p.undo };
        }
        let mut text = format!("{} : envoyé à {}", p.label, plural(p.acked.len(), "poste"));
        if !unreachable.is_empty() {
            let mut names: Vec<String> = unreachable.iter().map(|m| self.station_name(m)).collect();
            names.sort();
            if p.deferred {
                text += &format!(" · {} en attente ({}), {}", unreachable.len(), names.join(", "), p.later);
            } else {
                text += &format!(" · {} ({})", plural(unreachable.len(), "injoignable"), names.join(", "));
            }
        }
        Notice { text, detail, warning, undo: p.undo }
    }

    /// Libellé d'un poste (nom de l'ordinateur), sinon son identifiant.
    fn station_label(&self, member: &str) -> String {
        self.rooms.iter().flat_map(|r| &r.stations).find(|s| s.member == member).map(|s| s.label.clone()).unwrap_or_else(|| member.to_string())
    }

    /// « poste 07 », ou le libellé d'un poste hors des salles connues.
    fn station_name(&self, member: &str) -> String {
        self.rooms
            .iter()
            .flat_map(|r| &r.stations)
            .find(|s| s.member == member)
            .map(|s| format!("poste {:02}", s.number))
            .unwrap_or_else(|| member.to_string())
    }

    fn room_name(&self, id: &str) -> String {
        self.rooms.iter().find(|r| r.id == id).map(|r| r.name.clone()).unwrap_or_else(|| id.into())
    }

    /// Paquet de rattachement d'une salle (INST-3), avec les adresses
    /// actuelles du relais intégré ; son export est consigné (ROLE-5).
    pub fn export_package(&mut self, room_id: &str, now: u64) -> Result<surveo_identity::Package> {
        let p = self.package(room_id)?;
        self.audit("Paquet d'installation enregistré", &p.room_name, now);
        Ok(p)
    }

    /// Seule une console qui détient la clé d'établissement signe un
    /// paquet (PAIR-10).
    pub fn package(&self, room_id: &str) -> Result<surveo_identity::Package> {
        let etab = self.etab.as_ref().ok_or_else(|| anyhow!("Seule une console qui détient la clé d'établissement prépare les paquets d'installation."))?;
        let room = self.rooms.iter().find(|r| r.id == room_id).ok_or_else(|| anyhow!("Salle inconnue."))?;
        Ok(etab.package(&room.id, &room.name, PosteKind::Salle, self.relay_addresses()))
    }

    pub fn room_name_of(&self, room_id: &str) -> Option<String> {
        self.rooms.iter().find(|r| r.id == room_id).map(|r| r.name.clone())
    }

    // --- Vue -------------------------------------------------------------

    /// Plan d'une salle et ses postes (SALLE-1, AFF-2).
    fn room_view(&self, id: &str) -> Option<RoomView> {
        let session_id = self.current_session().cloned();
        self.rooms.iter().find(|r| r.id == id).map(|r| RoomView {
            id: r.id.clone(),
            name: r.name.clone(),
            cols: r.cols,
            rows: r.rows,
            stations: r
                .stations
                .iter()
                .map(|s| {
                    let o = self.online.get(&s.member);
                    let update = self.station_update(&s.member);
                    let state = match o {
                        None => StationState::Off,
                        Some(o) if o.session.is_some() && o.session == session_id => StationState::InSession,
                        Some(o) if o.session.as_ref().is_some_and(|x| self.elsewhere(x)) => StationState::Elsewhere,
                        Some(_) => StationState::On,
                    };
                    let r = self.session.as_ref().filter(|x| x.room == r.id).map(|x| &x.restrictions);
                    StationView {
                        member: s.member.clone(),
                        number: format!("{:02}", s.number),
                        label: s.label.clone(),
                        pos: s.pos,
                        state,
                        screen: o.map(|o| o.screen.clone()).unwrap_or_default(),
                        os: o.map(|o| o.presence.info.os.clone()),
                        kind: o.map(|o| o.presence.info.kind),
                        mode: o.map(|o| o.presence.info.mode),
                        pause: r.and_then(|r| r.pause.get(&s.member).clone()),
                        web: r.and_then(|r| r.web.get(&s.member).clone()),
                        banned_apps: r.map(|r| r.apps.get(&s.member).clone()).unwrap_or_default(),
                        web_state: o.map(|o| o.web.clone()).unwrap_or_default(),
                        apps: self.apps.get(&s.member).cloned(),
                        tp: self.station_tp(&s.member),
                        files_total: self.station_files(&s.member).0,
                        files_received: self.station_files(&s.member).1,
                        answered: self.station_answered(&s.member),
                        help: self.station_help(&s.member),
                        unread: self.unread.get(&s.member).copied().unwrap_or(0),
                        sharing: self.session.as_ref().and_then(|x| x.cast.as_ref()).is_some_and(|c| c.source.as_deref() == Some(s.member.as_str())),
                        game: o.filter(|_| state == StationState::InSession).and_then(|o| o.game.clone()),
                        version: o.map(|o| o.presence.info.version.clone()).or_else(|| s.version.clone()),
                        outdated: o.is_some_and(|o| o.presence.outdated()),
                        update: update.as_ref().map(|u| u.0.clone()),
                        update_warning: update.is_some_and(|u| u.1),
                    }
                })
                .collect(),
        })
    }

    /// La séance de cette console (SEANCE-1).
    fn session_view(&self) -> Option<SessionView> {
        self.session.as_ref().map(|s| SessionView {
            id: s.id.clone(),
            room_id: s.room.clone(),
            room_name: self.room_name(&s.room),
            teacher: s.teacher.clone(),
            opened_at_ms: s.opened_at_ms,
            end_ms: s.end_ms,
            max_end_ms: s.opened_at_ms + MAX_DURATION_MS,
            margin_ms: MARGIN_MS,
            screens_on: s.screens,
            games: !s.games_off,
            pause_all: s.restrictions.pause.all.clone(),
            web_all: s.restrictions.web.all.clone(),
            apps_all: s.restrictions.apps.all.clone(),
            exam: s.restrictions.exam.as_ref().map(|e| ExamView { end_ms: e.end_ms, sites: e.sites.clone() }),
            tps: self.tps_view(),
            files: self.distributions_view(),
            poll: self.poll_view(),
            help: self.help_view(),
            chats: self.chats_view(),
            messages: self.messages_view(),
            cast: self.cast_view(),
            focus: self.focused().cloned(),
            lead: None,
            guests: self.guests_view(),
        })
    }


    pub fn view(&self) -> ConsoleView {
        let setup = match (&self.trust, &self.profile) {
            (Some(t), Some(p)) => Some(SetupView {
                etab_name: t.public.name.clone(),
                teacher: p.teacher.clone(),
                rights: p.console.credential.cert.rights.clone(),
                version: CONSOLE_VERSION.into(),
                holds_key: self.holds_key(),
                hosts_relay: self.hosts_relay(),
            }),
            _ => None,
        };
        let mut room = self.room.as_ref().and_then(|id| self.room_view(id));
        // Séance d'une autre console à laquelle celle-ci est jointe : ce qu'en
        // dit la responsable (MULTI-7).
        if let Some(r) = room.as_mut().filter(|r| self.joined.as_ref().is_some_and(|j| j.room_id() == r.id)) {
            r.stations = std::mem::take(&mut r.stations).into_iter().map(|st| self.joined_station(st)).collect();
        }
        let session = self.session_view().or_else(|| self.joined_view());
        let closure = self.closure.as_ref().map(|c| {
            let names = |st: Restore| -> Vec<String> {
                c.entries.iter().filter(|(_, e)| **e == st).map(|(m, _)| self.station_name(m)).collect()
            };
            ClosureView {
                ended_at_ms: c.ended_at_ms,
                auto: c.auto,
                restore_by_ms: c.restore_by_ms,
                restored: names(Restore::Restored),
                pending: names(Restore::Pending),
                unreachable: names(Restore::Unreachable),
            }
        });
        ConsoleView {
            setup,
            joinable: self.joinable_view(),
            relay: self.relay.clone(),
            rooms: self
                .rooms
                .iter()
                .map(|r| RoomSummary { id: r.id.clone(), name: r.name.clone(), stations: r.stations.len() as u32 })
                .collect(),
            room,
            session,
            closure,
            refused: self.refused.iter().cloned().collect(),
            alerts: self
                .alerts
                .iter()
                .map(|e| {
                    let name = self.station_name(&e.member);
                    let (until_ms, text) = match e.lost {
                        None => (None, format!("{name} : le filtrage web a été coupé sur le poste.")),
                        Some(None) => (None, format!("{name} : connexion perdue. Si l'agent a été arrêté, ses restrictions ne s'appliquent plus.")),
                        Some(Some(t)) => (
                            Some(t),
                            format!("{name} : connexion perdue, puis revenu. Si l'agent avait été arrêté, ses restrictions ne s'appliquaient plus entre-temps."),
                        ),
                    };
                    Alert { at_ms: e.at_ms, until_ms, text }
                })
                .collect(),
            lists: self.lists.clone(),
            common_lists: self.common.clone(),
            config: self.config_view(),
            library: self.library.clone(),
            rendus_dir: self.store.rendus.display().to_string(),
            limits: Limits {
                default_duration_ms: DEFAULT_DURATION_MS,
                max_duration_ms: MAX_DURATION_MS,
                margin_ms: MARGIN_MS,
                extend_step_ms: EXTEND_STEP_MS,
            },
            updates: self.rights().contains(&Right::Technician).then(|| self.updates_view()),
            consoles: self.rights().contains(&Right::Establishment).then(|| self.consoles_view()),
            audit: self.rights().contains(&Right::Establishment).then(|| {
                self.audit
                    .iter()
                    .map(|j| AuditView { at_ms: j.at_ms, who: j.teacher.clone(), action: j.action.clone(), target: j.target.clone(), room: j.room.clone() })
                    .collect()
            }),
            console_update: self.self_update_view(),
            vigil: self.rights().contains(&Right::Establishment).then(|| self.vigil_view()),
            vigil_alerts: self.vigil_alerts_view(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use surveo_identity::pairing::{new_key, Exchange, PairGrant, PairRequest};

    /// Ce que le moteur envoie : commandes, et trames binaires à part.
    #[derive(Clone, Default)]
    pub(super) struct Recorder(pub(super) Arc<Mutex<Vec<FromConsole>>>, pub(super) Arc<Mutex<Vec<Vec<u8>>>>);

    impl Link for Recorder {
        fn send(&self, m: &FromConsole) {
            self.0.lock().unwrap().push(m.clone());
        }
        fn send_binary(&self, frame: &[u8]) {
            self.1.lock().unwrap().push(frame.to_vec());
        }
    }

    impl Recorder {
        /// Commandes aux postes envoyées depuis la dernière fois.
        pub(super) fn take(&self) -> Vec<(Target, Command)> {
            self.ids_to().into_iter().map(|(_, to, cmd)| (to, cmd)).collect()
        }
        pub(super) fn ids(&self) -> Vec<(u64, Command)> {
            self.ids_to().into_iter().map(|(id, _, cmd)| (id, cmd)).collect()
        }
        pub(super) fn ids_to(&self) -> Vec<(u64, Target, Command)> {
            self.raw()
                .into_iter()
                .filter_map(|m| match m {
                    FromConsole::Send { id, to, cmd } => Some((id, to, cmd)),
                    _ => None,
                })
                .collect()
        }
        /// Tout ce qui est parti au relais depuis la dernière fois.
        pub(super) fn raw(&self) -> Vec<FromConsole> {
            self.0.lock().unwrap().drain(..).collect()
        }
    }

    pub(super) const T0: u64 = 1_800_000_000_000;

    /// La nouvelle console : mène l'échange avec ce code contre le moteur
    /// qui appaire, comme le relais le ferait.
    pub(super) fn pair(issuer: &mut Engine, rec: &Recorder, code: &str, conn: u64) -> Result<(PairGrant, String), String> {
        let (exchange, spake) = Exchange::start(code).unwrap();
        issuer.handle(ToConsole::Pair { conn, step: PairStep::Start { spake } }, T0);
        let reply = match rec.raw().pop() {
            Some(FromConsole::Pair { step: PairStep::Reply { spake }, .. }) => spake,
            other => return Err(format!("{other:?}")),
        };
        let sealer = exchange.finish(&reply).unwrap();
        let (secret, pubkey) = new_key();
        let sealed = sealer.seal_request(&PairRequest { pubkey, name: " Mme Martin ".into(), version: "0.6.0".into() });
        issuer.handle(ToConsole::Pair { conn, step: PairStep::Request { sealed } }, T0 + 1000);
        let sent = rec.raw();
        if let Some(i) = sent.iter().position(|m| matches!(m, FromConsole::PairWindow { open: false })) {
            assert!(sent[..i].iter().any(|m| matches!(m, FromConsole::Pair { .. })), "la réponse part avant la fermeture : {sent:?}");
        }
        match sent.into_iter().find(|m| matches!(m, FromConsole::Pair { .. })) {
            Some(FromConsole::Pair { step: PairStep::Grant { sealed }, .. }) => Ok((sealer.open_grant(&sealed).unwrap(), secret)),
            Some(FromConsole::Pair { step: PairStep::Failed { reason }, .. }) => Err(reason),
            other => Err(format!("{other:?}")),
        }
    }

    /// Console appairée par `host` avec ces rôles, jointe au relais.
    pub(super) fn joined(host: &mut Engine, rec: &Recorder, rights: &[Right]) -> (Engine, Recorder) {
        let code = host.start_pairing(rights, T0).unwrap();
        let (grant, secret) = pair(host, rec, &code, 1).unwrap();
        let (mut e, _, _) = blank_engine();
        e.join_establishment(grant, secret, "Mme Martin", "10.0.0.1:47824", T0).unwrap();
        let jrec = Recorder::default();
        e.attach(Box::new(jrec.clone()));
        rec.raw();
        (e, jrec)
    }


    /// Console d'un premier lancement, sans établissement.
    pub(super) fn blank_engine() -> (Engine, Recorder, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("surveo-console-test-{}", random_id()));
        (Engine::new(Store::new(dir.clone()), T0).unwrap(), Recorder::default(), dir)
    }

    pub(super) fn engine() -> (Engine, Recorder, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("surveo-console-test-{}", random_id()));
        let mut e = Engine::new(Store::new(dir.clone()), T0).unwrap();
        e.create_establishment("Lycée test", "M. Durand").unwrap();
        e.create_room("B204", 6, 5).unwrap();
        let rec = Recorder::default();
        e.attach(Box::new(rec.clone()));
        (e, rec, dir)
    }

    pub(super) fn presence(e: &Engine, member: &str) -> AgentPresence {
        AgentPresence {
            member: member.into(),
            room: e.room.clone(),
            info: AgentInfo {
                label: format!("PC-{member}"),
                os: "Linux".into(),
                version: "0".into(),
                kind: PosteKind::Salle,
                mode: DeployMode::SansAdmin,
                platform: "linux-x86_64".into(),
            },
            protocol: PROTOCOL_VERSION,
        }
    }

    pub(super) fn status(e: &mut Engine, member: &str, session: Option<&str>) {
        let msg = AgentMsg::Status { session: session.map(Into::into), screen: ScreenState::Off, web: WebState::Off, tp: None, files: vec![], help: None, share: ShareState::Off, game: None, vigil: None };
        e.handle(ToConsole::FromAgent { from: member.into(), msg }, T0);
    }

    #[test]
    fn new_stations_are_numbered_and_wait_to_be_placed() {
        let (mut e, _, _) = engine();
        for m in ["a", "b"] {
            let p = presence(&e, m);
            e.handle(ToConsole::Online { agent: p }, T0);
        }
        let v = e.view().room.unwrap();
        assert_eq!(v.stations.iter().map(|s| (s.number.as_str(), s.pos, s.state)).collect::<Vec<_>>(), vec![
            ("01", None, StationState::On),
            ("02", None, StationState::On)
        ]);
        e.place("a", Pos { col: 0, row: 0 }).unwrap();
        e.place("b", Pos { col: 0, row: 0 }).unwrap();
        let v = e.view().room.unwrap();
        assert_eq!((v.stations[0].pos, v.stations[1].pos), (None, Some(Pos { col: 0, row: 0 })));

        // Le plan est enregistré avec la salle (SALLE-2) ; un poste déconnecté
        // reste connu, éteint (SALLE-1).
        e.handle(ToConsole::Offline { member: "b".into() }, T0);
        let again = Engine::new(Store::new(e.store.dir.clone()), T0).unwrap();
        let v = again.view().room.unwrap();
        assert_eq!((v.stations[1].pos, v.stations[1].state), (Some(Pos { col: 0, row: 0 }), StationState::Off));
    }

    #[test]
    fn session_reaches_present_and_returning_stations() {
        let (mut e, rec, _) = engine();
        let p = presence(&e, "a");
        e.handle(ToConsole::Online { agent: p }, T0);
        e.open_session(T0 + 30 * 60_000, T0).unwrap();
        assert!(e.open_session(T0 + 60 * 60_000, T0).is_err(), "une seule séance à la fois");
        match &rec.take()[..] {
            [(Target::Room(_), Command::Session { session })] => {
                assert_eq!((session.remaining_ms, session.margin_ms, session.teacher.as_str()), (30 * 60_000, MARGIN_MS, "M. Durand"));
            }
            other => panic!("{other:?}"),
        }
        let sid = e.session.clone().unwrap().id;
        status(&mut e, "a", Some(&sid));
        assert_eq!(e.view().room.unwrap().stations[0].state, StationState::InSession);

        // Un poste qui arrive pendant la séance la rejoint (REJ-1), avec les
        // écrans s'ils sont affichés.
        e.set_screens(true).unwrap();
        rec.take();
        let p = presence(&e, "b");
        e.handle(ToConsole::Online { agent: p }, T0 + 60_000);
        let sent = rec.take();
        assert!(matches!(&sent[0], (Target::Members(m), Command::Session { session }) if m == &["b".to_string()] && session.remaining_ms == 29 * 60_000));
        assert!(matches!(&sent[1], (_, Command::Screens { on: true })));
    }

    #[test]
    fn extension_is_capped_by_the_maximum_duration() {
        let (mut e, _, _) = engine();
        e.open_session(T0 + DEFAULT_DURATION_MS, T0).unwrap();
        e.set_end(T0 + 2 * DEFAULT_DURATION_MS, T0 + 1000).unwrap();
        let err = e.set_end(T0 + MAX_DURATION_MS + 1, T0 + 1000).unwrap_err().to_string();
        assert!(err.contains("4 h"), "{err}");
        assert_eq!(e.view().session.unwrap().end_ms, T0 + 2 * DEFAULT_DURATION_MS);
    }

    #[test]
    fn closing_reports_restored_and_unreachable_stations() {
        let (mut e, rec, _) = engine();
        for m in ["a", "b"] {
            let p = presence(&e, m);
            e.handle(ToConsole::Online { agent: p }, T0);
        }
        e.open_session(T0 + DEFAULT_DURATION_MS, T0).unwrap();
        let sid = e.session.clone().unwrap().id;
        status(&mut e, "a", Some(&sid));
        status(&mut e, "b", Some(&sid));
        e.handle(ToConsole::Offline { member: "b".into() }, T0);
        rec.take();

        e.close_session(T0 + 1000, false).unwrap();
        assert!(matches!(&rec.take()[..], [(Target::Room(_), Command::EndSession { session })] if *session == sid));
        let c = e.view().closure.unwrap();
        assert_eq!((c.pending, c.unreachable.clone()), (vec!["poste 01".to_string()], vec!["poste 02".to_string()]));
        assert_eq!(c.restore_by_ms, T0 + DEFAULT_DURATION_MS + MARGIN_MS);

        status(&mut e, "a", None);
        assert_eq!(e.view().closure.unwrap().restored, vec!["poste 01"]);

        // Le poste injoignable revient encore dans la séance close : il est
        // remis en état, et le récapitulatif le note.
        let p = presence(&e, "b");
        e.handle(ToConsole::Online { agent: p }, T0 + 5000);
        status(&mut e, "b", Some(&sid));
        assert!(matches!(&rec.take()[..], [(Target::Members(_), Command::EndSession { .. })]));
        status(&mut e, "b", None);
        assert_eq!(e.view().closure.unwrap().restored, vec!["poste 01", "poste 02"]);
    }

    #[test]
    fn session_ends_by_itself_after_the_margin() {
        let (mut e, rec, _) = engine();
        e.open_session(T0 + DEFAULT_DURATION_MS, T0).unwrap();
        rec.take();
        assert!(!e.tick(T0 + DEFAULT_DURATION_MS + MARGIN_MS - 1));
        assert!(e.view().session.is_some());
        assert!(e.tick(T0 + DEFAULT_DURATION_MS + MARGIN_MS));
        assert!(e.view().session.is_none());
        assert!(e.view().closure.unwrap().auto);
        assert!(matches!(&rec.take()[..], [(_, Command::EndSession { .. })]));
        // Une console relancée après l'échéance ne reprend pas la séance.
        let again = Engine::new(Store::new(e.store.dir.clone()), T0 + DEFAULT_DURATION_MS + MARGIN_MS).unwrap();
        assert!(again.view().session.is_none());
    }

    #[test]
    fn identify_reports_each_station() {
        let (mut e, rec, _) = engine();
        for m in ["a", "b"] {
            let p = presence(&e, m);
            e.handle(ToConsole::Online { agent: p }, T0);
        }
        e.handle(ToConsole::Offline { member: "b".into() }, T0);
        e.identify(&[], T0).unwrap();
        let sent = rec.ids();
        assert_eq!(sent.len(), 1);
        let (id, cmd) = &sent[0];
        assert_eq!(cmd, &Command::Identify { number: "01".into(), seconds: IDENTIFY_SECONDS });
        e.handle(ToConsole::FromAgent { from: "a".into(), msg: AgentMsg::Ack { id: *id, ok: true, detail: None } }, T0);
        assert!(e.tick(T0 + 10));
        let n = e.take_notices();
        assert_eq!(n[0].text, "Identifier : envoyé à 1 poste · 1 injoignable (poste 02)");
        assert!(n[0].warning);
    }

    /// Restrictions envoyées à chaque poste, dans l'ordre.
    fn restricts(rec: &Recorder) -> Vec<(MemberId, Restrictions)> {
        rec.take()
            .into_iter()
            .filter_map(|(to, cmd)| match (to, cmd) {
                (Target::Members(m), Command::Restrict { restrictions, .. }) => Some((m[0].clone(), restrictions)),
                _ => None,
            })
            .collect()
    }

    pub(super) fn in_session(e: &mut Engine, members: &[&str]) -> SessionId {
        for m in members {
            let p = presence(e, m);
            e.handle(ToConsole::Online { agent: p }, T0);
        }
        if e.session.is_none() {
            e.open_session(T0 + DEFAULT_DURATION_MS, T0).unwrap();
        }
        let sid = e.session.clone().unwrap().id;
        for m in members {
            status(e, m, Some(&sid));
        }
        sid
    }

    #[test]
    fn pause_reaches_the_room_then_newcomers_and_can_be_undone() {
        let (mut e, rec, dir) = engine();
        in_session(&mut e, &["a", "b"]);
        rec.take();

        // Toute la salle, message par défaut (ECRAN-2).
        e.set_pause(&[], Some("  ".into()), T0).unwrap();
        let sent = restricts(&rec);
        assert_eq!(sent.len(), 2);
        assert!(sent.iter().all(|(_, r)| r.pause.as_deref() == Some("Écran mis en pause par M. Durand.")));

        // Un poste qui rejoint la séance reçoit la pause de la salle.
        let p = presence(&e, "c");
        e.handle(ToConsole::Online { agent: p }, T0);
        let late = restricts(&rec);
        assert_eq!(late, vec![("c".to_string(), Restrictions { pause: Some("Écran mis en pause par M. Durand.".into()), ..Default::default() })]);

        // Reprise d'un seul poste : les autres restent en pause.
        e.set_pause(&["b".into()], None, T0).unwrap();
        assert_eq!(restricts(&rec), vec![("b".to_string(), Restrictions::default())]);
        let v = e.view().room.unwrap();
        let paused: Vec<bool> = v.stations.iter().map(|s| s.pause.is_some()).collect();
        assert_eq!(paused, vec![true, false, true]);

        // Retour poste par poste, avec « Annuler » (RETOUR-1, RETOUR-3).
        let ids: Vec<u64> = e.pending.last().unwrap().ids.keys().copied().collect();
        e.handle(ToConsole::FromAgent { from: "b".into(), msg: AgentMsg::Ack { id: ids[0], ok: true, detail: None } }, T0);
        e.tick(T0 + 10);
        let n = e.take_notices().pop().unwrap();
        assert_eq!(n.text, "Écran repris : envoyé à 1 poste");
        e.undo(n.undo.unwrap(), T0).unwrap();
        assert!(e.view().room.unwrap().stations.iter().all(|s| s.pause.is_some()));
        assert!(e.undo(n.undo.unwrap(), T0).is_err(), "une seule annulation");

        // Chaque restriction est consignée (MAIT-4), après la création de
        // l'établissement et de la salle (RECONF-5), et l'ouverture de la
        // séance.
        let journal = std::fs::read_to_string(dir.join("journal.jsonl")).unwrap();
        assert_eq!(journal.lines().count(), 6);
        assert!(journal.contains(r#""target":"poste 02","action":"Écran repris""#), "{journal}");
    }

    #[test]
    fn absent_stations_get_restrictions_on_return() {
        let (mut e, rec, _) = engine();
        in_session(&mut e, &["a", "b"]);
        e.handle(ToConsole::Offline { member: "b".into() }, T0);
        rec.take();
        e.set_web(&[], Some(WebPolicy::Allow { sites: vec!["https://www.Wikipedia.org/wiki".into()] }), T0).unwrap();
        let sent = restricts(&rec);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].1.web, Some(WebPolicy::Allow { sites: vec!["wikipedia.org".into()] }));
        e.tick(T0 + ACK_TIMEOUT_MS);
        let n = e.take_notices().pop().unwrap();
        assert_eq!(n.text, "Filtrage web : liste d'autorisation (wikipedia.org) : envoyé à 0 poste · 2 en attente (poste 01, poste 02), appliqué à son retour");

        // Au retour, le poste reçoit séance puis restrictions (RESTR-2).
        let p = presence(&e, "b");
        e.handle(ToConsole::Online { agent: p }, T0 + 1000);
        assert_eq!(restricts(&rec)[0].1.web, Some(WebPolicy::Allow { sites: vec!["wikipedia.org".into()] }));
        assert!(e.set_web(&[], Some(WebPolicy::Block { sites: vec!["pas un site".into()] }), T0).is_err());
    }

    #[test]
    fn exam_ends_on_time_and_never_after_the_session() {
        let (mut e, rec, _) = engine();
        in_session(&mut e, &["a"]);
        e.set_web(&[], Some(WebPolicy::All), T0).unwrap();
        rec.take();
        let end = T0 + 30 * 60_000;
        assert!(e.set_exam(Some((T0 + DEFAULT_DURATION_MS + 1, vec![])), T0).is_err());
        e.set_exam(Some((end, vec!["moodle.lycee.fr".into()])), T0).unwrap();
        let r = &restricts(&rec)[0].1;
        assert_eq!(r.exam, Some(Exam { remaining_ms: 30 * 60_000, sites: vec!["moodle.lycee.fr".into()] }));
        assert_eq!(r.web, Some(WebPolicy::All), "le filtrage d'avant revient après l'examen");

        // Une séance raccourcie raccourcit l'examen (EXAM-3).
        e.set_end(T0 + 20 * 60_000, T0).unwrap();
        let r = restricts(&rec).pop().unwrap().1;
        assert_eq!(r.exam.unwrap().remaining_ms, 20 * 60_000);

        e.tick(T0 + 20 * 60_000);
        assert!(e.view().session.unwrap().exam.is_none());
        assert_eq!(restricts(&rec).pop().unwrap().1.exam, None);
    }

    #[test]
    fn leaving_a_restriction_is_reported() {
        let (mut e, _, _) = engine();
        let sid = in_session(&mut e, &["a", "b"]);
        e.set_web(&[], Some(WebPolicy::All), T0).unwrap();
        e.take_notices();
        let msg = AgentMsg::Status { session: Some(sid), screen: ScreenState::Off, web: WebState::Escaped, tp: None, files: vec![], help: None, share: ShareState::Off, game: None, vigil: None };
        e.handle(ToConsole::FromAgent { from: "a".into(), msg }, T0);
        assert_eq!(e.take_notices()[0].text, "Poste 01 : sorti du filtrage web");
        e.handle(ToConsole::Offline { member: "b".into() }, T0);
        let alerts: Vec<String> = e.view().alerts.into_iter().map(|a| a.text).collect();
        assert_eq!(alerts, vec![
            "poste 02 : connexion perdue. Si l'agent a été arrêté, ses restrictions ne s'appliquent plus.".to_string(),
            "poste 01 : le filtrage web a été coupé sur le poste.".to_string(),
        ]);
        // Le poste revient : l'alerte le dit, sans s'ajouter à une autre.
        let p = presence(&e, "b");
        e.handle(ToConsole::Online { agent: p }, T0 + 60_000);
        let a = &e.view().alerts[0];
        assert_eq!((a.until_ms, e.view().alerts.len()), (Some(T0 + 60_000), 2));
        assert!(a.text.contains("puis revenu"));
    }

    #[test]
    fn the_founding_console_holds_the_three_roles() {
        let (e, _, dir) = engine();
        assert_eq!(e.rights(), &Right::ALL);
        let r = e.relay_setup().unwrap();
        let p = e.store.profile().unwrap();
        let v = Identity::from_file(&p.console).unwrap().credential.verify(&r.trust).unwrap();
        assert_eq!((v.rights, v.name.as_str(), r.name.as_str()), (r.rights, "M. Durand", "M. Durand"));

        // Une console d'avant les rôles les reçoit à son redémarrage, sous
        // la même identité.
        let etab = Establishment::from_file(&e.store.establishment().unwrap()).unwrap();
        let mut old = p.clone();
        old.console = etab.issue("console-ancienne", Role::Console).to_file();
        e.store.save_profile(&old).unwrap();
        let again = Engine::new(Store::new(dir), T0).unwrap();
        assert_eq!(again.rights(), &Right::ALL);
        assert_eq!(again.relay_setup().unwrap().console, "console-ancienne");
        let v = again.view();
        assert_eq!(v.setup.unwrap().rights, Right::ALL.to_vec());
        assert!(v.updates.is_some() && v.audit.is_some(), "technicien et établissement");
    }

    #[test]
    fn the_audit_journal_says_who_did_what_and_exports() {
        let (mut e, _, _) = engine();
        in_session(&mut e, &["a"]);
        e.set_web(&["a".into()], Some(WebPolicy::All), T0 + 1000).unwrap();
        e.export_package(&e.room.clone().unwrap(), T0 + 2000).unwrap();
        let audit = e.view().audit.unwrap();
        let actions: Vec<(&str, &str, &str)> = audit.iter().map(|a| (a.action.as_str(), a.target.as_str(), a.who.as_str())).collect();
        assert_eq!(actions[..3], [
            ("Paquet d'installation enregistré", "B204", "M. Durand"),
            ("Filtrage web : tout bloquer", "poste 01", "M. Durand"),
            ("Séance ouverte", "B204", "M. Durand"),
        ]);
        assert_eq!(audit[1].room, "B204");
        let csv = e.audit_csv().unwrap();
        assert!(csv.starts_with("Date;Heure;Qui;Action;Sur;Salle de la séance\n"), "{csv}");
        assert!(csv.contains(";M. Durand;Filtrage web : tout bloquer;poste 01;B204\n"), "{csv}");
    }

    #[test]
    fn lists_follow_the_teacher() {
        let (mut e, _, dir) = engine();
        e.save_site_list("TP réseau", &["cisco.com".into(), "https://netacad.com/".into()]).unwrap();
        e.save_site_list("tp RÉSEAU", &["cisco.com".into()]).unwrap();
        e.save_app_list("Jeux", &["Minecraft".into(), " minecraft ".into(), "Steam".into()]).unwrap();
        let again = Engine::new(Store::new(dir), T0).unwrap();
        let l = again.view().lists;
        assert_eq!(l.sites, vec![SiteList { name: "tp RÉSEAU".into(), sites: vec!["cisco.com".into()] }]);
        assert_eq!(l.apps[0].apps, vec!["Minecraft", "Steam"]);
    }

    /// Deux consoles partagent le relais : celle-ci ne touche pas à la
    /// séance de l'autre (MULTI-5).
    #[test]
    fn another_consoles_session_is_left_alone() {
        let (mut e, rec, _) = engine();
        let p = presence(&e, "a");
        e.handle(ToConsole::Online { agent: p }, T0);
        status(&mut e, "a", Some("seance-de-l-autre"));
        assert!(rec.take().is_empty(), "pas de fin de séance envoyée");
        assert_eq!(e.view().room.unwrap().stations[0].state, StationState::Elsewhere);
        let err = e.open_session(T0 + DEFAULT_DURATION_MS, T0).unwrap_err().to_string();
        assert!(err.contains("par une autre console"), "{err}");

        // Rendu et téléchargement d'une séance inconnue : rien en retour.
        let file = FileOffer { id: "r1".into(), name: "tp.odt".into(), size: 10, sha256: "x".into() };
        e.handle(ToConsole::FromAgent { from: "a".into(), msg: AgentMsg::Submit { rendu: RenduOffer { session: "seance-de-l-autre".into(), tp: "t".into(), file } } }, T0);
        e.handle(ToConsole::FromAgent { from: "a".into(), msg: AgentMsg::Fetch { file: "f1".into(), offset: 0, len: 10 } }, T0);
        assert!(rec.take().is_empty());

        // Les réponses faites à l'autre console ne comptent pas ici.
        let (other, _, _) = engine();
        assert_ne!(other.next_id, e.next_id);
    }
}
