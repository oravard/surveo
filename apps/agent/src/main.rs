//! Agent Surveo du poste élève : application sans fenêtre hors séance
//! (SPEC.md, AGENT-1), qui affiche l'indicateur de séance (REJ-4,
//! AGENT-2) et les restrictions en cours (MAIT-1), le numéro
//! d'identification (SALLE-4), l'écran en pause (ECRAN-1), les
//! notifications à l'élève (AGENT-4), le panneau élève (AGENT-3), le
//! sondage et le message au premier plan (SONDAGE-2, MSG-2), la
//! diffusion reçue (DIFF-2) et la demande d'accord pour montrer l'écran
//! d'un poste personnel (DIFF-4). L'image de la diffusion est servie par
//! le protocole `cast`.
//!
//! Usage : surveo-agent [--sur-place] [--dossier DOSSIER]
//!                      [--ecran-factice N] [--desinstaller]
//!
//! Lancé depuis un dossier qui contient le fichier de rattachement,
//! l'agent s'installe dans le compte de l'utilisateur, s'inscrit au
//! démarrage de session et se relance depuis là (INST-1, INST-3).
//! `--sur-place` le fait tourner sans l'installer ; `--dossier` change
//! son dossier (plusieurs agents sur un même poste, pour les essais), et
//! les fichiers distribués arrivent alors dans DOSSIER/Documents/Surveo au
//! lieu des Documents de l'élève ; `--ecran-factice` envoie des
//! miniatures de démonstration.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use surveo_agent::comm::CommView;
use surveo_agent::core::{self, AgentSetup, SessionView, Student, Ui};
use surveo_agent::peda::PanelView;
use surveo_agent::restrict::RestrictionsView;
use surveo_agent::setup;
use surveo_platform::Component;
use tauri::{Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

const INDICATOR: &str = "indicator";
const IDENTIFY: &str = "identify";
const NOTICE: &str = "notice";
const PANEL: &str = "panel";
const POLL: &str = "poll";
const MESSAGE: &str = "message";
const CAST: &str = "cast";
const CONSENT: &str = "consent";
/// Information de l'élève sur l'analyse des textes (SENS-16).
const VIGIL: &str = "vigil";
/// Fenêtres de l'écran en pause, une par écran : `pause-0`, `pause-1`…
const PAUSE: &str = "pause-";
/// L'agent est toujours sombre, barre de titre comprise, quel que soit
/// le thème du système (IMPL.md, 9.1).
const DARK: Option<tauri::Theme> = Some(tauri::Theme::Dark);
/// Taille de l'indicateur, déplié et réduit (AGENT-2) ; il gagne une
/// ligne quand des restrictions s'appliquent (MAIT-1).
const INDICATOR_SIZE: (f64, f64) = (680.0, 46.0);
const INDICATOR_MAX_WIDTH: f64 = 1100.0;
const INDICATOR_TALL: f64 = 74.0;
const INDICATOR_COMPACT: (f64, f64) = (200.0, 46.0);
const NOTICE_SIZE: (f64, f64) = (480.0, 64.0);
const PANEL_SIZE: (f64, f64) = (430.0, 640.0);
const POLL_SIZE: (f64, f64) = (480.0, 380.0);
const MESSAGE_SIZE: (f64, f64) = (500.0, 300.0);
const CAST_SIZE: (f64, f64) = (960.0, 600.0);
const CONSENT_SIZE: (f64, f64) = (480.0, 250.0);
const VIGIL_SIZE: (f64, f64) = (520.0, 290.0);
/// Durée d'affichage d'une notification.
const NOTICE_SECONDS: u64 = 8;

fn arg(name: &str) -> Option<String> {
    let mut it = std::env::args();
    while let Some(a) = it.next() {
        if a == name {
            return it.next();
        }
    }
    None
}

fn flag(name: &str) -> bool {
    std::env::args().any(|a| a == name)
}

#[derive(Default)]
struct AppState {
    session: Mutex<Option<SessionView>>,
    restrictions: Mutex<RestrictionsView>,
    compact: Mutex<bool>,
    pause: Mutex<Option<String>>,
    notice: Mutex<Option<String>>,
    /// Numéro de la dernière notification, pour ne fermer que la sienne.
    notice_gen: AtomicU64,
    error: Mutex<Option<String>>,
    panel: Mutex<Option<PanelView>>,
    comm: Mutex<Option<CommView>>,
    /// Dernière image de la diffusion reçue (protocole `cast`).
    cast_frame: Mutex<Option<Vec<u8>>>,
    student: Mutex<Option<Student>>,
    /// Enseignant de la séance où l'analyse des textes commence, tant que
    /// l'élève n'a pas lu l'information (SENS-16).
    vigil: Mutex<Option<String>>,
    /// File du fil des fenêtres, pour les commandes de l'interface.
    jobs: Mutex<Option<std::sync::mpsc::Sender<Job>>>,
}

/// Ce que l'indicateur affiche.
#[derive(serde::Serialize)]
struct IndicatorState {
    session: Option<SessionView>,
    restrictions: RestrictionsView,
    comm: Option<CommView>,
}

fn indicator_size(app: &tauri::AppHandle) -> (f64, f64) {
    let state = app.state::<AppState>();
    let sharing = state.comm.lock().unwrap().as_ref().is_some_and(|c| c.sharing.as_ref().is_some_and(|s| !s.asking));
    // Nommer les consoles jointes (MULTI-9) ne doit pas couper l'heure de
    // fin (REJ-4) : l'indicateur s'élargit d'autant, dans une limite.
    let with: usize = state.session.lock().unwrap().as_ref().map_or(0, |s| s.with.iter().map(|n| n.chars().count() + 4).sum());
    // De même pour la ligne des restrictions et des analyses (MAIT-1,
    // CLASS-11, SENS-16), écrite plus petit.
    let items: usize = state.restrictions.lock().unwrap().items.iter().map(|i| i.chars().count() + 3).sum();
    let width = (INDICATOR_SIZE.0 + with as f64 * 7.5).max(60.0 + items as f64 * 6.8).min(INDICATOR_MAX_WIDTH);
    if *state.compact.lock().unwrap() {
        INDICATOR_COMPACT
    } else if state.restrictions.lock().unwrap().items.is_empty() && !sharing {
        (width, INDICATOR_SIZE.1)
    } else {
        (width, INDICATOR_TALL)
    }
}

type Job = Box<dyn FnOnce(&tauri::AppHandle) + Send>;

/// Affichage par fenêtres Tauri, créées à la demande.
///
/// Les fenêtres sont créées et fermées par un fil à part, dans l'ordre des
/// demandes : une création peut prendre plusieurs secondes et ne doit
/// retarder ni le proxy de filtrage, ni les réponses à la console. Chaque
/// tâche met les fenêtres en accord avec l'état du moment, si bien qu'une
/// demande dépassée ne laisse rien derrière elle.
struct TauriUi {
    app: tauri::AppHandle,
    jobs: std::sync::mpsc::Sender<Job>,
}

impl TauriUi {
    fn new(app: tauri::AppHandle) -> Self {
        let (jobs, rx) = std::sync::mpsc::channel::<Job>();
        let a = app.clone();
        std::thread::Builder::new()
            .name("fenetres".into())
            .spawn(move || {
                for job in rx {
                    job(&a);
                }
            })
            .expect("fil des fenêtres");
        *app.state::<AppState>().jobs.lock().unwrap() = Some(jobs.clone());
        Self { app, jobs }
    }

    fn windows(&self, job: impl FnOnce(&tauri::AppHandle) + Send + 'static) {
        let _ = self.jobs.send(Box::new(job));
    }
}

/// Indicateur présent pendant la séance seulement (REJ-4).
fn sync_indicator(app: &tauri::AppHandle) {
    let wanted = app.state::<AppState>().session.lock().unwrap().is_some();
    match (wanted, app.get_webview_window(INDICATOR)) {
        (true, None) => {
            if let Err(e) = indicator_window(app) {
                log::warn!("indicateur de séance impossible à afficher : {e}");
            }
        }
        (false, Some(w)) => {
            let _ = w.destroy();
        }
        (true, Some(w)) => {
            let (wd, h) = indicator_size(app);
            let _ = w.set_size(tauri::LogicalSize::new(wd, h));
        }
        (false, None) => {}
    }
}

/// Fenêtres de pause présentes tant que la pause dure (ECRAN-1).
fn sync_pause(app: &tauri::AppHandle) {
    let wanted = app.state::<AppState>().pause.lock().unwrap().is_some();
    let windows: Vec<WebviewWindow> = app.webview_windows().into_iter().filter(|(l, _)| l.starts_with(PAUSE)).map(|(_, w)| w).collect();
    if !wanted {
        for w in windows {
            let _ = w.destroy();
        }
        return;
    }
    if !windows.is_empty() {
        return;
    }
    if let Err(e) = pause_windows(app) {
        log::warn!("écran en pause impossible à afficher : {e}");
        return;
    }
    // L'élève ne peut plus agir sur son poste (ECRAN-1) : la pause reprend
    // le premier plan si une autre fenêtre le lui prend.
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let Some(w) = app.get_webview_window(&format!("{PAUSE}0")) else { return };
            if !w.is_focused().unwrap_or(true) {
                let _ = w.set_focus();
            }
        }
    });
}

