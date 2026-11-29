//! Mise à jour d'une console jointe par la console qui porte le relais
//! (SPEC.md, MAJ-9 à MAJ-11 ; IMPL.md, 7.7).
//!
//! La console jointe reçoit la version ([`ConsoleUpdate::Offer`]) et la
//! confie au même [`Updater`] que l'agent : signature du projet, système,
//! version plus récente, puis téléchargement morceau par morceau et
//! empreinte (MAJ-2). La version prête attend que la console ne soit dans
//! aucune séance, la sienne ou celle d'une autre (MAJ-11). Ensuite :
//! - si le relais parle une version plus récente du protocole, la console
//!   ne peut plus rien faire avec lui : elle s'installe aussitôt ;
//! - sinon, l'enseignant choisit de redémarrer, ou elle s'installe au
//!   lancement suivant.
//!
//! L'installation elle-même, qui remplace l'exécutable et relance la
//! console, est faite par l'application ([`Engine::take_install`]).

use super::*;
use crate::view::SelfUpdateView;
use surveo_update::{Ready, Updater};
use surveo_identity::release::{Product, Release};
use surveo_identity::VerifyingKey;
use tokio::sync::mpsc;

pub(super) struct SelfUpdate {
    updater: Updater,
    /// Ce que l'[`Updater`] veut dire à la console qui porte le relais.
    rx: mpsc::UnboundedReceiver<AgentMsg>,
    /// L'enseignant a demandé de redémarrer pour l'installer.
    asked: bool,
    /// L'application l'installe : l'installation dure quelques secondes,
    /// le temps de voir la nouvelle version démarrer, et ne doit pas
    /// repartir à l'échéance suivante.
    installing: bool,
    /// Dernier refus ou échec, dit à l'enseignant.
    problem: Option<String>,
}

impl Engine {
    /// Console jointe : elle accepte les versions signées par `key` (la clé
    /// du projet), et reprend celle qu'elle avait gardée prête.
    pub fn enable_self_update(&mut self, key: VerifyingKey) {
        let (tx, rx) = mpsc::unbounded_channel();
        let updater = Updater::new(&self.store.dir, key, Product::Console, CONSOLE_VERSION, &this_platform(), tx);
        if let Some(r) = updater.ready() {
            log::info!("version {} de la console prête", r.version);
        }
        self.own_update = Some(SelfUpdate { updater, rx, asked: false, installing: false, problem: None });
    }

    /// Ce que l'[`Updater`] a à dire part vers la console qui porte le
    /// relais.
    fn flush_self_update(&mut self) {
        let Some(u) = self.own_update.as_mut() else { return };
        let mut out = vec![];
        while let Ok(m) = u.rx.try_recv() {
            match m {
                AgentMsg::Fetch { file, offset, len } => out.push(ConsoleUpdate::Fetch { file, offset, len }),
                AgentMsg::Updating { version, state } => {
                    if let UpdateState::Failed { reason } = &state {
                        u.problem = Some(format!("Mise à jour de cette console en {version} échouée : {reason}"));
                    }
                    out.push(ConsoleUpdate::Updating { version, state });
                }
                _ => {}
            }
        }
        for msg in out {
            self.send_raw(FromConsole::Update { to: None, msg });
        }
    }

    /// Version proposée par la console qui porte le relais (le relais ne
    /// remet une proposition que d'elle) : refusée avec le motif, ou
    /// téléchargée.
    pub(super) fn console_update_offered(&mut self, offer: UpdateOffer, now: u64) {
        if self.hosts_relay() {
            return;
        }
        let Some(u) = self.own_update.as_mut() else { return };
        let version = serde_json::from_str::<Release>(&offer.manifest).map(|r| r.version).unwrap_or_default();
        match u.updater.offer(offer, now) {
            Ok(()) => u.problem = None,
            Err(reason) => {
                u.problem = Some(format!("Mise à jour de cette console refusée : {reason}"));
                self.send_raw(FromConsole::Update { to: None, msg: ConsoleUpdate::Refused { version, reason } });
            }
        }
        self.flush_self_update();
    }

    /// Morceau de la version de la console : rend `true` s'il en est un.
    pub(super) fn self_update_chunk(&mut self, file: &str, offset: u64, data: &[u8], now: u64) -> bool {
        let Some(u) = self.own_update.as_mut() else { return false };
        let mine = u.updater.chunk(file, offset, data, now);
        self.flush_self_update();
        mine
    }

    /// Après une coupure : le morceau attendu est redemandé, et la console
    /// qui porte le relais apprend qu'une version est prête.
    pub(super) fn self_update_connected(&mut self, now: u64) {
        if let Some(u) = self.own_update.as_mut() {
            u.updater.set_connected(now);
        }
        self.flush_self_update();
    }

    pub(super) fn self_update_tick(&mut self, now: u64) {
        if let Some(u) = self.own_update.as_mut() {
            u.updater.tick(now);
        }
        self.flush_self_update();
    }

