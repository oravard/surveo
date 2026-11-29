//! Mises à jour des postes (SPEC.md, MAJ-1 à MAJ-8 ; IMPL.md, 7.5).
//!
//! La console est livrée avec l'agent de sa version, pour chaque système,
//! et sa description signée par le projet Surveo ([`load_packages`]).
//! Elle propose cette version à chaque poste plus ancien, hors séance
//! ([`Command::Update`]) ; le poste vérifie la signature, tire le
//! programme comme un fichier distribué, et l'installe dès qu'il n'est
//! dans aucune séance. Versions figées (MAJ-5) : rien n'est proposé tant
//! que le référent n'a pas décidé d'installer la version de la console.
//!
//! Un poste d'une version plus ancienne du protocole reste à l'écart des
//! séances : il n'est là que pour sa mise à jour (MAJ-6).
//!
//! La console qui porte le relais livre aussi sa propre version aux
//! consoles jointes plus anciennes de son système (MAJ-9 ; IMPL.md, 7.7),
//! par [`ConsoleUpdate`], qu'elles soient en séance ou non : chacune
//! décide quand l'installer ([`super::selfupdate`]). Le réglage « figées »
//! ne les concerne pas.

use super::Engine;
use crate::view::{PackageView, UpdatesView};
use anyhow::{anyhow, ensure, Result};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use surveo_identity::release::{Product, SignedRelease, RELEASE_EXT};
use surveo_identity::VerifyingKey;
use surveo_platform::files;
use surveo_protocol::*;

/// Version de la console, et de l'agent qu'elle livre.
pub const CONSOLE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Agent, ou console, livré avec la console pour un système, vérifié au
/// démarrage.
#[derive(Clone, Debug)]
pub struct Package {
    pub product: Product,
    pub platform: String,
    pub version: String,
    pub offer: UpdateOffer,
    pub path: PathBuf,
}

/// Agents et consoles rangés dans `dir`, à côté de la console : chaque
/// programme accompagné de sa description signée (`surveo-agent-….maj`,
/// `surveo-console-….maj`). Rend aussi, en français, ce qui a été écarté et
/// pourquoi.
pub fn load_packages(dir: &Path, key: &VerifyingKey, version: &str) -> (Vec<Package>, Vec<String>) {
    let (mut ok, mut problems) = (Vec::<Package>::new(), vec![]);
    let Ok(entries) = std::fs::read_dir(dir) else { return (ok, problems) };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == RELEASE_EXT)).collect();
    paths.sort();
    for path in paths {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
        match load_package(&path, key, version) {
            Ok(Some(p)) if !ok.iter().any(|o| o.product == p.product && o.platform == p.platform) => ok.push(p),
            Ok(_) => {}
            Err(e) => problems.push(format!("{name} : {e:#}")),
        }
    }
    (ok, problems)
}

fn load_package(path: &Path, key: &VerifyingKey, version: &str) -> Result<Option<Package>> {
    let release = SignedRelease::load(path)?;
    let r = release.verify(key)?;
    let what = if r.product == Product::Agent { "agent" } else { "console" };
    ensure!(r.version == version, "{what} en version {}, la console est en {version}", r.version);
    let program = path.with_extension("");
    let data = std::fs::read(&program).map_err(|e| anyhow!("programme {} illisible ({e})", program.display()))?;
    ensure!(data.len() as u64 == r.size && files::sha256_hex(&data) == r.sha256, "le programme ne correspond pas à sa description signée");
    let name = program.file_name().unwrap_or_default().to_string_lossy().to_string();
    let prefix = if r.product == Product::Agent { "maj" } else { "maj-console" };
    let file = FileOffer { id: format!("{prefix}-{}-{}", r.platform, r.version), name, size: r.size, sha256: r.sha256.clone() };
    Ok(Some(Package { product: r.product, platform: r.platform, version: r.version, offer: UpdateOffer { manifest: release.manifest, sig: release.sig, file }, path: program }))
}

/// « Windows », « Linux », d'après `windows-x86_64`.
pub(super) fn platform_label(platform: &str) -> String {
    match platform.split('-').next().unwrap_or("") {
        "windows" => "Windows".into(),
        "linux" => "Linux".into(),
        "macos" => "macOS".into(),
        other => other.to_string(),
    }
}