/// Le sondage s'impose au premier plan tant que l'élève n'y a pas
/// répondu ni ne l'a remis à plus tard (SONDAGE-2, AGENT-4) ; le panneau
/// élève disparaît hors séance, sauf s'il annonce la fin du TP (TP-9).
fn sync_peda(app: &tauri::AppHandle) {
    let v = app.state::<AppState>().panel.lock().unwrap().clone();
    let ask = v.as_ref().and_then(|v| v.poll.as_ref()).is_some_and(|p| p.open && p.answer.is_none() && !p.dismissed);
    match (ask, app.get_webview_window(POLL)) {
        (true, None) => {
            if let Err(e) = poll_window(app) {
                log::warn!("sondage impossible à afficher : {e}");
            }
        }
        (false, Some(w)) => {
            let _ = w.destroy();
        }
        _ => {}
    }
    let keep = v.as_ref().is_some_and(|v| v.ends_at_ms.is_some() || v.ended.is_some());
    if !keep {
        if let Some(w) = app.get_webview_window(PANEL) {
            let _ = w.destroy();
        }
    }
}

/// Le message s'impose au premier plan tant que l'élève ne l'a pas
/// refermé (MSG-2, AGENT-4) ; la diffusion s'ouvre dans une fenêtre
/// ordinaire, que l'élève peut fermer (DIFF-2, DIFF-6) ; l'accord de
/// l'élève d'un poste personnel est demandé au premier plan (DIFF-4).
fn sync_comm(app: &tauri::AppHandle) {
    let v = app.state::<AppState>().comm.lock().unwrap().clone();
    let wanted = [
        (MESSAGE, v.as_ref().is_some_and(|v| !v.messages.is_empty())),
        (CAST, v.as_ref().and_then(|v| v.cast.as_ref()).is_some_and(|c| !c.hidden)),
        (CONSENT, v.as_ref().and_then(|v| v.sharing.as_ref()).is_some_and(|s| s.asking)),
    ];
    for (label, want) in wanted {
        match (want, app.get_webview_window(label)) {
            (true, None) => {
                let built = match label {
                    MESSAGE => foreground_window(app, MESSAGE, "Surveo · message", MESSAGE_SIZE),
                    CONSENT => foreground_window(app, CONSENT, "Surveo · partage de l'écran", CONSENT_SIZE),
                    _ => cast_window(app),
                };
                if let Err(e) = built {
                    log::warn!("fenêtre « {label} » impossible à afficher : {e}");
                }
            }
            (false, Some(w)) => {
                let _ = w.destroy();
            }
            _ => {}
        }
    }
    sync_indicator(app);
}