    /// Dans une séance, la sienne ou celle d'une autre console : rien ne
    /// s'installe (MAJ-11).
    fn in_session(&self) -> bool {
        self.session.is_some() || self.joined.is_some()
    }

    /// Version prête à installer au lancement, hors séance (MAJ-11).
    pub fn ready_at_start(&self) -> Option<Ready> {
        if self.in_session() {
            return None;
        }
        self.own_update.as_ref()?.updater.ready().cloned()
    }

    /// Redémarrer pour installer la version prête (MAJ-11).
    pub fn restart_for_update(&mut self) -> Result<()> {
        ensure!(!self.in_session(), "La mise à jour s'installera à la fin de la séance.");
        let u = self.own_update.as_mut().filter(|u| u.updater.ready().is_some()).ok_or_else(|| anyhow!("Aucune version de la console n'est prête."))?;
        u.asked = true;
        Ok(())
    }

    /// Version à installer maintenant : prête, hors séance, et soit
    /// demandée par l'enseignant, soit indispensable parce que le relais
    /// parle une version plus récente. La console qui porte le relais
    /// apprend qu'elle s'installe ; l'application remplace alors
    /// l'exécutable et relance la console.
    pub fn take_install(&mut self) -> Option<Ready> {
        if self.in_session() {
            return None;
        }
        let newer = self.relay_newer;
        let u = self.own_update.as_mut().filter(|u| !u.installing)?;
        let r = u.updater.ready().cloned().filter(|_| u.asked || newer)?;
        u.asked = false;
        u.installing = true;
        log::info!("installation de la version {} de la console", r.version);
        self.send_raw(FromConsole::Update { to: None, msg: ConsoleUpdate::Updating { version: r.version.clone(), state: UpdateState::Installing } });
        Some(r)
    }

    /// L'installation a échoué : la version est oubliée, la console qui
    /// porte le relais la reproposera.
    pub fn self_update_failed(&mut self, reason: String) {
        if let Some(u) = self.own_update.as_mut() {
            u.installing = false;
            u.updater.failed(reason.clone());
        }
        self.flush_self_update();
        self.notice("La mise à jour de cette console a échoué", Some(reason), true);
    }