/// Où en est la mise à jour d'un poste, vue de la console.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Track {
    Offered,
    Downloading { received: u64, size: u64 },
    Ready,
    Installing,
    Refused(String),
    Failed(String),
}

impl Engine {
    /// Agents et consoles livrés avec la console, et ce qui a été écarté.
    pub fn set_packages(&mut self, packages: Vec<Package>, problems: Vec<String>) {
        for p in &problems {
            log::warn!("mise à jour écartée : {p}");
        }
        self.packages = packages;
        self.package_problems = problems;
    }

    /// Version à proposer à ce poste : celle de la console pour son
    /// système, s'il est plus ancien.
    fn package_for(&self, member: &str) -> Option<&Package> {
        let info = &self.online.get(member)?.presence.info;
        self.packages
            .iter()
            .find(|p| p.product == Product::Agent && p.platform == info.platform)
            .filter(|p| version_cmp(&info.version, &p.version) == Some(Ordering::Less))
    }

    fn update_allowed(&self) -> bool {
        self.policy.auto || self.policy.approved.as_deref() == Some(CONSOLE_VERSION)
    }

    /// Propose la mise à jour aux postes plus anciens, hors séance (MAJ-4),
    /// une fois par connexion.
    pub(super) fn offer_updates(&mut self, now: u64) {
        // Les mises à jour viennent de la console qui porte le relais
        // (RELAIS-7) : deux consoles ne proposent pas chacune la leur.
        if !self.update_allowed() || !self.hosts_relay() {
            return;
        }
        // Un poste dont la salle est en séance la rejoint : il attend sa fin,
        // sauf s'il est trop ancien pour la rejoindre.
        let busy = |o: &super::Online| {
            o.session.is_some() || (!o.presence.outdated() && self.session.as_ref().is_some_and(|s| o.presence.room.as_ref() == Some(&s.room)))
        };
        let due: Vec<(MemberId, UpdateOffer, String)> = self
            .online
            .iter()
            .filter(|(m, o)| !busy(o) && !self.tracks.contains_key(*m))
            .filter_map(|(m, _)| self.package_for(m).map(|p| (m.clone(), p.offer.clone(), p.version.clone())))
            .collect();
        for (member, offer, version) in due {
            let id = self.send(Target::Members(vec![member.clone()]), Command::Update { update: offer });
            self.update_ids.insert(id, member.clone());
            self.tracks.insert(member.clone(), Track::Offered);
            let name = self.station_name(&member);
            self.audit(&format!("Mise à jour en {version} proposée"), &name, now);
        }
    }

    /// Réponse d'un poste à une mise à jour proposée : rend `true` si la
    /// commande en était une.
    pub(super) fn update_acked(&mut self, from: &str, id: u64, ok: bool, detail: Option<&str>, now: u64) -> bool {
        if self.update_ids.remove(&id).is_none() {
            return false;
        }
        if !ok {
            let reason = detail.unwrap_or("motif inconnu").to_string();
            let name = self.station_name(from);
            self.tracks.insert(from.into(), Track::Refused(reason.clone()));
            self.audit(&format!("Mise à jour refusée par le poste : {reason}"), &name, now);
            self.notice(format!("Mise à jour refusée par le {name}"), Some(reason), true);
        }
        true
    }

    /// Morceau de la mise à jour demandé par un poste : rend `true` si le
    /// fichier en est une.
    pub(super) fn update_fetch(&mut self, from: &str, file: &str, offset: u64, len: u32) -> bool {
        let Some(p) = self.packages.iter().find(|p| p.product == Product::Agent && p.offer.file.id == file) else { return false };
        let size = p.offer.file.size;
        if let Some(received) = self.serve_package(from, file, offset, len) {
            if !matches!(self.tracks.get(from), Some(Track::Ready | Track::Installing)) {
                self.tracks.insert(from.into(), Track::Downloading { received: received.min(size), size });
            }
        }
        true
    }