/// Information sur l'analyse des textes, tant que l'élève ne l'a pas lue
/// (SENS-16).
fn sync_vigil(app: &tauri::AppHandle) {
    let wanted = app.state::<AppState>().vigil.lock().unwrap().is_some();
    match (wanted, app.get_webview_window(VIGIL)) {
        (true, None) => {
            if let Err(e) = foreground_window(app, VIGIL, "Surveo · information", VIGIL_SIZE) {
                log::warn!("information de l'élève impossible à afficher : {e}");
            }
        }
        (false, Some(w)) => {
            let _ = w.destroy();
        }
        _ => {}
    }
}

/// Ouvre le panneau élève, ou le montre s'il est ouvert ; il ne prend le
/// premier plan que si l'élève l'a demandé.
fn open_panel(app: &tauri::AppHandle, focus: bool) {
    if let Some(w) = app.get_webview_window(PANEL) {
        let _ = w.show();
        let _ = w.unminimize();
        if focus {
            let _ = w.set_focus();
        }
        return;
    }
    if let Err(e) = panel_window(app, focus) {
        log::warn!("panneau élève impossible à afficher : {e}");
    }
}

impl Ui for TauriUi {
    fn session(&self, s: Option<&SessionView>) {
        *self.app.state::<AppState>().session.lock().unwrap() = s.cloned();
        let _ = self.app.emit("session", s);
        self.windows(sync_indicator);
    }