    /// Ce que le bandeau de la console jointe dit de sa mise à jour.
    pub(super) fn self_update_view(&self) -> Option<SelfUpdateView> {
        let u = self.own_update.as_ref();
        let view = |text: String, can_restart: bool, warning: bool| Some(SelfUpdateView { text, can_restart, warning, blocking: self.relay_newer });
        if let Some((version, received, size)) = u.and_then(|u| u.updater.progress()) {
            return view(format!("Mise à jour de cette console en {version} : téléchargement {} %", received * 100 / size.max(1)), false, false);
        }
        if let Some(r) = u.and_then(|u| u.updater.ready()) {
            return match (self.in_session(), self.relay_newer) {
                (true, _) => view(format!("Version {} de la console prête : elle s'installe à la fin de la séance", r.version), false, false),
                (false, true) => view(format!("Mise à jour de cette console en {} : installation…", r.version), false, false),
                (false, false) => view(format!("Version {} de la console prête", r.version), true, false),
            };
        }
        if let Some(p) = u.and_then(|u| u.problem.clone()) {
            return view(p, false, true);
        }
        if self.relay_newer {
            return view("La console qui porte le relais est d'une version plus récente : cette console attend sa mise à jour.".into(), false, true);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use super::*;
    use surveo_identity::release::ProjectKey;
    use surveo_platform::files;

    const NEWER: &str = "99.0.0";

    fn offer(key: &ProjectKey, product: Product, version: &str, data: &[u8]) -> UpdateOffer {
        let sha = files::sha256_hex(data);
        let s = key.sign(&Release::new(product, &this_platform(), version, data.len() as u64, &sha));
        UpdateOffer { manifest: s.manifest, sig: s.sig, file: FileOffer { id: format!("maj-console-{version}"), name: "surveo-console".into(), size: data.len() as u64, sha256: sha } }
    }

    /// Console jointe, reliée au relais, et prête à se mettre à jour.
    fn joined_console() -> (Engine, Recorder, ProjectKey) {
        let (mut host, hrec, _) = engine();
        let (mut e, rec) = joined(&mut host, &hrec, &[Right::Teacher]);
        rec.raw();
        let key = ProjectKey::generate();
        e.enable_self_update(key.verifying_key());
        (e, rec, key)
    }

    fn updates(rec: &Recorder) -> Vec<ConsoleUpdate> {
        rec.raw()
            .into_iter()
            .filter_map(|m| match m {
                FromConsole::Update { to: None, msg } => Some(msg),
                _ => None,
            })
            .collect()
    }

    /// Sert les morceaux demandés, comme la console qui porte le relais.
    fn serve(e: &mut Engine, rec: &Recorder, data: &[u8]) -> Vec<ConsoleUpdate> {
        let mut other = vec![];
        loop {
            let msgs = updates(rec);
            if msgs.is_empty() {
                return other;
            }
            for m in msgs {
                match m {
                    ConsoleUpdate::Fetch { file, offset, len } => {
                        let end = (offset as usize + len as usize).min(data.len());
                        assert!(e.self_update_chunk(&file, offset, &data[offset as usize..end], T0));
                    }
                    m => other.push(m),
                }
            }
        }
    }

    #[test]
    fn a_close_version_waits_for_the_teacher_or_the_next_start() {
        let (mut e, rec, key) = joined_console();
        let data = vec![3u8; CHUNK_SIZE as usize + 5];
        e.handle(ToConsole::Update { from: "console-hote".into(), msg: ConsoleUpdate::Offer { update: offer(&key, Product::Console, NEWER, &data) } }, T0);
        assert!(e.self_update_view().unwrap().text.contains("téléchargement 0 %"));
        let other = serve(&mut e, &rec, &data);
        assert_eq!(other, vec![ConsoleUpdate::Updating { version: NEWER.into(), state: UpdateState::Ready }]);

        // Même protocole que le relais : rien ne s'installe sans l'enseignant.
        assert!(e.take_install().is_none());
        let v = e.self_update_view().unwrap();
        assert!(v.can_restart && !v.blocking && v.text == format!("Version {NEWER} de la console prête"), "{v:?}");
        e.restart_for_update().unwrap();
        let r = e.take_install().unwrap();
        assert_eq!(std::fs::read(&r.path).unwrap(), data);
        assert_eq!(updates(&rec), vec![ConsoleUpdate::Updating { version: NEWER.into(), state: UpdateState::Installing }]);

        // Gardée pour le lancement suivant.
        let mut again = Engine::new(Store::new(e.store.dir.clone()), T0).unwrap();
        again.enable_self_update(key.verifying_key());
        assert_eq!(again.ready_at_start().map(|r| r.version), Some(NEWER.into()));
    }

    #[test]
    fn a_console_left_behind_by_the_relay_installs_outside_sessions() {
        let (mut e, rec, key) = joined_console();
        e.relay_protocol(PROTOCOL_VERSION + 1, T0);
        let v = e.self_update_view().unwrap();
        assert!(v.blocking && v.warning && v.text.contains("attend sa mise à jour"), "{v:?}");
        assert!(e.open_session(T0 + 3_600_000, T0).unwrap_err().to_string().contains("doit d'abord être mise à jour"));

        // Prête pendant une séance (la sienne, ouverte avant) : elle attend sa fin.
        e.relay_protocol(PROTOCOL_VERSION, T0);
        e.open_session(T0 + 3_600_000, T0).unwrap();
        e.relay_protocol(PROTOCOL_VERSION + 1, T0);
        let data = b"console".to_vec();
        e.handle(ToConsole::Update { from: "console-hote".into(), msg: ConsoleUpdate::Offer { update: offer(&key, Product::Console, NEWER, &data) } }, T0);
        serve(&mut e, &rec, &data);
        assert!(e.take_install().is_none(), "pas pendant une séance");
        assert!(e.ready_at_start().is_none());
        assert!(e.self_update_view().unwrap().text.ends_with("elle s'installe à la fin de la séance"));
        assert!(e.restart_for_update().is_err());
        e.close_session(T0, false).unwrap();
        assert_eq!(e.take_install().map(|r| r.version), Some(NEWER.into()), "aussitôt la séance close");
        // Pendant l'installation, l'échéance suivante ne la relance pas.
        assert!(e.take_install().is_none(), "une seule installation à la fois");

        // L'installation échoue : la version est oubliée, et l'échec est dit.
        e.self_update_failed("la nouvelle version ne se lance pas".into());
        assert!(matches!(&updates(&rec)[..], [.., ConsoleUpdate::Updating { state: UpdateState::Failed { .. }, .. }]));
        assert!(e.self_update_view().unwrap().text.contains("échouée"));
        assert!(e.take_notices().iter().any(|n| n.warning && n.text == "La mise à jour de cette console a échoué"));
    }

    #[test]
    fn an_unsigned_or_foreign_version_is_refused() {
        let (mut e, rec, key) = joined_console();
        let data = b"console";
        let refused = |e: &mut Engine, offer: UpdateOffer| {
            e.handle(ToConsole::Update { from: "console-hote".into(), msg: ConsoleUpdate::Offer { update: offer } }, T0);
            match &updates(&rec)[..] {
                [ConsoleUpdate::Refused { reason, .. }] => reason.clone(),
                other => panic!("{other:?}"),
            }
        };
        assert!(refused(&mut e, offer(&ProjectKey::generate(), Product::Console, NEWER, data)).contains("signature"));
        assert!(refused(&mut e, offer(&key, Product::Agent, NEWER, data)).contains("pas une mise à jour de ce programme"));
        assert!(refused(&mut e, offer(&key, Product::Console, "0.0.1", data)).contains("pas plus récente"));
        assert!(e.self_update_view().unwrap().text.starts_with("Mise à jour de cette console refusée"));
    }
}