    /// Envoie à `to` ce morceau d'un programme livré ; rend la position
    /// atteinte.
    fn serve_package(&self, to: &str, file: &str, offset: u64, len: u32) -> Option<u64> {
        let p = self.packages.iter().find(|p| p.offer.file.id == file)?;
        match files::read_at(&p.path, offset, len.min(CHUNK_SIZE) as usize) {
            Ok(data) => {
                self.send_binary(to, BinKind::Chunk, &encode_chunk(file, offset, &data));
                Some(offset + data.len() as u64)
            }
            Err(e) => {
                log::warn!("mise à jour {} illisible : {e:#}", p.path.display());
                None
            }
        }
    }

    // --- Consoles jointes (MAJ-9 à MAJ-12) ------------------------------

    /// Version de la console à proposer à cette console jointe : celle-ci,
    /// pour son système, si elle est plus ancienne.
    fn console_package_for(&self, c: &ConsolePresence) -> Option<&Package> {
        self.packages
            .iter()
            .find(|p| p.product == Product::Console && p.platform == c.platform)
            .filter(|p| version_cmp(&c.version, &p.version) == Some(Ordering::Less))
    }

    /// « console de Mme Martin », pour le journal et les retours.
    fn console_label(&self, member: &str) -> String {
        format!("console de {}", self.console_name(member))
    }

    /// Propose la version de la console à chaque console jointe plus
    /// ancienne, une fois par connexion, en séance ou non : elle choisit
    /// quand l'installer (MAJ-11). Pas de versions figées pour les consoles.
    pub(super) fn offer_console_updates(&mut self, now: u64) {
        if !self.hosts_relay() {
            return;
        }
        let me = self.profile.as_ref().map(|p| p.console.credential.cert.member.clone());
        let due: Vec<(MemberId, UpdateOffer, String)> = self
            .consoles
            .iter()
            .filter(|c| Some(&c.member) != me.as_ref() && !self.console_tracks.contains_key(&c.member))
            .filter_map(|c| self.console_package_for(c).map(|p| (c.member.clone(), p.offer.clone(), p.version.clone())))
            .collect();
        for (member, offer, version) in due {
            self.send_raw(FromConsole::Update { to: Some(member.clone()), msg: ConsoleUpdate::Offer { update: offer } });
            self.console_tracks.insert(member.clone(), Track::Offered);
            let name = self.console_label(&member);
            self.audit(&format!("Mise à jour de la console en {version} proposée"), &name, now);
        }
    }

    /// Consoles connectées au relais : une version qui a changé depuis la
    /// dernière connexion est consignée (MAJ-12) ; la mise à jour d'une
    /// console partie est oubliée, et reproposée à son retour.
    pub(super) fn console_versions(&mut self, now: u64) {
        if !self.hosts_relay() {
            return;
        }
        let present: Vec<(MemberId, String)> = self.consoles.iter().filter(|c| !c.version.is_empty()).map(|c| (c.member.clone(), c.version.clone())).collect();
        self.console_tracks.retain(|m, _| present.iter().any(|(p, _)| p == m));
        for (member, version) in present {
            let before = self.console_seen.insert(member.clone(), version.clone());
            if let Some(before) = before.filter(|b| *b != version) {
                self.console_tracks.remove(&member);
                let name = self.console_label(&member);
                self.audit(&format!("Console mise à jour en {version} (était en {before})"), &name, now);
            }
        }
        self.offer_console_updates(now);
    }

    /// Réponse d'une console jointe à la version proposée.
    pub(super) fn console_update_reply(&mut self, from: &str, msg: ConsoleUpdate, now: u64) {
        if !self.hosts_relay() {
            return;
        }
        let name = self.console_label(from);
        match msg {
            ConsoleUpdate::Offer { .. } => {}
            ConsoleUpdate::Refused { version, reason } => {
                self.console_tracks.insert(from.into(), Track::Refused(reason.clone()));
                self.audit(&format!("Mise à jour de la console en {version} refusée : {reason}"), &name, now);
                self.notice(format!("Mise à jour refusée par la {name}"), Some(reason), true);
            }
            ConsoleUpdate::Fetch { file, offset, len } => {
                let Some(size) = self.packages.iter().find(|p| p.product == Product::Console && p.offer.file.id == file).map(|p| p.offer.file.size) else { return };
                if let Some(received) = self.serve_package(from, &file, offset, len) {
                    if !matches!(self.console_tracks.get(from), Some(Track::Ready | Track::Installing)) {
                        self.console_tracks.insert(from.into(), Track::Downloading { received: received.min(size), size });
                    }
                }
            }
            ConsoleUpdate::Updating { version, state } => {
                let track = match state {
                    UpdateState::Ready => Track::Ready,
                    UpdateState::Installing => Track::Installing,
                    UpdateState::Failed { reason } => {
                        self.audit(&format!("Mise à jour de la console en {version} échouée : {reason}"), &name, now);
                        self.notice(format!("Mise à jour de la {name} échouée"), Some(reason.clone()), true);
                        Track::Failed(reason)
                    }
                };
                self.console_tracks.insert(from.into(), track);
            }
        }
    }

