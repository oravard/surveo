//! Détection de harcèlement et de détresse (SPEC.md, 5.4 ; IMPL.md, 5.3),
//! côté console.
//!
//! Le module (modèle, ONNX Runtime de chaque système) est livré avec la
//! console, signé par le projet Surveo ([`load_module`]). Le rôle
//! établissement l'active dans la configuration de l'établissement, avec
//! les consoles désignées qui reçoivent les alertes (SENS-12, SENS-14). La
//! console qui porte le relais le dit à chaque poste de salle qui se
//! connecte, et à tous à chaque changement ([`Command::Vigil`]), puis sert
//! les morceaux des fichiers que les postes tirent.
//!
//! Les postes analysent eux-mêmes et n'envoient que des alertes, que le
//! relais ne remet qu'aux consoles qu'elles nomment. Une alerte reste en
//! mémoire jusqu'à « Vu » ou la fermeture de la console : rien n'est
//! écrit sur le disque ni au journal (SENSC-1).

use super::*;
use crate::view::{VigilAlertView, VigilView};
use std::path::{Path, PathBuf};
use surveo_identity::release::{SignedModule, MODULE_FILE};
use surveo_identity::VerifyingKey;
use surveo_platform::files;

/// Alertes gardées au plus, la plus récente d'abord.
const ALERTS_KEPT: usize = 50;
/// Consoles désignées au plus.
const RECIPIENTS_MAX: usize = 20;

/// Réglage de l'établissement, dans sa configuration signée (RECONF-6).
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct VigilConfig {
    /// Consoles désignées, en plus de la console responsable de la séance.
    #[serde(default)]
    pub recipients: Vec<MemberId>,
}

/// Module livré avec la console, vérifié au démarrage.
#[derive(Clone, Debug)]
pub struct VigilModule {
    pub version: String,
    manifest: String,
    sig: String,
    /// Chaque fichier : ce que le poste tire, son système, et où il est.
    files: Vec<(FileOffer, Option<String>, PathBuf)>,
}

impl VigilModule {
    fn offer_for(&self, platform: &str) -> Option<ModuleOffer> {
        let files: Vec<FileOffer> = self.files.iter().filter(|(_, p, _)| p.as_deref().is_none_or(|p| p == platform)).map(|(o, _, _)| o.clone()).collect();
        // Sans moteur pour ce système, il n'y a rien à proposer.
        self.files.iter().any(|(_, p, _)| p.as_deref() == Some(platform)).then(|| ModuleOffer { manifest: self.manifest.clone(), sig: self.sig.clone(), files })
    }

    /// Taille du module pour un poste de ce système.
    fn size_for(&self, platform: &str) -> u64 {
        self.files.iter().filter(|(_, p, _)| p.as_deref().is_none_or(|p| p == platform)).map(|(o, _, _)| o.size).sum()
    }
}

/// Module rangé dans `dir` (`module-vigilance`, à côté de la console) :
/// signé par le projet, et chacun de ses fichiers présent à la bonne
/// taille. Les postes vérifient l'empreinte de chaque fichier à l'arrivée.
/// Aucun module : rien.
pub fn load_module(dir: &Path, key: &VerifyingKey) -> Result<Option<VigilModule>> {
    let path = dir.join(MODULE_FILE);
    if !path.exists() {
        return Ok(None);
    }
    let signed = SignedModule::load(&path)?;
    let m = signed.verify(key)?;
    let mut out = vec![];
    for f in &m.files {
        let p = match &f.platform {
            Some(platform) => dir.join(platform).join(&f.name),
            None => dir.join(&f.name),
        };
        let len = std::fs::metadata(&p).map(|x| x.len()).map_err(|_| anyhow!("{} manque", p.display()))?;
        ensure!(len == f.size, "{} ne correspond pas à la description signée", p.display());
        let offer = FileOffer { id: format!("vigil-{}", &f.sha256[..16.min(f.sha256.len())]), name: f.name.clone(), size: f.size, sha256: f.sha256.clone() };
        out.push((offer, f.platform.clone(), p));
    }
    Ok(Some(VigilModule { version: m.version, manifest: signed.manifest, sig: signed.sig, files: out }))
}

/// Alerte reçue par cette console.
pub(super) struct Received {
    id: String,
    at_ms: u64,
    member: MemberId,
    alert: VigilAlert,
}