    fn identify(&self, number: &str, seconds: u32) {
        let number = number.to_string();
        self.windows(move |app| {
            if let Some(w) = app.get_webview_window(IDENTIFY) {
                let _ = w.destroy();
            }
            let url = WebviewUrl::App(format!("index.html#identify/{number}").into());
            let built = WebviewWindowBuilder::new(app, IDENTIFY, url)
                .theme(DARK)
                .title("Surveo · identification")
                .inner_size(420.0, 300.0)
                .center()
                .decorations(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .resizable(false)
                .focused(false)
                .build();
            match built {
                Ok(w) => {
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(seconds as u64)).await;
                        let _ = w.destroy();
                    });
                }
                Err(e) => log::warn!("identification impossible à afficher : {e}"),
            }
        });
    }

    fn restrictions(&self, r: &RestrictionsView) {
        *self.app.state::<AppState>().restrictions.lock().unwrap() = r.clone();
        let _ = self.app.emit("restrictions", r);
        self.windows(sync_indicator);
    }

    fn pause(&self, message: Option<&str>) -> Result<(), String> {
        *self.app.state::<AppState>().pause.lock().unwrap() = message.map(Into::into);
        if let Some(m) = message {
            let _ = self.app.emit("pause", m);
        }
        self.windows(sync_pause);
        Ok(())
    }

    fn notify(&self, text: &str) {
        let state = self.app.state::<AppState>();
        *state.notice.lock().unwrap() = Some(text.into());
        let gen = state.notice_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.app.emit("notice", text);
        let jobs = self.jobs.clone();
        self.windows(move |app| {
            if app.get_webview_window(NOTICE).is_none() {
                if let Err(e) = notice_window(app) {
                    log::warn!("notification impossible à afficher : {e}");
                    return;
                }
            }
            // Fermée au bout de quelques secondes, sauf si une autre l'a
            // remplacée entre-temps.
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_secs(NOTICE_SECONDS)).await;
                let _ = jobs.send(Box::new(move |app: &tauri::AppHandle| {
                    if app.state::<AppState>().notice_gen.load(Ordering::SeqCst) == gen {
                        if let Some(w) = app.get_webview_window(NOTICE) {
                            let _ = w.destroy();
                        }
                    }
                }));
            });
        });
    }

    fn panel(&self, v: &PanelView) {
        *self.app.state::<AppState>().panel.lock().unwrap() = Some(v.clone());
        let _ = self.app.emit("panel", v);
        self.windows(sync_peda);
    }

    fn show_panel(&self) {
        self.windows(|app| open_panel(app, false));
    }

    fn comm(&self, v: &CommView) {
        *self.app.state::<AppState>().comm.lock().unwrap() = Some(v.clone());
        let _ = self.app.emit("comm", v);
        self.windows(sync_comm);
    }

    fn vigil_notice(&self, teacher: Option<&str>) {
        *self.app.state::<AppState>().vigil.lock().unwrap() = teacher.map(Into::into);
        self.windows(sync_vigil);
    }

    fn cast_frame(&self, jpeg: &[u8]) {
        *self.app.state::<AppState>().cast_frame.lock().unwrap() = Some(jpeg.to_vec());
        let _ = self.app.emit("cast-frame", ());
    }
}

/// Fenêtre au premier plan, au centre de l'écran, sans bordure : message
/// (MSG-2), demande d'accord (DIFF-4).
fn foreground_window(app: &tauri::AppHandle, label: &str, title: &str, size: (f64, f64)) -> tauri::Result<WebviewWindow> {
    WebviewWindowBuilder::new(app, label, WebviewUrl::App(format!("index.html#{label}").into()))
        .theme(DARK)
        .title(title)
        .inner_size(size.0, size.1)
        .min_inner_size(size.0, 200.0)
        .center()
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(true)
        .build()
}

/// Diffusion reçue : une fenêtre ordinaire, que l'élève agrandit, réduit
/// ou ferme ; elle ne prend pas le premier plan (DIFF-2, DIFF-6).
fn cast_window(app: &tauri::AppHandle) -> tauri::Result<WebviewWindow> {
    WebviewWindowBuilder::new(app, CAST, WebviewUrl::App("index.html#cast".into()))
        .theme(DARK)
        .title("Surveo · diffusion")
        .inner_size(CAST_SIZE.0, CAST_SIZE.1)
        .min_inner_size(320.0, 220.0)
        .center()
        .focused(false)
        .build()
}