    /// Ce que la liste des consoles dit de la version d'une console jointe,
    /// et si c'est un souci (MAJ-12).
    pub(super) fn console_update_text(&self, member: &str) -> Option<(String, bool)> {
        let c = self.consoles.iter().find(|c| c.member == member)?;
        let text = match self.console_tracks.get(member) {
            Some(Track::Offered) => "Mise à jour proposée".to_string(),
            Some(Track::Downloading { received, size }) => format!("Mise à jour : téléchargement {} %", received * 100 / (*size).max(1)),
            Some(Track::Ready) if c.outdated() => "Mise à jour prête : elle s'installe hors séance".to_string(),
            Some(Track::Ready) => "Mise à jour prête : au prochain redémarrage de la console".to_string(),
            Some(Track::Installing) => "Mise à jour : installation…".to_string(),
            Some(Track::Refused(r)) => return Some((format!("Mise à jour refusée : {r}"), true)),
            Some(Track::Failed(r)) => return Some((format!("Mise à jour échouée : {r}"), true)),
            None if c.outdated() && self.hosts_relay() => {
                let v = if c.version.is_empty() { "ancienne".to_string() } else { c.version.clone() };
                return Some((format!("Version {v} trop ancienne : installez la console {CONSOLE_VERSION} sur ce poste"), true));
            }
            None => return None,
        };
        Some((text, c.outdated()))
    }

    pub(super) fn agent_updating(&mut self, from: &str, version: &str, state: UpdateState, now: u64) {
        let track = match state {
            UpdateState::Ready => Track::Ready,
            UpdateState::Installing => Track::Installing,
            UpdateState::Failed { reason } => {
                let name = self.station_name(from);
                self.audit(&format!("Mise à jour en {version} échouée : {reason}"), &name, now);
                self.notice(format!("Mise à jour du {name} échouée"), Some(reason.clone()), true);
                Track::Failed(reason)
            }
        };
        self.tracks.insert(from.into(), track);
    }

    /// Version de l'agent d'un poste qui se connecte, rangée avec sa salle
    /// dans la configuration ; consignée si elle a changé depuis sa
    /// dernière connexion (MAJ-8). Rend vrai si elle a changé.
    pub(super) fn station_version(&mut self, member: &str, version: &str, now: u64) -> bool {
        let Some(s) = self.rooms.iter_mut().flat_map(|r| r.stations.iter_mut()).find(|s| s.member == member) else { return false };
        if s.version.as_deref() == Some(version) {
            return false;
        }
        let before = s.version.replace(version.to_string());
        if let Some(before) = before {
            let name = self.station_name(member);
            self.audit(&format!("Agent mis à jour en {version} (était en {before})"), &name, now);
        }
        true
    }

    /// Mises à jour automatiques, ou versions figées (MAJ-5).
    pub fn set_update_auto(&mut self, auto: bool, now: u64) -> Result<()> {
        self.need(Right::Technician)?;
        if self.policy.auto == auto {
            return Ok(());
        }
        self.policy.auto = auto;
        self.save_policy();
        let action = if auto { "Mises à jour des postes automatiques" } else { "Versions des postes figées" };
        self.audit(action, "tous les postes", now);
        Ok(())
    }

    /// Versions figées : le référent décide d'installer la version de la
    /// console sur tous les postes, y compris ceux éteints, à leur retour.
    pub fn approve_update(&mut self, now: u64) -> Result<()> {
        self.need(Right::Technician)?;
        ensure!(!self.packages.is_empty(), "Aucune version des postes n'est livrée avec cette console.");
        self.policy.approved = Some(CONSOLE_VERSION.into());
        self.save_policy();
        self.audit(&format!("Mise à jour des postes en {CONSOLE_VERSION} décidée"), "tous les postes", now);
        self.offer_updates(now);
        Ok(())
    }