impl Engine {
    /// Module livré avec la console, ou ce qui l'a fait écarter.
    pub fn set_vigil_module(&mut self, module: Result<Option<VigilModule>>) {
        match module {
            Ok(m) => {
                if let Some(m) = &m {
                    log::info!("module de vigilance {} livré avec la console", m.version);
                }
                self.vigil_module = m;
                self.vigil_problem = None;
            }
            Err(e) => {
                log::warn!("module de vigilance écarté : {e:#}");
                self.vigil_module = None;
                self.vigil_problem = Some(format!("{e:#}"));
            }
        }
    }

    /// Ce que la console qui porte le relais dit à ce poste du module :
    /// rien si elle ne peut pas le lui livrer.
    fn vigil_setting_for(&self, member: &str) -> Option<VigilSetting> {
        let o = self.online.get(member)?;
        if o.presence.outdated() {
            return None;
        }
        let Some(config) = &self.vigil else { return Some(VigilSetting::default()) };
        // Sur un poste personnel, le module ne s'applique pas (IA-6).
        if o.presence.info.kind == PosteKind::Personnel {
            return Some(VigilSetting::default());
        }
        let module = self.vigil_module.as_ref()?.offer_for(&o.presence.info.platform)?;
        Some(VigilSetting { module: Some(module), recipients: config.recipients.clone() })
    }

    /// Dit le réglage aux postes connectés nommés, ou à tous : seule la
    /// console qui porte le relais le fait, comme les mises à jour.
    pub(super) fn send_vigil(&mut self, members: Option<&[MemberId]>) {
        if !self.hosts_relay() {
            return;
        }
        let targets: Vec<MemberId> = match members {
            Some(m) => m.to_vec(),
            None => self.online.keys().cloned().collect(),
        };
        for member in targets {
            if let Some(vigil) = self.vigil_setting_for(&member) {
                self.send(Target::Members(vec![member]), Command::Vigil { vigil });
            }
        }
    }

    /// État du module annoncé par un poste. Un poste qui a encore le module
    /// alors que l'établissement l'a désactivé l'apprend, et l'efface.
    pub(super) fn vigil_status(&mut self, from: &str, state: Option<VigilState>) {
        let Some(o) = self.online.get_mut(from) else { return };
        let news = o.vigil.is_none() && state.is_some();
        o.vigil = state;
        if news && self.vigil.is_none() {
            self.send_vigil(Some(&[from.to_string()]));
        }
    }

    /// Morceau du module demandé par un poste : rend `true` si le fichier
    /// en est un.
    pub(super) fn vigil_fetch(&self, from: &str, file: &str, offset: u64, len: u32) -> bool {
        if !self.hosts_relay() {
            return false;
        }
        let Some((_, _, path)) = self.vigil_module.as_ref().and_then(|m| m.files.iter().find(|(o, _, _)| o.id == file)) else { return false };
        match files::read_at(path, offset, len.min(CHUNK_SIZE) as usize) {
            Ok(data) => self.send_binary(from, BinKind::Chunk, &encode_chunk(file, offset, &data)),
            Err(e) => log::warn!("module de vigilance illisible ({}) : {e:#}", path.display()),
        }
        true
    }

    /// Alerte d'un poste (SENS-14, SENS-15) : gardée en mémoire et annoncée
    /// sans détail.
    pub(super) fn vigil_alert(&mut self, from: &str, to: &[MemberId], alert: VigilAlert, now: u64) {
        let me = self.profile.as_ref().map(|p| p.console.credential.cert.member.clone());
        if !me.is_some_and(|m| to.contains(&m)) {
            return;
        }
        self.vigil_alerts.push_front(Received { id: random_id(), at_ms: now, member: from.into(), alert });
        self.vigil_alerts.truncate(ALERTS_KEPT);
        self.notice("Alerte de vigilance", None, true);
    }

    /// « Vu » : l'alerte est oubliée.
    pub fn dismiss_vigil_alert(&mut self, id: &str) {
        self.vigil_alerts.retain(|a| a.id != id);
    }

    /// Le rôle établissement active ou désactive le module, et désigne les
    /// consoles qui reçoivent les alertes (SENS-12, SENS-14).
    pub fn set_etab_vigil(&mut self, on: bool, recipients: &[MemberId]) -> Result<()> {
        self.edit(ConfigEdit::SetVigil { on, recipients: recipients.to_vec() })
    }