/// Panneau élève (AGENT-3) : une fenêtre ordinaire, sur la droite de
/// l'écran, que l'élève déplace, réduit ou ferme ; l'indicateur la rouvre.
fn panel_window(app: &tauri::AppHandle, focus: bool) -> tauri::Result<WebviewWindow> {
    let w = WebviewWindowBuilder::new(app, PANEL, WebviewUrl::App("index.html#panel".into()))
        .theme(DARK)
        .title("Surveo · panneau élève")
        .inner_size(PANEL_SIZE.0, PANEL_SIZE.1)
        .min_inner_size(340.0, 360.0)
        .focused(focus)
        .build()?;
    if let Ok(Some(m)) = w.primary_monitor() {
        let scale = m.scale_factor();
        let x = m.position().x + (m.size().width as f64 - (PANEL_SIZE.0 + 24.0) * scale) as i32;
        let y = m.position().y + ((24.0 + INDICATOR_TALL) * scale) as i32;
        let _ = w.set_position(PhysicalPosition::new(x, y));
    }
    Ok(w)
}

/// Sondage au premier plan, au centre de l'écran (SONDAGE-2).
fn poll_window(app: &tauri::AppHandle) -> tauri::Result<WebviewWindow> {
    WebviewWindowBuilder::new(app, POLL, WebviewUrl::App("index.html#poll".into()))
        .theme(DARK)
        .title("Surveo · sondage")
        .inner_size(POLL_SIZE.0, POLL_SIZE.1)
        .min_inner_size(POLL_SIZE.0, 240.0)
        .center()
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(true)
        .build()
}

