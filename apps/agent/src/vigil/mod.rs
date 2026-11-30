//! Détection de harcèlement et de détresse sur le poste (SPEC.md, 5.4 ;
//! IMPL.md, 5.3).
//!
//! - [`module`] : le module signé, tiré par le relais, gardé, effacé ;
//! - [`sentences`] : les phrases terminées du champ où l'élève écrit ;
//! - [`model`] : le classifieur, par ONNX Runtime ;
//! - [`alerts`] : motifs, niveaux, répétitions.
//!
//! [`Vigil`] tient le réglage de l'établissement et la séance ; le fil
//! d'analyse ([`spawn`]) relit chaque seconde le champ qui a le focus
//! pendant les séances où l'analyse a lieu (SENS-11), et n'envoie que des
//! alertes, à la console responsable et aux consoles désignées (SENS-14).
//! Le texte ne quitte pas le poste et n'est écrit nulle part (SENS-3).

pub mod alerts;
pub mod model;
pub mod module;
pub mod sentences;

use crate::core::Ui;
use crate::restrict::Restrictor;
use model::Classify;
use module::{Installed, ModuleStore};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use surveo_identity::VerifyingKey;
use surveo_platform::typing::{Field, Typing};
use surveo_protocol::*;
use tokio::sync::mpsc;

/// Le champ qui a le focus est relu à ce rythme.
pub const READ_PERIOD: Duration = Duration::from_secs(1);

/// Source du texte du champ où l'élève écrit.
pub trait FieldSource: Send {
    fn focused(&mut self) -> Option<Field>;
}

impl FieldSource for Typing {
    fn focused(&mut self) -> Option<Field> {
        Typing::focused(self)
    }
}

/// Ce que l'analyse met en place au début d'une séance : le classifieur et
/// la lecture du texte. Remplaçable pour les essais.
pub type Engine = Arc<dyn Fn(&Installed) -> Result<(Box<dyn Classify>, Box<dyn FieldSource>), String> + Send + Sync>;

/// Classifieur ONNX et lecture par l'accessibilité ; `marker` note le
/// réglage d'accessibilité à rétablir (Linux).
pub fn system_engine(marker: PathBuf) -> Engine {
    Arc::new(move |i: &Installed| {
        let model = model::OnnxModel::load(i)?;
        let typing = Typing::start(&marker)?;
        Ok((Box::new(model) as Box<dyn Classify>, Box::new(typing) as Box<dyn FieldSource>))
    })
}

struct Watched {
    id: SessionId,
    teacher: String,
    /// Console responsable de la séance, qui reçoit les alertes.
    lead: MemberId,
}

/// Ce que l'analyse doit faire maintenant.
#[derive(Clone)]
struct Plan {
    installed: Installed,
    session: SessionId,
    teacher: String,
    to: Vec<MemberId>,
}

pub struct Vigil {
    store: ModuleStore,
    kind: PosteKind,
    session: Option<Watched>,
    changes: mpsc::Sender<()>,
    /// Dernière dizaine de pour cent signalée d'un téléchargement.
    shown_percent: Option<u64>,
}

impl Vigil {
    pub fn new(dir: PathBuf, key: VerifyingKey, platform: &str, kind: PosteKind, tx: mpsc::UnboundedSender<AgentMsg>, changes: mpsc::Sender<()>) -> Self {
        let mut store = ModuleStore::new(dir, key, platform, tx);
        // Sur un poste personnel, le module ne s'applique pas (IA-6).
        if kind == PosteKind::Personnel && store.ready().is_some() {
            let _ = store.set(VigilSetting::default(), 0);
        }
        Self { store, kind, session: None, changes, shown_percent: None }
    }

    fn changed(&self) {
        let _ = self.changes.try_send(());
    }

    /// Réglage de l'établissement (SENS-12, SENS-13).
    pub fn set(&mut self, setting: VigilSetting, now: u64) -> Result<(), String> {
        if self.kind == PosteKind::Personnel && setting.module.is_some() {
            return Err("poste personnel : le module ne s'y applique pas".into());
        }
        let r = self.store.set(setting, now);
        self.changed();
        r
    }

    /// Morceau reçu : rend `true` s'il appartient au module.
    pub fn chunk(&mut self, file: &str, offset: u64, data: &[u8], now: u64) -> bool {
        let before = self.store.state().map(|s| std::mem::discriminant(&s));
        if !self.store.chunk(file, offset, data, now) {
            return false;
        }
        let tens = self.store.percent().map(|p| p / 10);
        if before != self.store.state().map(|s| std::mem::discriminant(&s)) || tens != self.shown_percent {
            self.shown_percent = tens;
            self.changed();
        }
        true
    }

    pub fn tick(&mut self, now: u64) {
        self.store.tick(now);
    }

    pub fn set_connected(&mut self, now: u64) {
        self.store.set_connected(now);
    }

    /// Le poste entre dans une séance, de la console `lead` (SENS-14). Un
    /// modèle qui n'a pas pu se charger est réessayé à chaque séance.
    pub fn begin(&mut self, id: &str, teacher: &str, lead: &str) {
        if self.session.as_ref().is_none_or(|s| s.id != id) {
            self.store.clear_load_error();
        }
        self.session = Some(Watched { id: id.into(), teacher: teacher.into(), lead: lead.into() });
    }

