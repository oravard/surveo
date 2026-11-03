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

/// Agent livré avec la console pour un système, vérifié au démarrage.
#[derive(Clone, Debug)]
pub struct AgentUpdate {
    pub platform: String,
    pub version: String,
    pub offer: UpdateOffer,
    pub path: PathBuf,
}

/// Agents rangés dans `dir`, à côté de la console : chaque programme
/// accompagné de sa description signée (`surveo-agent-….maj`). Rend aussi,
/// en français, ce qui a été écarté et pourquoi.
pub fn load_packages(dir: &Path, key: &VerifyingKey, version: &str) -> (Vec<AgentUpdate>, Vec<String>) {
    let (mut ok, mut problems) = (Vec::<AgentUpdate>::new(), vec![]);
    let Ok(entries) = std::fs::read_dir(dir) else { return (ok, problems) };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == RELEASE_EXT)).collect();
    paths.sort();
    for path in paths {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
        match load_package(&path, key, version) {
            Ok(Some(p)) if !ok.iter().any(|o| o.platform == p.platform) => ok.push(p),
            Ok(_) => {}
            Err(e) => problems.push(format!("{name} : {e:#}")),
        }
    }
    (ok, problems)
}

fn load_package(path: &Path, key: &VerifyingKey, version: &str) -> Result<Option<AgentUpdate>> {
    let release = SignedRelease::load(path)?;
    let r = release.verify(key)?;
    if r.product != Product::Agent {
        return Ok(None);
    }
    ensure!(r.version == version, "agent en version {}, la console est en {version}", r.version);
    let program = path.with_extension("");
    let data = std::fs::read(&program).map_err(|e| anyhow!("programme {} illisible ({e})", program.display()))?;
    ensure!(data.len() as u64 == r.size && files::sha256_hex(&data) == r.sha256, "le programme ne correspond pas à sa description signée");
    let name = program.file_name().unwrap_or_default().to_string_lossy().to_string();
    let file = FileOffer { id: format!("maj-{}-{}", r.platform, r.version), name, size: r.size, sha256: r.sha256.clone() };
    Ok(Some(AgentUpdate { platform: r.platform, version: r.version, offer: UpdateOffer { manifest: release.manifest, sig: release.sig, file }, path: program }))
}

/// « Windows », « Linux », d'après `windows-x86_64`.
fn platform_label(platform: &str) -> String {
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
    /// Agents livrés avec la console, et ce qui a été écarté.
    pub fn set_packages(&mut self, packages: Vec<AgentUpdate>, problems: Vec<String>) {
        for p in &problems {
            log::warn!("mise à jour écartée : {p}");
        }
        self.packages = packages;
        self.package_problems = problems;
    }

    /// Version à proposer à ce poste : celle de la console pour son
    /// système, s'il est plus ancien.
    fn package_for(&self, member: &str) -> Option<&AgentUpdate> {
        let info = &self.online.get(member)?.presence.info;
        self.packages
            .iter()
            .find(|p| p.platform == info.platform)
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
        let Some(p) = self.packages.iter().find(|p| p.offer.file.id == file) else { return false };
        let (path, size) = (p.path.clone(), p.offer.file.size);
        let len = len.min(CHUNK_SIZE) as usize;
        match files::read_at(&path, offset, len) {
            Ok(data) => {
                let received = (offset + data.len() as u64).min(size);
                self.send_binary(from, BinKind::Chunk, &encode_chunk(file, offset, &data));
                if !matches!(self.tracks.get(from), Some(Track::Ready | Track::Installing)) {
                    self.tracks.insert(from.into(), Track::Downloading { received, size });
                }
            }
            Err(e) => log::warn!("mise à jour {} illisible : {e:#}", path.display()),
        }
        true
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
            packages: self.packages.iter().map(|p| PackageView { platform: platform_label(&p.platform), version: p.version.clone() }).collect(),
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
    fn package(key: &ProjectKey, dir: &Path, data: &[u8]) -> AgentUpdate {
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