/// Écran en pause : une fenêtre plein écran par écran, au premier plan,
/// qui ne se ferme pas (ECRAN-1). Rien n'est fermé dessous (ECRAN-4).
fn pause_windows(app: &tauri::AppHandle) -> tauri::Result<()> {
    let monitors = app.available_monitors()?;
    let places: Vec<Option<(f64, f64, f64, f64)>> = if monitors.is_empty() {
        vec![None]
    } else {
        monitors
            .iter()
            .map(|m| {
                let (p, s) = (m.position().to_logical::<f64>(m.scale_factor()), m.size().to_logical::<f64>(m.scale_factor()));
                Some((p.x, p.y, s.width, s.height))
            })
            .collect()
    };
    for (i, place) in places.into_iter().enumerate() {
        let mut b = WebviewWindowBuilder::new(app, format!("{PAUSE}{i}"), WebviewUrl::App("index.html#pause".into()))
            .theme(DARK)
            .title("Surveo · écran en pause")
            .decorations(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .closable(false)
            .resizable(false)
            .focused(i == 0);
        if let Some((x, y, w, h)) = place {
            b = b.position(x, y).inner_size(w, h);
        }
        b.fullscreen(true).build()?;
    }
    Ok(())
}

/// Notification discrète, sous l'indicateur de séance (AGENT-4).
fn notice_window(app: &tauri::AppHandle) -> tauri::Result<WebviewWindow> {
    let w = WebviewWindowBuilder::new(app, NOTICE, WebviewUrl::App("index.html#notice".into()))
        .theme(DARK)
        .title("Surveo · notification")
        .inner_size(NOTICE_SIZE.0, NOTICE_SIZE.1)
        .min_inner_size(NOTICE_SIZE.0, NOTICE_SIZE.1)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .build()?;
    if let Ok(Some(m)) = w.primary_monitor() {
        let scale = m.scale_factor();
        let x = m.position().x + ((m.size().width as f64 - NOTICE_SIZE.0 * scale) / 2.0) as i32;
        let y = m.position().y + ((16.0 + INDICATOR_TALL) * scale) as i32;
        let _ = w.set_position(PhysicalPosition::new(x, y));
    }
    Ok(w)
}

/// Indicateur de séance : petite barre en haut de l'écran, toujours
/// visible, qu'on peut réduire ou déplacer mais pas fermer (AGENT-2).
fn indicator_window(app: &tauri::AppHandle) -> tauri::Result<WebviewWindow> {
    let (wd, h) = indicator_size(app);
    let w = WebviewWindowBuilder::new(app, INDICATOR, WebviewUrl::App("index.html#indicator".into()))
        .theme(DARK)
        .title("Surveo · séance en cours")
        .inner_size(wd, h)
        .min_inner_size(INDICATOR_COMPACT.0, INDICATOR_COMPACT.1)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .closable(false)
        .build()?;
    if let Ok(Some(m)) = w.primary_monitor() {
        let scale = m.scale_factor();
        let x = m.position().x + ((m.size().width as f64 - INDICATOR_SIZE.0 * scale) / 2.0) as i32;
        let _ = w.set_position(PhysicalPosition::new(x, m.position().y + (8.0 * scale) as i32));
    }
    Ok(w)
}

#[tauri::command]
fn indicator_state(state: tauri::State<'_, AppState>) -> IndicatorState {
    IndicatorState {
        session: state.session.lock().unwrap().clone(),
        restrictions: state.restrictions.lock().unwrap().clone(),
        comm: state.comm.lock().unwrap().clone(),
    }
}

#[tauri::command]
fn indicator_compact(app: tauri::AppHandle, compact: bool) {
    *app.state::<AppState>().compact.lock().unwrap() = compact;
    if let Some(w) = app.get_webview_window(INDICATOR) {
        let (wd, h) = indicator_size(&app);
        let _ = w.set_size(tauri::LogicalSize::new(wd, h));
    }
}

#[tauri::command]
fn pause_message(state: tauri::State<'_, AppState>) -> Option<String> {
    state.pause.lock().unwrap().clone()
}

#[tauri::command]
fn notice_text(state: tauri::State<'_, AppState>) -> Option<String> {
    state.notice.lock().unwrap().clone()
}

#[tauri::command]
fn startup_error(state: tauri::State<'_, AppState>) -> Option<String> {
    state.error.lock().unwrap().clone()
}

// --- Panneau élève (AGENT-3) --------------------------------------------

fn student(state: &AppState) -> Result<Student, String> {
    state.student.lock().unwrap().clone().ok_or_else(|| "Surveo n'est pas encore prêt.".into())
}

#[tauri::command]
fn panel_state(state: tauri::State<'_, AppState>) -> Option<PanelView> {
    state.student.lock().unwrap().as_ref().map(|s| s.view())
}

/// L'élève ouvre le panneau depuis l'indicateur.
#[tauri::command]
fn show_panel(state: tauri::State<'_, AppState>) {
    if let Some(jobs) = state.jobs.lock().unwrap().as_ref() {
        let _ = jobs.send(Box::new(|app: &tauri::AppHandle| open_panel(app, true)));
    }
}

/// L'élève coche ou décoche une étape (TP-6).
#[tauri::command]
fn set_step(state: tauri::State<'_, AppState>, step: u16, done: bool) -> Result<(), String> {
    student(&state)?.set_step(step, done);
    Ok(())
}

/// « Choisir un fichier » : le dialogue du système, puis le dépôt
/// (RENDU-1). Un refus s'affiche dans le panneau.
#[tauri::command]
fn pick_rendu(app: tauri::AppHandle, state: tauri::State<'_, AppState>) -> Result<(), String> {
    use tauri_plugin_dialog::DialogExt;
    let s = student(&state)?;
    app.dialog().file().set_title("Rendre mon travail").pick_files(move |paths| {
        for p in paths.unwrap_or_default() {
            if let Ok(path) = p.into_path() {
                let _ = s.submit(&path);
            }
        }
    });
    Ok(())
}

/// Ouvre un fichier reçu, ou le dossier des fichiers reçus (TP-5,
/// DISTRIB-3).
#[tauri::command]
fn open_received(state: tauri::State<'_, AppState>, id: Option<String>) -> Result<(), String> {
    let s = student(&state)?;
    let path = match id {
        Some(id) => s.file_path(&id),
        None => s.folder(),
    };
    let path = path.ok_or("Ce fichier n'est plus sur le poste.")?;
    surveo_platform::files::open_path(&path).map_err(|e| format!("{e:#}"))
}

/// Lien d'une consigne, ouvert dans le navigateur du poste.
#[tauri::command]
fn open_link(url: String) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("Lien non pris en charge.".into());
    }
    surveo_platform::files::open_path(std::path::Path::new(&url)).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn answer_poll(state: tauri::State<'_, AppState>, choices: Vec<u16>) -> Result<(), String> {
    student(&state)?.answer(choices);
    Ok(())
}

#[tauri::command]
fn dismiss_poll(state: tauri::State<'_, AppState>) -> Result<(), String> {
    student(&state)?.dismiss_poll();
    Ok(())
}

// --- Communication (SPEC.md, chap. 4) ------------------------------------

#[tauri::command]
fn comm_state(state: tauri::State<'_, AppState>) -> Option<CommView> {
    state.student.lock().unwrap().as_ref().map(|s| s.comm())
}