    pub fn end(&mut self) {
        self.session = None;
    }

    pub fn state(&self) -> Option<VigilState> {
        match self.store.load_error() {
            Some(reason) => Some(VigilState::Failed { reason: reason.into() }),
            None => self.store.state(),
        }
    }

    /// Analyse à mener : dans une séance, hors examen, sur un poste de
    /// salle, le module prêt (SENS-11).
    fn plan(&self, exam: bool) -> Option<Plan> {
        let s = self.session.as_ref()?;
        if exam || self.kind != PosteKind::Salle || self.store.load_error().is_some() {
            return None;
        }
        let installed = self.store.ready()?.clone();
        let mut to = vec![s.lead.clone()];
        to.extend(self.store.recipients().iter().filter(|r| **r != s.lead).cloned());
        Some(Plan { installed, session: s.id.clone(), teacher: s.teacher.clone(), to })
    }

    /// L'analyse peut avoir lieu sur ce poste : module prêt, poste de salle.
    fn analysis_possible(&self) -> bool {
        self.kind == PosteKind::Salle && self.store.ready().is_some()
    }

    fn load_failed(&mut self, reason: String) {
        log::warn!("analyse impossible sur ce poste : {reason}");
        self.store.load_failed(reason);
        self.changed();
    }
}

/// Analyse en cours.
struct Running {
    session: SessionId,
    classifier: Box<dyn Classify>,
    source: Box<dyn FieldSource>,
    tracker: sentences::Tracker,
    scorer: alerts::Scorer,
}

/// Fil d'analyse : relit le champ qui a le focus à chaque `period`.
///
/// Tant que le module est prêt sur un poste de salle, les applications de
/// la session sont priées d'exposer leur accessibilité dès leur lancement :
/// Firefox ne le fait qu'à son démarrage, et un navigateur ouvert avant la
/// séance échapperait sinon à l'analyse (IMPL.md, 5.3). Le réglage est
/// rétabli quand le module part, ou au démarrage s'il en reste un.
pub fn spawn(vigil: Arc<Mutex<Vigil>>, restrictor: Arc<Mutex<Restrictor>>, ui: Arc<dyn Ui>, tx: mpsc::UnboundedSender<AgentMsg>, engine: Engine, period: Duration, a11y: Option<PathBuf>) {
    std::thread::Builder::new()
        .name("vigilance".into())
        .spawn(move || {
            let mut running: Option<Running> = None;
            // Séance dont l'élève a été informé (SENS-16).
            let mut informed: Option<SessionId> = None;
            let mut exposed: Option<bool> = None;
            loop {
                if let Some(marker) = &a11y {
                    let wanted = vigil.lock().unwrap().analysis_possible();
                    if exposed != Some(wanted) {
                        if wanted {
                            if let Err(e) = surveo_platform::typing::enable_accessibility(marker) {
                                log::warn!("{e}");
                            }
                        } else {
                            surveo_platform::typing::restore_leftover(marker);
                        }
                        exposed = Some(wanted);
                    }
                }
                std::thread::sleep(period);
                let exam = restrictor.lock().unwrap().exam_active();
                let plan = vigil.lock().unwrap().plan(exam);
                let Some(plan) = plan else {
                    if running.take().is_some() {
                        log::info!("analyse des textes arrêtée : modèle déchargé");
                        restrictor.lock().unwrap().set_vigil(false);
                        ui.vigil_notice(None);
                    }
                    if vigil.lock().unwrap().session.is_none() {
                        informed = None;
                    }
                    continue;
                };
                if running.as_ref().is_some_and(|r| r.session != plan.session) {
                    running = None;
                }
                if running.is_none() {
                    match engine(&plan.installed) {
                        Ok((classifier, source)) => {
                            log::info!("analyse des textes en place pour la séance {}", plan.session);
                            running = Some(Running { session: plan.session.clone(), classifier, source, tracker: Default::default(), scorer: Default::default() });
                            restrictor.lock().unwrap().set_vigil(true);
                            if informed.as_ref() != Some(&plan.session) {
                                informed = Some(plan.session.clone());
                                ui.vigil_notice(Some(&plan.teacher));
                            }
                        }
                        Err(e) => {
                            vigil.lock().unwrap().load_failed(e);
                            continue;
                        }
                    }
                }
                let r = running.as_mut().expect("analyse en cours");
                let now = crate::core::now_ms();
                let field = r.source.focused();
                for sentence in r.tracker.observe(field, now) {
                    let probs = match r.classifier.classify(&sentence) {
                        Ok(p) => p,
                        Err(e) => {
                            log::warn!("{e}");
                            continue;
                        }
                    };
                    let Some(motive) = alerts::motive(&plan.installed.module.labels, &probs) else { continue };
                    if let Some(level) = r.scorer.flag(motive, now) {
                        log::info!("alerte {level:?} ({motive:?}) envoyée à {} console(s)", plan.to.len());
                        let alert = VigilAlert { session: plan.session.clone(), teacher: plan.teacher.clone(), level, motive };
                        let _ = tx.send(AgentMsg::Alert { to: plan.to.clone(), alert });
                    }
                }
            }
        })
        .expect("fil d'analyse");
}