    pub(super) fn vigil_alerts_view(&self) -> Vec<VigilAlertView> {
        let mine = self.session.as_ref().map(|s| s.id.clone());
        self.vigil_alerts
            .iter()
            .map(|a| {
                let station = self.rooms.iter().find_map(|r| r.stations.iter().find(|s| s.member == a.member).map(|s| (r.name.clone(), format!("Poste {:02}", s.number))));
                let (room, station) = station.unwrap_or_else(|| (String::new(), self.online.get(&a.member).map_or("Poste inconnu".into(), |o| o.presence.info.label.clone())));
                VigilAlertView {
                    id: a.id.clone(),
                    at_ms: a.at_ms,
                    level: a.alert.level,
                    motive: a.alert.motive,
                    station,
                    room,
                    teacher: (mine.as_ref() != Some(&a.alert.session)).then(|| a.alert.teacher.clone()),
                }
            })
            .collect()
    }

    /// La carte d'Administrer : réglage, module, postes prêts (SENS-13).
    pub(super) fn vigil_view(&self) -> VigilView {
        let salle = self.online.values().filter(|o| !o.presence.outdated() && o.presence.info.kind == PosteKind::Salle);
        let (mut online, mut ready, mut downloading, mut failed) = (0, 0, 0, vec![]);
        for o in salle {
            online += 1;
            match &o.vigil {
                Some(VigilState::Ready) => ready += 1,
                Some(VigilState::Downloading { .. }) => downloading += 1,
                Some(VigilState::Failed { reason }) => failed.push(format!("{} : {reason}", self.station_name(&o.presence.member))),
                None => {}
            }
        }
        let module = self.vigil_module.as_ref().map(|m| {
            let size = ["linux-x86_64", "windows-x86_64"].iter().map(|p| m.size_for(p)).max().unwrap_or(0);
            format!("version {}, {} par poste", m.version, files::size_text(size))
        });
        VigilView {
            on: self.vigil.is_some(),
            recipients: self.vigil.as_ref().map(|v| v.recipients.clone()).unwrap_or_default(),
            module: module.filter(|_| self.hosts_relay()),
            problem: self.vigil_problem.clone().filter(|_| self.hosts_relay()),
            online,
            ready,
            downloading,
            failed,
        }
    }
}