/// « J'ai compris » : le message se referme (MSG-2).
#[tauri::command]
fn dismiss_message(state: tauri::State<'_, AppState>, id: String) -> Result<(), String> {
    student(&state)?.dismiss_message(&id);
    Ok(())
}

/// L'élève écrit à l'enseignant ; le refus est expliqué (CHAT-5).
#[tauri::command]
fn say(state: tauri::State<'_, AppState>, text: String) -> Result<(), String> {
    student(&state)?.say(&text)
}

#[tauri::command]
fn read_chat(state: tauri::State<'_, AppState>) -> Result<(), String> {
    student(&state)?.read_chat();
    Ok(())
}

/// Demander de l'aide d'un seul geste, ou annuler sa demande (AIDE-1,
/// AIDE-3).
#[tauri::command]
fn set_help(state: tauri::State<'_, AppState>, on: bool) -> Result<(), String> {
    let s = student(&state)?;
    if on {
        s.ask_help();
    } else {
        s.cancel_help();
    }
    Ok(())
}

/// Rouvrir la fenêtre de la diffusion depuis l'indicateur (DIFF-6).
#[tauri::command]
fn show_cast(state: tauri::State<'_, AppState>) -> Result<(), String> {
    student(&state)?.hide_cast(false);
    if let Some(jobs) = state.jobs.lock().unwrap().as_ref() {
        let _ = jobs.send(Box::new(|app: &tauri::AppHandle| {
            if let Some(w) = app.get_webview_window(CAST) {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }));
    }
    Ok(())
}

/// Enseignant nommé par l'information sur l'analyse des textes (SENS-16).
#[tauri::command]
fn vigil_teacher(state: tauri::State<'_, AppState>) -> Option<String> {
    state.vigil.lock().unwrap().clone()
}

/// « J'ai compris » : l'information se ferme.
#[tauri::command]
fn vigil_seen(app: tauri::AppHandle) {
    *app.state::<AppState>().vigil.lock().unwrap() = None;
    if let Some(jobs) = app.state::<AppState>().jobs.lock().unwrap().as_ref() {
        let _ = jobs.send(Box::new(sync_vigil));
    }
}

/// Accord ou refus de l'élève d'un poste personnel (DIFF-4).
#[tauri::command]
fn consent(state: tauri::State<'_, AppState>, accept: bool) -> Result<(), String> {
    student(&state)?.consent(accept);
    Ok(())
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let dir = arg("--dossier").map(PathBuf::from).unwrap_or_else(|| surveo_platform::data_dir(Component::Agent));

    if flag("--desinstaller") {
        match setup::uninstall(&dir) {
            Ok(()) => println!("Agent Surveo désinstallé : {} effacé.", dir.display()),
            Err(e) => {
                eprintln!("Désinstallation incomplète : {e:#}");
                std::process::exit(1);
            }
        }
        return;
    }

    // Premier lancement depuis le dossier du paquet : installation, puis
    // relance depuis le dossier de l'agent (INST-1).
    if !flag("--sur-place") && !setup::is_installed(&dir) {
        let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join(setup::PACKAGE_FILE)));
        if beside.is_some_and(|p| p.exists()) {
            match setup::install(&dir) {
                Ok(exe) => {
                    log::info!("agent installé dans {}", dir.display());
                    match std::process::Command::new(&exe).spawn() {
                        Ok(_) => return,
                        Err(e) => log::warn!("relance de l'agent installé impossible : {e}"),
                    }
                }
                Err(e) => log::warn!("installation impossible, l'agent tourne sur place : {e:#}"),
            }
        }
    }

    // Relance après une mise à jour : l'ancien agent rend le verrou en
    // s'arrêtant (IMPL.md, 7.5).
    let after_update = flag(setup::AFTER_UPDATE);
    if after_update {
        setup::finish_update();
    }
    let mut lock = setup::lock(&dir);
    for _ in 0..if after_update { 60 } else { 0 } {
        if !matches!(lock, Ok(None)) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        lock = setup::lock(&dir);
    }
    let _lock = match lock {
        Ok(Some(l)) => l,
        Ok(None) => {
            log::info!("un agent tourne déjà pour ce compte");
            return;
        }
        Err(e) => {
            eprintln!("Dossier de l'agent inutilisable ({}) : {e:#}", dir.display());
            std::process::exit(1);
        }
    };

    let prepared = setup::load_package(&dir).and_then(|p| {
        let id = setup::load_or_enroll(&dir, &p)?;
        let mut s = AgentSetup::new(dir.clone(), p, id);
        s.synthetic_screen = arg("--ecran-factice").and_then(|v| v.parse().ok());
        if arg("--dossier").is_some() {
            s.files_dir = dir.join("Documents").join("Surveo");
        }
        Ok(s)
    });

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::default())
        // Dernière image de la diffusion reçue, pour sa fenêtre (DIFF-2).
        .register_uri_scheme_protocol("cast", |ctx, _req| {
            let image = ctx.app_handle().state::<AppState>().cast_frame.lock().unwrap().clone();
            let r = tauri::http::Response::builder().header("Cache-Control", "no-store");
            match image {
                Some(jpeg) => r.header("Content-Type", "image/jpeg").body(jpeg).unwrap(),
                None => r.status(404).body(Vec::new()).unwrap(),
            }
        })
        .setup(move |app| {
            match prepared {
                Ok(s) => {
                    log::info!(
                        "poste {} de la salle {} ({})",
                        s.identity.member(),
                        s.package.room_name,
                        s.package.etab.name
                    );
                    let ui = Arc::new(TauriUi::new(app.handle().clone()));
                    match core::prepare(s, ui) {
                        Ok((student, run)) => {
                            *app.state::<AppState>().student.lock().unwrap() = Some(student);
                            tauri::async_runtime::spawn(async move {
                                if let Err(e) = run.await {
                                    log::error!("agent arrêté : {e:#}");
                                }
                            });
                        }
                        Err(e) => log::error!("agent arrêté : {e:#}"),
                    }
                }
                Err(e) => {
                    // Seul cas où l'agent ouvre une fenêtre hors séance : il ne
                    // peut rien faire sans rattachement.
                    let text = format!(
                        "Ce poste n'est rattaché à aucun établissement : {e:#}. \
                         Placez le fichier {} à côté de l'agent, puis relancez-le.",
                        setup::PACKAGE_FILE
                    );
                    log::error!("{text}");
                    *app.state::<AppState>().error.lock().unwrap() = Some(text);
                    WebviewWindowBuilder::new(app, "error", WebviewUrl::App("index.html#error".into()))
                        .theme(DARK)
                        .title("Surveo")
                        .inner_size(520.0, 220.0)
                        .center()
                        .build()?;
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            indicator_state,
            indicator_compact,
            pause_message,
            notice_text,
            startup_error,
            panel_state,
            show_panel,
            set_step,
            pick_rendu,
            open_received,
            open_link,
            answer_poll,
            dismiss_poll,
            comm_state,
            dismiss_message,
            say,
            read_chat,
            set_help,
            show_cast,
            consent,
            vigil_teacher,
            vigil_seen
        ])
        .build(tauri::generate_context!())
        .expect("échec du lancement de l'agent")
        .run(|app, event| match event {
            // Sans fenêtre, l'agent continue de tourner (AGENT-1), sauf s'il
            // n'a pas pu démarrer…
            tauri::RunEvent::ExitRequested { api, code: None, .. } => {
                if app.state::<AppState>().error.lock().unwrap().is_none() {
                    api.prevent_exit();
                }
            }
            // …et ni l'indicateur ni l'écran en pause ne se ferment pendant
            // la séance (AGENT-2, ECRAN-1).
            tauri::RunEvent::WindowEvent { label, event: tauri::WindowEvent::CloseRequested { api, .. }, .. }
                if label == INDICATOR || label.starts_with(PAUSE) =>
            {
                api.prevent_close();
            }
            // Fermer la diffusion : l'indicateur propose de la rouvrir (DIFF-6).
            tauri::RunEvent::WindowEvent { label, event: tauri::WindowEvent::CloseRequested { .. }, .. } if label == CAST => {
                if let Some(s) = app.state::<AppState>().student.lock().unwrap().as_ref() {
                    s.hide_cast(true);
                }
            }
            // Fermer le sondage, c'est le remettre à plus tard.
            tauri::RunEvent::WindowEvent { label, event: tauri::WindowEvent::CloseRequested { .. }, .. } if label == POLL => {
                if let Some(s) = app.state::<AppState>().student.lock().unwrap().as_ref() {
                    s.dismiss_poll();
                }
            }
            // Un fichier glissé sur le panneau élève est rendu (RENDU-1).
            tauri::RunEvent::WindowEvent { label, event: tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }), .. }
                if label == PANEL =>
            {
                if let Some(s) = app.state::<AppState>().student.lock().unwrap().clone() {
                    std::thread::spawn(move || {
                        for p in paths {
                            let _ = s.submit(&p);
                        }
                    });
                }
            }
            _ => {}
        });
}