    fn save_policy(&mut self) {
        if let Err(e) = self.store.save_update_policy(&self.policy) {
            log::error!("réglage des mises à jour impossible à enregistrer : {e:#}");
            self.notice("Le réglage des mises à jour n'a pas pu être enregistré", Some(format!("{e:#}")), true);
        }
    }

    /// Ce que la tuile et la liste des postes disent de la version d'un
    /// poste, et si c'est un souci.
    pub(super) fn station_update(&self, member: &str) -> Option<(String, bool)> {
        let o = self.online.get(member)?;
        let info = &o.presence.info;
        let text = match self.tracks.get(member) {
            Some(Track::Offered) => "Mise à jour proposée".to_string(),
            Some(Track::Downloading { received, size }) => format!("Mise à jour : téléchargement {} %", received * 100 / (*size).max(1)),
            Some(Track::Ready) => "Mise à jour prête : elle s'installe à la fin de la séance".to_string(),
            Some(Track::Installing) => "Mise à jour : installation…".to_string(),
            Some(Track::Refused(r)) => return Some((format!("Mise à jour refusée : {r}"), true)),
            Some(Track::Failed(r)) => return Some((format!("Mise à jour échouée : {r}"), true)),
            None => match self.package_for(member) {
                Some(p) if !self.update_allowed() => format!("Version {} figée (la console livre la {})", info.version, p.version),
                Some(p) if o.session.is_some() || self.session.as_ref().is_some_and(|s| o.presence.room.as_ref() == Some(&s.room)) => {
                    format!("À mettre à jour en {} après la séance", p.version)
                }
                Some(p) => format!("À mettre à jour en {}", p.version),
                None if o.presence.outdated() => {
                    return Some((format!("Version {} trop ancienne : installez l'agent {CONSOLE_VERSION} sur ce poste", info.version), true));
                }
                None => return None,
            },
        };
        Some((text, o.presence.outdated()))
    }