/// Applique le réglage ; rend ce qu'en retient le journal d'audit.
pub(super) fn apply_vigil(vigil: &mut Option<VigilConfig>, on: bool, recipients: &[MemberId], names: impl Fn(&str) -> String) -> Result<(String, String)> {
    let mut list: Vec<MemberId> = vec![];
    for r in recipients.iter().filter(|r| !r.trim().is_empty()) {
        if !list.contains(r) {
            list.push(r.clone());
        }
    }
    ensure!(list.len() <= RECIPIENTS_MAX, "Désignez au plus {RECIPIENTS_MAX} consoles.");
    let before = vigil.clone();
    *vigil = on.then(|| VigilConfig { recipients: list.clone() });
    let who = if list.is_empty() { "Console responsable de la séance".to_string() } else { format!("Console responsable de la séance, {}", list.iter().map(|m| names(m)).collect::<Vec<_>>().join(", ")) };
    Ok(match (before.is_some(), on) {
        (false, true) => ("Détection de harcèlement et de détresse activée".into(), who),
        (true, false) => ("Détection de harcèlement et de détresse désactivée".into(), "Tout l'établissement".into()),
        (true, true) => ("Destinataires des alertes de vigilance modifiés".into(), who),
        (false, false) => ("Détection de harcèlement et de détresse désactivée".into(), "Tout l'établissement".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use super::*;
    use surveo_identity::release::{Module, ModuleFile, ProjectKey};

    /// Dossier d'un module signé par `key`, comme dans l'archive.
    fn module_dir(key: &ProjectKey) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("surveo-module-{}", random_id()));
        let files: [(&str, Option<&str>, &[u8]); 3] = [("modele.onnx", None, b"modele"), ("libonnxruntime.so", Some("linux-x86_64"), b"moteur"), ("onnxruntime.dll", Some("windows-x86_64"), b"moteur windows")];
        let mut described = vec![];
        for (name, platform, data) in files {
            let d = platform.map_or(dir.clone(), |p| dir.join(p));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join(name), data).unwrap();
            described.push(ModuleFile { name: name.into(), platform: platform.map(Into::into), size: data.len() as u64, sha256: files::sha256_hex(data) });
        }
        let m = Module { v: 1, module: "vigilance".into(), version: "1".into(), labels: vec!["neutre".into()], files: described };
        surveo_identity::save_json(&dir.join(MODULE_FILE), &key.sign_module(&m), false).unwrap();
        dir
    }

    fn vigil_sent(rec: &Recorder) -> Vec<(Target, VigilSetting)> {
        rec.take()
            .into_iter()
            .filter_map(|(t, c)| match c {
                Command::Vigil { vigil } => Some((t, vigil)),
                _ => None,
            })
            .collect()
    }

    fn names(s: &VigilSetting) -> Vec<String> {
        s.module.as_ref().map(|m| m.files.iter().map(|f| f.name.clone()).collect()).unwrap_or_default()
    }

    fn status(e: &mut Engine, member: &str, vigil: Option<VigilState>) {
        let msg = AgentMsg::Status { session: None, screen: ScreenState::Off, web: WebState::Off, tp: None, files: vec![], help: None, share: ShareState::Off, game: None, vigil };
        e.handle(ToConsole::FromAgent { from: member.into(), msg }, T0);
    }

    #[test]
    fn the_module_is_checked_when_the_console_starts() {
        let key = ProjectKey::generate();
        let dir = module_dir(&key);
        let m = load_module(&dir, &key.verifying_key()).unwrap().unwrap();
        assert_eq!(names(&VigilSetting { module: m.offer_for("linux-x86_64"), recipients: vec![] }), ["modele.onnx", "libonnxruntime.so"]);
        assert!(m.offer_for("macos-aarch64").is_none(), "pas de moteur pour ce système");
        assert!(load_module(&dir, &ProjectKey::generate().verifying_key()).unwrap_err().to_string().contains("signature"));
        std::fs::write(dir.join("modele.onnx"), b"autre modele").unwrap();
        assert!(load_module(&dir, &key.verifying_key()).unwrap_err().to_string().contains("description signée"));
        assert!(load_module(&dir.join("absent"), &key.verifying_key()).unwrap().is_none());
    }

    #[test]
    fn the_establishment_activates_it_and_the_holder_offers_it_to_room_stations() {
        let key = ProjectKey::generate();
        let (mut host, rec, _) = engine();
        host.set_vigil_module(load_module(&module_dir(&key), &key.verifying_key()));
        let mut p = presence(&host, "a");
        host.handle(ToConsole::Online { agent: p.clone() }, T0);
        assert!(vigil_sent(&rec).is_empty(), "désactivé par défaut : rien à dire (SENS-2)");
        let (mut teacher, _) = joined(&mut host, &rec, &[Right::Teacher]);
        assert!(teacher.set_etab_vigil(true, &[]).unwrap_err().to_string().contains("rôle établissement"));

        // Activé : chaque poste connecté reçoit le module de son système et
        // les consoles désignées ; le journal le consigne (SENS-12).
        host.set_etab_vigil(true, &["console-vs".into(), "console-vs".into()]).unwrap();
        let sent = vigil_sent(&rec);
        assert_eq!(sent.len(), 1);
        assert_eq!((names(&sent[0].1), sent[0].1.recipients.clone()), (vec!["modele.onnx".to_string(), "libonnxruntime.so".into()], vec!["console-vs".to_string()]));
        let audit = host.view().audit.unwrap();
        assert_eq!((audit[0].action.as_str(), audit[0].target.as_str()), ("Détection de harcèlement et de détresse activée", "Console responsable de la séance, console-vs"));
        // Un poste Windows qui arrive reçoit son moteur ; un poste personnel,
        // rien (IA-6).
        p.member = "w".into();
        p.info.platform = "windows-x86_64".into();
        host.handle(ToConsole::Online { agent: p.clone() }, T0);
        assert_eq!(names(&vigil_sent(&rec)[0].1), ["modele.onnx", "onnxruntime.dll"]);
        p.member = "perso".into();
        p.info.kind = PosteKind::Personnel;
        host.handle(ToConsole::Online { agent: p }, T0);
        assert_eq!(vigil_sent(&rec)[0].1, VigilSetting::default());

        // Les postes tirent les morceaux de la console qui porte le relais.
        let id = sent[0].1.module.as_ref().unwrap().files[0].id.clone();
        host.handle(ToConsole::FromAgent { from: "a".into(), msg: AgentMsg::Fetch { file: id.clone(), offset: 0, len: 4 } }, T0);
        let frame = rec.1.lock().unwrap().pop().unwrap();
        let (_, to, payload) = decode_console_frame(&frame).unwrap();
        assert_eq!((to, decode_chunk(payload).unwrap()), ("a", (id.as_str(), 0, &b"mode"[..])));

        // La carte dit où en sont les postes de salle.
        status(&mut host, "a", Some(VigilState::Ready));
        status(&mut host, "w", Some(VigilState::Downloading { received: 1, size: 9 }));
        let v = host.view().vigil.unwrap();
        assert_eq!((v.on, v.online, v.ready, v.downloading, v.recipients.len()), (true, 2, 1, 1, 1));
        assert!(v.module.unwrap().starts_with("version 1"));

        // Désactivé : tous l'apprennent et l'effacent ; un poste qui revient
        // avec le module aussi.
        host.set_etab_vigil(false, &[]).unwrap();
        assert!(vigil_sent(&rec).iter().all(|(_, s)| *s == VigilSetting::default()));
        assert_eq!(host.view().audit.unwrap()[0].action, "Détection de harcèlement et de détresse désactivée");
        status(&mut host, "a", None);
        status(&mut host, "a", Some(VigilState::Ready));
        assert_eq!(vigil_sent(&rec), [(Target::Members(vec!["a".into()]), VigilSetting::default())]);
    }

    #[test]
    fn a_joined_establishment_console_activates_it_through_the_holder() {
        let (mut host, rec, _) = engine();
        let (mut etab, erec) = joined(&mut host, &rec, &[Right::Establishment]);
        etab.set_etab_vigil(true, &[]).unwrap();
        let Some(FromConsole::Edit { id, edit }) = erec.raw().pop() else { panic!("demande attendue") };
        let member = etab.profile.clone().unwrap().console.credential.cert.member;
        host.handle(ToConsole::Edit { from: member, name: "Mme Martin".into(), rights: vec![Right::Establishment], id, edit }, T0);
        assert!(host.view().vigil.unwrap().on);
        let config = rec.raw().into_iter().find_map(|m| match m {
            FromConsole::Config { config } => Some(config),
            _ => None,
        });
        etab.handle(ToConsole::Config { config: config.unwrap() }, T0);
        let v = etab.view().vigil.unwrap();
        assert!(v.on && v.module.is_none(), "le module est chez la console qui porte le relais");
    }

    #[test]
    fn alerts_reach_this_console_only_when_named_and_are_forgotten() {
        let (mut e, _rec, dir) = engine();
        let sid = in_session(&mut e, &["a"]);
        e.take_notices();
        let me = e.profile.clone().unwrap().console.credential.cert.member;
        let alert = |session: &str| VigilAlert { session: session.into(), teacher: "M. Petit".into(), level: AlertLevel::Concerning, motive: AlertMotive::Distress };
        e.handle(ToConsole::FromAgent { from: "a".into(), msg: AgentMsg::Alert { to: vec!["autre".into()], alert: alert(&sid) } }, T0);
        assert!(e.view().vigil_alerts.is_empty());

        e.handle(ToConsole::FromAgent { from: "a".into(), msg: AgentMsg::Alert { to: vec![me.clone()], alert: alert(&sid) } }, T0 + 5);
        let n = e.take_notices().pop().unwrap();
        assert_eq!((n.text.as_str(), n.detail), ("Alerte de vigilance", None), "annoncée sans détail (SENS-15)");
        let v = e.view().vigil_alerts;
        assert_eq!((v[0].station.as_str(), v[0].room.as_str(), v[0].teacher.clone(), v[0].level), ("Poste 01", "B204", None, AlertLevel::Concerning));
        // Une console désignée lit la séance dont l'alerte vient.
        e.handle(ToConsole::FromAgent { from: "a".into(), msg: AgentMsg::Alert { to: vec![me], alert: alert("autre-seance") } }, T0 + 9);
        assert_eq!(e.view().vigil_alerts[0].teacher.as_deref(), Some("M. Petit"));

        // « Vu » l'oublie ; rien n'en reste après un redémarrage (SENSC-1).
        let id = e.view().vigil_alerts[0].id.clone();
        e.dismiss_vigil_alert(&id);
        assert_eq!(e.view().vigil_alerts.len(), 1);
        let again = Engine::new(Store::new(dir), T0).unwrap();
        assert!(again.view().vigil_alerts.is_empty());
        assert!(!again.view().audit.unwrap().iter().any(|a| a.action.contains("lerte")));
    }
}