    pub(super) fn updates_view(&self) -> UpdatesView {
        let online: Vec<&MemberId> = self.online.keys().collect();
        let to_update = online.iter().filter(|m| self.package_for(m).is_some()).count() as u32;
        let in_progress = online.iter().filter(|m| matches!(self.tracks.get(**m), Some(Track::Offered | Track::Downloading { .. } | Track::Ready | Track::Installing))).count() as u32;
        UpdatesView {
            console_version: CONSOLE_VERSION.into(),
            packages: self.packages.iter().map(|p| PackageView { console: p.product == Product::Console, platform: platform_label(&p.platform), version: p.version.clone() }).collect(),
            problems: self.package_problems.clone(),
            auto: self.policy.auto,
            approved: self.policy.approved.as_deref() == Some(CONSOLE_VERSION),
            online: online.len() as u32,
            to_update,
            in_progress,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use super::*;
    use surveo_identity::release::{ProjectKey, Release};

    /// Agent de la version de la console pour Linux, signé par `key`.
    fn package(key: &ProjectKey, dir: &Path, data: &[u8]) -> Package {
        std::fs::create_dir_all(dir).unwrap();
        let program = dir.join("surveo-agent-linux");
        std::fs::write(&program, data).unwrap();
        let r = Release::new(Product::Agent, "linux-x86_64", CONSOLE_VERSION, data.len() as u64, &files::sha256_hex(data));
        surveo_identity::save_json(&dir.join("surveo-agent-linux.maj"), &key.sign(&r), false).unwrap();
        let (mut p, problems) = load_packages(dir, &key.verifying_key(), CONSOLE_VERSION);
        assert!(problems.is_empty(), "{problems:?}");
        p.pop().unwrap()
    }

    fn old_presence(e: &Engine, member: &str, version: &str) -> AgentPresence {
        let mut p = presence(e, member);
        p.info.version = version.into();
        p.info.platform = "linux-x86_64".into();
        p
    }

    fn updates(rec: &Recorder) -> Vec<(u64, MemberId)> {
        rec.ids_to()
            .into_iter()
            .filter_map(|(id, to, cmd)| match (to, cmd) {
                (Target::Members(m), Command::Update { .. }) => Some((id, m[0].clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn older_stations_are_offered_the_update_outside_sessions() {
        let (mut e, rec, dir) = engine();
        let key = ProjectKey::generate();
        let data = vec![5u8; CHUNK_SIZE as usize + 3];
        e.set_packages(vec![package(&key, &dir.join("maj"), &data)], vec![]);
        for (m, v) in [("a", "0.0.1"), ("b", CONSOLE_VERSION), ("c", "0.0.1")] {
            let p = old_presence(&e, m, v);
            e.handle(ToConsole::Online { agent: p }, T0);
        }
        // Le poste « c » est dans une séance : rien ne lui est proposé.
        e.online.get_mut("c").unwrap().session = Some("s".into());
        rec.take();
        e.tick(T0);
        let offered = updates(&rec);
        assert_eq!(offered.iter().map(|(_, m)| m.as_str()).collect::<Vec<_>>(), vec!["a"]);
        e.tick(T0 + 1000);
        assert!(updates(&rec).is_empty(), "une fois par connexion");

        // Le poste tire le programme, puis annonce qu'il l'installe.
        e.handle(ToConsole::FromAgent { from: "a".into(), msg: AgentMsg::Ack { id: offered[0].0, ok: true, detail: None } }, T0);
        let file = format!("maj-linux-x86_64-{CONSOLE_VERSION}");
        e.handle(ToConsole::FromAgent { from: "a".into(), msg: AgentMsg::Fetch { file: file.clone(), offset: 0, len: CHUNK_SIZE } }, T0);
        let frame = rec.1.lock().unwrap().pop().unwrap();
        let (_, member, payload) = decode_console_frame(&frame).unwrap();
        let (f, offset, chunk) = decode_chunk(payload).unwrap();
        assert_eq!((member, f, offset, chunk.len()), ("a", file.as_str(), 0, CHUNK_SIZE as usize));
        assert!(e.station_update("a").unwrap().0.contains("téléchargement 99 %"));
        e.handle(ToConsole::FromAgent { from: "a".into(), msg: AgentMsg::Updating { version: CONSOLE_VERSION.into(), state: UpdateState::Installing } }, T0);
        assert_eq!(e.station_update("a").unwrap().0, "Mise à jour : installation…");

        // Il revient dans la nouvelle version : c'est consigné (MAJ-8).
        e.handle(ToConsole::Offline { member: "a".into() }, T0);
        let p = old_presence(&e, "a", CONSOLE_VERSION);
        e.handle(ToConsole::Online { agent: p }, T0 + 5000);
        e.tick(T0 + 5000);
        assert!(updates(&rec).is_empty());
        assert!(e.station_update("a").is_none());
        let journal = e.store.journal();
        assert!(journal.iter().any(|j| j.action == format!("Agent mis à jour en {CONSOLE_VERSION} (était en 0.0.1)") && j.target == "poste 01"), "{journal:?}");
    }

    #[test]
    fn a_refusal_is_shown_and_frozen_versions_wait_for_a_decision() {
        let (mut e, rec, dir) = engine();
        let key = ProjectKey::generate();
        e.set_packages(vec![package(&key, &dir.join("maj"), b"programme")], vec![]);
        e.set_update_auto(false, T0).unwrap();
        let p = old_presence(&e, "a", "0.0.1");
        e.handle(ToConsole::Online { agent: p }, T0);
        e.tick(T0);
        assert!(updates(&rec).is_empty(), "versions figées");
        assert!(e.station_update("a").unwrap().0.starts_with("Version 0.0.1 figée"));

        // Le référent décide : la version de la console est proposée.
        e.approve_update(T0).unwrap();
        let offered = updates(&rec);
        assert_eq!(offered.len(), 1);
        e.handle(ToConsole::FromAgent { from: "a".into(), msg: AgentMsg::Ack { id: offered[0].0, ok: false, detail: Some("signature du projet Surveo invalide".into()) } }, T0);
        let n = e.take_notices().pop().unwrap();
        assert_eq!((n.text.as_str(), n.warning), ("Mise à jour refusée par le poste 01", true));
        assert_eq!(e.station_update("a"), Some(("Mise à jour refusée : signature du projet Surveo invalide".into(), true)));
        let v = e.updates_view();
        assert_eq!((v.auto, v.approved, v.to_update), (false, true, 1));
    }

    #[test]
    fn an_older_protocol_station_stays_out_of_sessions() {
        let (mut e, rec, _) = engine();
        e.open_session(T0 + 60 * 60_000, T0).unwrap();
        rec.take();
        let mut p = old_presence(&e, "a", "0.0.1");
        p.protocol = PROTOCOL_VERSION - 1;
        e.handle(ToConsole::Online { agent: p }, T0);
        assert!(rec.take().iter().all(|(_, c)| !matches!(c, Command::Session { .. })), "pas de séance pour un poste à mettre à jour");
        assert!(e.session_targets(&[]).is_empty());
        // Sans version livrée pour lui, la console dit quoi faire.
        let (text, warning) = e.station_update("a").unwrap();
        assert!(warning && text.contains("installez l'agent"), "{text}");
    }

    /// Console de la version de celle-ci pour ce système, signée par `key`.
    fn console_package(key: &ProjectKey, dir: &Path, data: &[u8]) -> Package {
        std::fs::create_dir_all(dir).unwrap();
        let program = dir.join("surveo-console-linux");
        std::fs::write(&program, data).unwrap();
        let r = Release::new(Product::Console, &this_platform(), CONSOLE_VERSION, data.len() as u64, &files::sha256_hex(data));
        surveo_identity::save_json(&dir.join("surveo-console-linux.maj"), &key.sign(&r), false).unwrap();
        let (mut p, problems) = load_packages(dir, &key.verifying_key(), CONSOLE_VERSION);
        assert!(problems.is_empty(), "{problems:?}");
        let p = p.pop().unwrap();
        assert_eq!((p.product, p.offer.file.id.starts_with("maj-console-")), (Product::Console, true));
        p
    }

    fn console(member: &str, version: &str, protocol: u16) -> ConsolePresence {
        ConsolePresence { member: member.into(), name: "Mme Martin".into(), rights: vec![Right::Teacher], version: version.into(), platform: this_platform(), protocol }
    }

    fn console_offers(rec: &Recorder) -> Vec<MemberId> {
        rec.raw()
            .into_iter()
            .filter_map(|m| match m {
                FromConsole::Update { to: Some(to), msg: ConsoleUpdate::Offer { .. } } => Some(to),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn older_joined_consoles_are_offered_this_version_even_when_frozen() {
        let (mut e, rec, dir) = engine();
        let key = ProjectKey::generate();
        let data = vec![9u8; CHUNK_SIZE as usize + 1];
        e.set_packages(vec![console_package(&key, &dir.join("maj"), &data)], vec![]);
        // Les versions figées ne valent que pour les postes, et la séance de
        // cette console n'y change rien : la console jointe choisit.
        e.set_update_auto(false, T0).unwrap();
        e.open_session(T0 + 3_600_000, T0).unwrap();
        rec.raw();
        let mut other_system = console("c", "0.0.1", PROTOCOL_VERSION);
        other_system.platform = "autre-systeme".into();
        let consoles = vec![console("a", "0.0.1", PROTOCOL_VERSION), console("b", CONSOLE_VERSION, PROTOCOL_VERSION), other_system];
        e.handle(ToConsole::Consoles { consoles: consoles.clone() }, T0);
        assert_eq!(console_offers(&rec), vec!["a".to_string()]);
        e.tick(T0 + 1000);
        assert!(console_offers(&rec).is_empty(), "une fois par connexion");
        assert_eq!(e.console_update_text("a"), Some(("Mise à jour proposée".into(), false)));

        // Morceau demandé, servi en trame binaire à la console jointe.
        let file = format!("maj-console-{}-{CONSOLE_VERSION}", this_platform());
        e.handle(ToConsole::Update { from: "a".into(), msg: ConsoleUpdate::Fetch { file: file.clone(), offset: 0, len: CHUNK_SIZE } }, T0);
        let frame = rec.1.lock().unwrap().pop().unwrap();
        let (_, to, payload) = decode_console_frame(&frame).unwrap();
        let (f, offset, chunk) = decode_chunk(payload).unwrap();
        assert_eq!((to, f, offset, chunk.len()), ("a", file.as_str(), 0, CHUNK_SIZE as usize));
        assert!(e.console_update_text("a").unwrap().0.contains("téléchargement 99 %"));
        e.handle(ToConsole::Update { from: "a".into(), msg: ConsoleUpdate::Updating { version: CONSOLE_VERSION.into(), state: UpdateState::Ready } }, T0);
        assert_eq!(e.console_update_text("a").unwrap().0, "Mise à jour prête : au prochain redémarrage de la console");

        // Elle revient dans la nouvelle version : c'est consigné (MAJ-12).
        e.handle(ToConsole::Consoles { consoles: vec![] }, T0);
        e.handle(ToConsole::Consoles { consoles: vec![console("a", CONSOLE_VERSION, PROTOCOL_VERSION)] }, T0 + 5000);
        assert!(console_offers(&rec).is_empty());
        assert!(e.console_update_text("a").is_none());
        let journal = e.store.journal();
        assert!(journal.iter().any(|j| j.action == format!("Mise à jour de la console en {CONSOLE_VERSION} proposée") && j.target == "console de Mme Martin"), "{journal:?}");
        assert!(journal.iter().any(|j| j.action == format!("Console mise à jour en {CONSOLE_VERSION} (était en 0.0.1)")), "{journal:?}");
        let row = e.consoles_view().consoles.into_iter().find(|r| r.member == "a").unwrap();
        assert_eq!(row.version.as_deref(), Some(CONSOLE_VERSION));
    }

    #[test]
    fn a_refusal_or_failure_of_a_joined_console_is_shown() {
        let (mut e, rec, dir) = engine();
        let key = ProjectKey::generate();
        e.set_packages(vec![console_package(&key, &dir.join("maj"), b"console")], vec![]);
        e.handle(ToConsole::Consoles { consoles: vec![console("a", "0.0.1", PROTOCOL_VERSION)] }, T0);
        assert_eq!(console_offers(&rec).len(), 1);
        e.handle(ToConsole::Update { from: "a".into(), msg: ConsoleUpdate::Refused { version: CONSOLE_VERSION.into(), reason: "signature du projet Surveo invalide".into() } }, T0);
        let n = e.take_notices().pop().unwrap();
        assert_eq!((n.text.as_str(), n.warning), ("Mise à jour refusée par la console de Mme Martin", true));
        assert_eq!(e.console_update_text("a"), Some(("Mise à jour refusée : signature du projet Surveo invalide".into(), true)));
        e.handle(ToConsole::Update { from: "a".into(), msg: ConsoleUpdate::Updating { version: CONSOLE_VERSION.into(), state: UpdateState::Failed { reason: "disque plein".into() } } }, T0);
        assert!(e.store.journal().iter().any(|j| j.action.ends_with("échouée : disque plein")));

        // Trop ancienne et rien à lui livrer : la console dit quoi faire.
        e.set_packages(vec![], vec![]);
        e.handle(ToConsole::Consoles { consoles: vec![console("b", "0.0.1", PROTOCOL_VERSION - 1)] }, T0);
        let (text, warning) = e.console_update_text("b").unwrap();
        assert!(warning && text.contains("installez la console"), "{text}");
    }

    #[test]
    fn packages_are_checked_when_the_console_starts() {
        let key = ProjectKey::generate();
        let dir = std::env::temp_dir().join(format!("surveo-maj-{}", surveo_identity::random_id()));
        package(&key, &dir, b"programme");
        // Le programme a changé depuis sa signature.
        std::fs::write(dir.join("surveo-agent-linux"), b"autre programme").unwrap();
        let (ok, problems) = load_packages(&dir, &key.verifying_key(), CONSOLE_VERSION);
        assert!(ok.is_empty());
        assert!(problems[0].contains("ne correspond pas"), "{problems:?}");
        // Signé par une autre clé que celle du projet.
        let (ok, problems) = load_packages(&dir, &ProjectKey::generate().verifying_key(), CONSOLE_VERSION);
        assert!(ok.is_empty() && problems[0].contains("signature"), "{problems:?}");
    }
}
