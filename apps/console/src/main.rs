//! Console Surveo de l'enseignant (SPEC.md, chap. 1 à 4 et 9), avec le
//! relais intégré (RELAIS-1 : relais dans la classe, sans aucun serveur).
//! Une console appairée se joint au relais de l'établissement au lieu
//! d'activer le sien (RELAIS-7).
//!
//! Usage : surveo-console [--dossier DOSSIER] [--mises-a-jour DOSSIER] [--module DOSSIER]
//!
//! Les rendus sont rangés dans Documents/Surveo/Rendus, ou dans
//! DOSSIER/rendus avec `--dossier` (RENDU-6). Les agents et les consoles
//! que la console livre aux postes et aux consoles jointes (MAJ-1, MAJ-9)
//! sont dans le dossier `mises-a-jour` à côté d'elle, ou dans celui que
//! désigne `--mises-a-jour`. Le module de détection de harcèlement et de
//! détresse (SENS-13) est dans `module-vigilance` à côté d'elle, ou dans
//! celui que désigne `--module`.
//!
//! Une console jointe se met à jour elle-même (MAJ-11) : l'exécutable est
//! remplacé et relancé avec les mêmes options, plus `--apres-mise-a-jour`
//! (IMPL.md, 7.7).
//!
//! L'interface (ui/console) reçoit l'état complet par l'événement `state`
//! à chaque changement, les miniatures par `thumb` et les retours
//! d'action par `notice`. L'image de la diffusion en cours, pour son
//! aperçu, est servie par le protocole `cast` ; l'événement `cast-frame`
//! annonce chaque nouvelle image. De même pour l'écran du poste vu en
//! grand (FOCUS-1) : protocole `focus`, événement `focus-frame`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use base64::Engine as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use surveo_console::engine::{load_module, load_packages, Engine, CONSOLE_VERSION};
use surveo_console::remote;
use surveo_console::library::{Attachment, Model, PollModel};
use surveo_console::store::{Pos, Store, Zone};
use surveo_console::view::{ConsoleView, RelayView, Thumb};
use surveo_console::now_ms;
use surveo_identity::save_json;
use surveo_platform::capture::{self, Capture, CaptureEvent, CaptureOptions, Crop, CropHandle};
use surveo_platform::Component;
use surveo_protocol::{decode_console_frame, this_platform, BinKind, ConsoleInfo, MemberId, Right, ToConsole, WebPolicy, DISCOVERY_PORT, RELAY_PORT};
use surveo_platform::files::open_path;
use surveo_relay_core::{Frame, Relay, RelayConfig};
use tauri::{Emitter, Manager};

struct Shared {
    engine: Mutex<Engine>,
    /// Relais intégré, gardé en vie avec la console.
    relay: Mutex<Option<Relay>>,
    /// Capture de l'écran de l'enseignant pendant qu'il le diffuse.
    capture: Mutex<Option<TeacherCapture>>,
    /// Dernière image de la diffusion, pour l'aperçu (protocole `cast`).
    preview: Mutex<Option<Vec<u8>>>,
    /// Dernière image du poste vu en grand (protocole `focus`).
    focus: Mutex<Option<Vec<u8>>>,
    /// Dernière miniature tirée de l'écran diffusé, ou vu en grand, de
    /// chaque poste.
    share_thumbs: Mutex<std::collections::HashMap<String, Instant>>,
    /// Jeton de restauration du portail de capture (Wayland).
    token_file: PathBuf,
}

struct TeacherCapture {
    id: String,
    crop: CropHandle,
    _capture: Capture,
}

type Res<T> = Result<T, String>;

fn arg(name: &str) -> Option<String> {
    let mut it = std::env::args();
    while let Some(a) = it.next() {
        if a == name {
            return it.next();
        }
    }
    None
}

/// Envoie l'état et les retours d'action à l'interface.
fn publish(app: &tauri::AppHandle) {
    let (view, notices) = {
        let shared = app.state::<Shared>();
        let mut e = shared.engine.lock().unwrap();
        (e.view(), e.take_notices())
    };
    let _ = app.emit("state", view);
    for n in notices {
        let _ = app.emit("notice", n);
    }
}

/// Applique un geste de l'enseignant au moteur, puis publie l'état.
fn act(app: &tauri::AppHandle, f: impl FnOnce(&mut Engine, u64) -> anyhow::Result<()>) -> Res<()> {
    let r = f(&mut app.state::<Shared>().engine.lock().unwrap(), now_ms());
    publish(app);
    sync_cast(app);
    r.map_err(|e| format!("{e:#}"))
}

/// Met la capture de l'écran de l'enseignant en accord avec la
/// diffusion de la séance (DIFF-1) : démarrée, arrêtée, ou sa zone
/// changée.
fn sync_cast(app: &tauri::AppHandle) {
    let shared = app.state::<Shared>();
    let wanted = shared.engine.lock().unwrap().teacher_cast();
    let mut cap = shared.capture.lock().unwrap();
    match (wanted, cap.as_ref()) {
        (Some((id, zone)), Some(c)) if c.id == id => {
            *c.crop.lock().unwrap() = zone.map(crop);
        }
        (Some((id, zone)), _) => {
            let opts = CaptureOptions::cast(shared.token_file.clone());
            *opts.crop.lock().unwrap() = zone.map(crop);
            let crop = opts.crop.clone();
            let handle = app.clone();
            let cast = id.clone();
            let capture = capture::start(
                opts,
                Arc::new(move |ev| match ev {
                    CaptureEvent::Frame(jpeg) => {
                        let shared = handle.state::<Shared>();
                        if shared.engine.lock().unwrap().teacher_cast_frame(&jpeg) {
                            *shared.preview.lock().unwrap() = Some(jpeg);
                            let _ = handle.emit("cast-frame", ());
                        }
                    }
                    CaptureEvent::Failed(reason) => {
                        let handle = handle.clone();
                        let cast = cast.clone();
                        // Hors du fil de la capture, qui s'arrête à son retour.
                        std::thread::spawn(move || {
                            let shared = handle.state::<Shared>();
                            if shared.engine.lock().unwrap().teacher_cast().is_some_and(|(id, _)| id == cast) {
                                shared.engine.lock().unwrap().cast_failed(&reason);
                                publish(&handle);
                                sync_cast(&handle);
                            }
                        });
                    }
                }),
            );
            *cap = Some(TeacherCapture { id, crop, _capture: capture });
        }
        (None, Some(_)) => {
            *cap = None;
            *shared.preview.lock().unwrap() = None;
        }
        (None, None) => {}
    }
}

fn crop(z: Zone) -> Crop {
    Crop { x: z.x, y: z.y, w: z.w, h: z.h }
}

#[tauri::command]
fn state(app: tauri::AppHandle) -> ConsoleView {
    app.state::<Shared>().engine.lock().unwrap().view()
}

#[tauri::command]
fn create_establishment(app: tauri::AppHandle, etab_name: String, teacher: String) -> Res<()> {
    act(&app, |e, _| e.create_establishment(&etab_name, &teacher))?;
    start_relay(app);
    Ok(())
}

/// Rejoint un établissement par un code d'appairage (PAIR-2, PAIR-8),
/// puis se joint à son relais (RELAIS-7).
#[tauri::command]
async fn join_establishment(app: tauri::AppHandle, code: String, teacher: String, address: Option<String>) -> Res<()> {
    let (grant, secret, relay) = remote::pair(&code, &teacher, address.as_deref(), CONSOLE_VERSION, DISCOVERY_PORT).await.map_err(|e| format!("{e:#}"))?;
    act(&app, |e, now| e.join_establishment(grant, secret, &teacher, &relay, now))?;
    app.state::<Shared>().engine.lock().unwrap().enable_self_update(surveo_identity::release::project_key());
    start_client(app);
    Ok(())
}

// --- Consoles de l'établissement (SPEC.md, 6.5) : rôle établissement.

#[tauri::command]
fn start_pairing(app: tauri::AppHandle, rights: Vec<Right>) -> Res<()> {
    act(&app, |e, now| e.start_pairing(&rights, now).map(|_| ()))
}

#[tauri::command]
fn cancel_pairing(app: tauri::AppHandle) -> Res<()> {
    act(&app, |e, _| {
        e.cancel_pairing();
        Ok(())
    })
}

#[tauri::command]
fn revoke_console(app: tauri::AppHandle, member: MemberId) -> Res<()> {
    act(&app, |e, now| e.revoke_console(&member, now))
}

#[tauri::command]
fn create_room(app: tauri::AppHandle, name: String, cols: u8, rows: u8) -> Res<()> {
    act(&app, |e, _| e.create_room(&name, cols, rows).map(|_| ()))
}

#[tauri::command]
fn select_room(app: tauri::AppHandle, id: String) -> Res<()> {
    act(&app, |e, _| e.select_room(&id))
}

#[tauri::command]
fn resize_room(app: tauri::AppHandle, cols: u8, rows: u8) -> Res<()> {
    act(&app, |e, _| e.resize_room(cols, rows))
}

#[tauri::command]
fn place(app: tauri::AppHandle, member: String, col: u8, row: u8) -> Res<()> {
    act(&app, |e, _| e.place(&member, Pos { col, row }))
}

#[tauri::command]
fn unplace(app: tauri::AppHandle, member: String) -> Res<()> {
    act(&app, |e, _| e.unplace(&member))
}

#[tauri::command]
fn open_session(app: tauri::AppHandle, end_ms: u64) -> Res<()> {
    act(&app, |e, now| e.open_session(end_ms, now))
}

#[tauri::command]
fn set_end(app: tauri::AppHandle, end_ms: u64) -> Res<()> {
    act(&app, |e, now| e.set_end(end_ms, now))
}

#[tauri::command]
fn close_session(app: tauri::AppHandle) -> Res<()> {
    act(&app, |e, now| e.close_session(now, false))
}

/// Se joindre à la séance d'une autre console dans la salle choisie
/// (MULTI-6), ou la quitter.
#[tauri::command]
fn join_session(app: tauri::AppHandle) -> Res<()> {
    act(&app, |e, now| e.join_session(now))
}

#[tauri::command]
fn leave_session(app: tauri::AppHandle) -> Res<()> {
    *app.state::<Shared>().focus.lock().unwrap() = None;
    act(&app, |e, now| e.leave_session(now))
}

#[tauri::command]
fn set_screens(app: tauri::AppHandle, on: bool) -> Res<()> {
    act(&app, |e, _| e.set_screens(on))
}

/// Repérage des jeux de la séance (SPEC.md, CLASS-9).
#[tauri::command]
fn set_session_games(app: tauri::AppHandle, on: bool) -> Res<()> {
    act(&app, |e, now| e.set_session_games(on, now))
}

/// Repérage des jeux de l'établissement (CLASS-9) : rôle établissement.
#[tauri::command]
fn set_etab_games(app: tauri::AppHandle, on: bool) -> Res<()> {
    act(&app, |e, _| e.set_etab_games(on))
}

/// Détection de harcèlement et de détresse, et consoles désignées
/// (SENS-12, SENS-14) : rôle établissement.
#[tauri::command]
fn set_etab_vigil(app: tauri::AppHandle, on: bool, recipients: Vec<MemberId>) -> Res<()> {
    act(&app, |e, _| e.set_etab_vigil(on, &recipients))
}

/// « Vu » : l'alerte est oubliée (SENS-15).
#[tauri::command]
fn dismiss_vigil_alert(app: tauri::AppHandle, id: String) -> Res<()> {
    act(&app, |e, _| {
        e.dismiss_vigil_alert(&id);
        Ok(())
    })
}

#[tauri::command]
fn identify(app: tauri::AppHandle, members: Vec<MemberId>) -> Res<()> {
    act(&app, |e, now| e.identify(&members, now))
}

// --- Restrictions (SPEC.md, chap. 2) : sans poste désigné, toute la salle.

#[tauri::command]
fn set_pause(app: tauri::AppHandle, members: Vec<MemberId>, message: Option<String>) -> Res<()> {
    act(&app, |e, now| e.set_pause(&members, message, now))
}

#[tauri::command]
fn set_web(app: tauri::AppHandle, members: Vec<MemberId>, policy: Option<WebPolicy>) -> Res<()> {
    act(&app, |e, now| e.set_web(&members, policy, now))
}

#[tauri::command]
fn set_banned_apps(app: tauri::AppHandle, members: Vec<MemberId>, apps: Vec<String>) -> Res<()> {
    act(&app, |e, now| e.set_banned_apps(&members, apps, now))
}

#[tauri::command]
fn set_exam(app: tauri::AppHandle, end_ms: Option<u64>, sites: Vec<String>) -> Res<()> {
    act(&app, |e, now| e.set_exam(end_ms.map(|t| (t, sites)), now))
}

#[tauri::command]
fn undo(app: tauri::AppHandle, id: u64) -> Res<()> {
    act(&app, |e, now| e.undo(id, now))
}

#[tauri::command]
fn list_apps(app: tauri::AppHandle, member: MemberId) -> Res<()> {
    act(&app, |e, _| e.list_apps(&member))
}

#[tauri::command]
fn close_app(app: tauri::AppHandle, member: MemberId, id: String) -> Res<()> {
    act(&app, |e, now| e.close_app(&member, &id, now))
}

/// Liste de sites de l'enseignant, ou liste commune de l'établissement
/// (`common`, rôle établissement, RECONF-8).
#[tauri::command]
fn save_site_list(app: tauri::AppHandle, name: String, sites: Vec<String>, common: Option<bool>) -> Res<()> {
    act(&app, |e, _| if common == Some(true) { e.save_common_site_list(&name, &sites) } else { e.save_site_list(&name, &sites) })
}

#[tauri::command]
fn delete_site_list(app: tauri::AppHandle, name: String, common: Option<bool>) -> Res<()> {
    act(&app, |e, _| {
        if common == Some(true) {
            return e.delete_common_site_list(&name);
        }
        e.delete_site_list(&name);
        Ok(())
    })
}

#[tauri::command]
fn save_app_list(app: tauri::AppHandle, name: String, apps: Vec<String>, common: Option<bool>) -> Res<()> {
    act(&app, |e, _| if common == Some(true) { e.save_common_app_list(&name, &apps) } else { e.save_app_list(&name, &apps) })
}

#[tauri::command]
fn delete_app_list(app: tauri::AppHandle, name: String, common: Option<bool>) -> Res<()> {
    act(&app, |e, _| {
        if common == Some(true) {
            return e.delete_common_app_list(&name);
        }
        e.delete_app_list(&name);
        Ok(())
    })
}

// --- Bibliothèque (MODELE-1 à MODELE-4, SONDAGE-6) --------------------

/// Résultat d'un geste qui rend une valeur, après publication de l'état.
fn act_with<T>(app: &tauri::AppHandle, f: impl FnOnce(&mut Engine, u64) -> anyhow::Result<T>) -> Res<T> {
    let r = f(&mut app.state::<Shared>().engine.lock().unwrap(), now_ms());
    publish(app);
    r.map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn save_model(app: tauri::AppHandle, model: Model) -> Res<String> {
    act_with(&app, |e, _| e.save_model(model))
}

#[tauri::command]
fn delete_model(app: tauri::AppHandle, id: String) -> Res<()> {
    act(&app, |e, _| {
        e.delete_model(&id);
        Ok(())
    })
}

#[tauri::command]
fn duplicate_model(app: tauri::AppHandle, id: String) -> Res<String> {
    act_with(&app, |e, _| e.duplicate_model(&id))
}

#[tauri::command]
fn save_poll(app: tauri::AppHandle, poll: PollModel) -> Res<String> {
    act_with(&app, |e, _| e.save_poll(poll))
}

#[tauri::command]
fn delete_poll(app: tauri::AppHandle, id: String) -> Res<()> {
    act(&app, |e, _| {
        e.delete_poll(&id);
        Ok(())
    })
}

/// Fichiers choisis par l'enseignant, rangés dans le magasin de la
/// console : à joindre à un modèle ou à distribuer.
#[tauri::command]
fn add_files(app: tauri::AppHandle, paths: Vec<String>) -> Res<Vec<Attachment>> {
    act_with(&app, |e, _| paths.iter().map(|p| e.add_file(std::path::Path::new(p))).collect())
}

/// Export d'un modèle ou d'un sondage en un seul fichier (MODELE-4).
#[tauri::command]
fn export_library(app: tauri::AppHandle, models: Vec<String>, polls: Vec<String>, path: String) -> Res<()> {
    let text = app.state::<Shared>().engine.lock().unwrap().export_library(&models, &polls).map_err(|e| format!("{e:#}"))?;
    std::fs::write(&path, text).map_err(|e| format!("Enregistrement impossible : {e}"))
}

/// Import d'un export : rend le nombre de modèles et de sondages ajoutés.
#[tauri::command]
fn import_library(app: tauri::AppHandle, path: String) -> Res<(usize, usize)> {
    let text = std::fs::read_to_string(&path).map_err(|_| "Ce fichier est illisible.".to_string())?;
    act_with(&app, |e, _| e.import_library(&text))
}

// --- Pédagogie en séance : sans poste désigné, toute la séance ---------

#[tauri::command]
fn launch_tp(app: tauri::AppHandle, members: Vec<MemberId>, model: String) -> Res<()> {
    act(&app, |e, now| e.launch_tp(&members, &model, now))
}

#[tauri::command]
fn stop_tp(app: tauri::AppHandle, members: Vec<MemberId>) -> Res<()> {
    act(&app, |e, now| e.stop_tp(&members, now))
}

#[tauri::command]
fn distribute(app: tauri::AppHandle, members: Vec<MemberId>, files: Vec<Attachment>) -> Res<()> {
    act(&app, |e, now| e.distribute(&members, files, now))
}

/// Fichier glissé sur le plan ou sur une tuile (DISTRIB-1), reçu en
/// mémoire : en-têtes `x-name` (nom, encodé pour une adresse) et
/// `x-members` (postes visés, en JSON).
#[tauri::command]
fn distribute_dropped(app: tauri::AppHandle, request: tauri::ipc::Request<'_>) -> Res<()> {
    let tauri::ipc::InvokeBody::Raw(data) = request.body() else { return Err("Fichier illisible.".into()) };
    let header = |k: &str| request.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let name = percent_decode(&header("x-name"));
    let members: Vec<MemberId> = serde_json::from_str(&header("x-members")).unwrap_or_default();
    act(&app, |e, now| {
        let f = e.add_file_bytes(&name, data)?;
        e.distribute(&members, vec![f], now)
    })
}

/// Décode « %C3%A9 » en « é ».
fn percent_decode(s: &str) -> String {
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(h), Some(l)) => {
                out.push(h << 4 | l);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[tauri::command]
fn launch_poll(app: tauri::AppHandle, members: Vec<MemberId>, poll: PollModel, minutes: Option<u32>) -> Res<()> {
    act(&app, |e, now| e.launch_poll(&members, poll, minutes, now))
}

#[tauri::command]
fn close_poll(app: tauri::AppHandle) -> Res<()> {
    act(&app, |e, now| e.close_poll(now))
}

#[tauri::command]
fn show_poll(app: tauri::AppHandle, shown: bool) -> Res<()> {
    act(&app, |e, now| e.show_poll(shown, now))
}

#[tauri::command]
fn clear_poll(app: tauri::AppHandle) -> Res<()> {
    act(&app, |e, _| e.clear_poll())
}

// --- Communication (SPEC.md, chap. 4) : sans poste désigné, toute la séance.

#[tauri::command]
fn send_message(app: tauri::AppHandle, members: Vec<MemberId>, text: String, file: Option<String>) -> Res<()> {
    act(&app, |e, now| e.send_message(&members, &text, file, now))
}

#[tauri::command]
fn save_preset(app: tauri::AppHandle, id: String, text: String) -> Res<String> {
    act_with(&app, |e, _| e.save_preset(&id, &text))
}

#[tauri::command]
fn delete_preset(app: tauri::AppHandle, id: String) -> Res<()> {
    act(&app, |e, _| {
        e.delete_preset(&id);
        Ok(())
    })
}

/// Écrire à un poste, ou à toute la séance (`member` absent : annonce).
#[tauri::command]
fn write_chat(app: tauri::AppHandle, member: Option<MemberId>, text: String) -> Res<()> {
    act(&app, |e, now| e.write_chat(member.as_deref(), &text, now))
}

#[tauri::command]
fn read_chat(app: tauri::AppHandle, member: MemberId) -> Res<()> {
    act(&app, |e, _| {
        e.read_chat(&member);
        Ok(())
    })
}

#[tauri::command]
fn help_done(app: tauri::AppHandle, member: MemberId) -> Res<()> {
    act(&app, |e, _| e.help_done(&member))
}

/// Diffuser l'écran de l'enseignant, ou celui du poste `source`.
#[tauri::command]
fn start_cast(app: tauri::AppHandle, members: Vec<MemberId>, source: Option<MemberId>) -> Res<()> {
    *app.state::<Shared>().preview.lock().unwrap() = None;
    act(&app, |e, now| e.start_cast(&members, source.as_deref(), now))
}

/// Voir l'écran d'un poste en grand (FOCUS-1).
#[tauri::command]
fn open_focus(app: tauri::AppHandle, member: MemberId) -> Res<()> {
    let opened = app.state::<Shared>().engine.lock().unwrap().focused().cloned();
    if opened.as_ref() != Some(&member) {
        *app.state::<Shared>().focus.lock().unwrap() = None;
    }
    act(&app, |e, now| e.open_focus(&member, now))
}

#[tauri::command]
fn close_focus(app: tauri::AppHandle) -> Res<()> {
    *app.state::<Shared>().focus.lock().unwrap() = None;
    act(&app, |e, _| {
        e.close_focus();
        Ok(())
    })
}

#[tauri::command]
fn stop_cast(app: tauri::AppHandle) -> Res<()> {
    act(&app, |e, _| e.stop_cast())
}

#[tauri::command]
fn set_cast_zone(app: tauri::AppHandle, zone: Option<Zone>) -> Res<()> {
    act(&app, |e, _| e.set_cast_zone(zone))
}

/// Ouvre le dossier des rendus de la séance, ou d'un poste (RENDU-6).
#[tauri::command]
fn open_rendus(app: tauri::AppHandle, member: Option<MemberId>) -> Res<()> {
    let dir = app.state::<Shared>().engine.lock().unwrap().rendus_dir(member.as_deref()).map_err(|e| format!("{e:#}"))?;
    open_path(&dir).map_err(|e| format!("{e:#}"))
}

/// Enregistre le paquet de rattachement d'une salle (INST-3) à
/// l'emplacement choisi par l'enseignant.
#[tauri::command]
fn export_package(app: tauri::AppHandle, room_id: String, path: String) -> Res<()> {
    let package = act_with(&app, |e, now| e.export_package(&room_id, now))?;
    save_json(&PathBuf::from(path), &package, true).map_err(|e| format!("{e:#}"))
}

// --- Administrer (SPEC.md, ESPACE-1, 7.6, 6.7) --------------------------

/// Mises à jour des postes automatiques, ou versions figées (MAJ-5).
#[tauri::command]
fn set_update_auto(app: tauri::AppHandle, auto: bool) -> Res<()> {
    act(&app, |e, now| e.set_update_auto(auto, now))
}

/// Versions figées : installer la version de la console sur les postes.
#[tauri::command]
fn approve_update(app: tauri::AppHandle) -> Res<()> {
    act(&app, |e, now| e.approve_update(now))
}

/// Console jointe : redémarrer pour installer la version prête (MAJ-11).
#[tauri::command]
fn restart_for_update(app: tauri::AppHandle) -> Res<()> {
    act(&app, |e, _| e.restart_for_update())?;
    install_due(&app);
    Ok(())
}

/// Installe la version prête de cette console jointe, si c'est le moment
/// (MAJ-11) : l'exécutable est remplacé, la nouvelle version se lance et
/// celle-ci s'arrête ; en cas d'échec, l'ancienne reprend sa place.
fn install_due(app: &tauri::AppHandle) {
    let Some(ready) = app.state::<Shared>().engine.lock().unwrap().take_install() else { return };
    publish(app);
    let app = app.clone();
    std::thread::spawn(move || {
        // Laisse partir l'annonce de l'installation à la console qui porte le
        // relais, puis remplace l'exécutable (qui ne rend la main qu'en cas
        // d'échec).
        std::thread::sleep(Duration::from_millis(300));
        if let Err(e) = surveo_update::install(&ready.path) {
            log::error!("mise à jour {} de la console impossible : {e:#}", ready.version);
            app.state::<Shared>().engine.lock().unwrap().self_update_failed(format!("{e:#}"));
            publish(&app);
        }
    });
}

/// Export du journal d'audit, en CSV (AUDITC-3).
#[tauri::command]
fn export_audit(app: tauri::AppHandle, path: String) -> Res<()> {
    let csv = app.state::<Shared>().engine.lock().unwrap().audit_csv().map_err(|e| format!("{e:#}"))?;
    std::fs::write(&path, csv).map_err(|e| format!("Enregistrement impossible : {e}"))
}

/// Nom de fichier proposé pour le paquet d'une salle.
#[tauri::command]
fn package_file_name() -> &'static str {
    "surveo-rattachement.json"
}

/// Démarre le relais intégré et y attache la console.
fn start_relay(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let Some(setup) = app.state::<Shared>().engine.lock().unwrap().relay_setup() else { return };
        let cfg = RelayConfig { identity: setup.relay, trust: setup.trust, port: RELAY_PORT, discovery: Some(DISCOVERY_PORT), revocations: setup.revocations };
        match Relay::start(cfg).await {
            Ok(relay) => {
                let me = ConsoleInfo { version: CONSOLE_VERSION.into(), platform: this_platform() };
                let local = relay.attach_console(&setup.console, &setup.name, &setup.rights, &me);
                {
                    let shared = app.state::<Shared>();
                    let mut e = shared.engine.lock().unwrap();
                    e.relay = RelayView {
                        running: true,
                        joined: None,
                        port: relay.port(),
                        addresses: surveo_net::discovery::local_addresses().iter().map(|a| a.to_string()).collect(),
                        discovery_error: relay.discovery_error().map(Into::into),
                        error: None,
                    };
                    e.attach(Box::new(local.sender.clone()));
                }
                *app.state::<Shared>().relay.lock().unwrap() = Some(relay);
                publish(&app);
                let mut frames = local.frames;
                while let Some(f) = frames.recv().await {
                    on_frame(&app, f);
                }
            }
            Err(e) => {
                log::error!("relais intégré impossible à démarrer : {e:#}");
                app.state::<Shared>().engine.lock().unwrap().relay.error = Some(format!("{e:#}"));
                publish(&app);
            }
        }
    });
}

/// Console appairée : se joint au relais de l'établissement et s'y
/// reconnecte quand la liaison se perd (RELAIS-7).
fn start_client(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut backoff = Duration::from_secs(1);
        loop {
            let Some((me, trust, known)) = app.state::<Shared>().engine.lock().unwrap().client_identity() else { return };
            match remote::connect(&me, &trust, &known, CONSOLE_VERSION, DISCOVERY_PORT).await {
                Ok((ws, addr, protocol)) => {
                    log::info!("jointe au relais de l'établissement {addr} (protocole {protocol})");
                    backoff = Duration::from_secs(1);
                    let (link, mut frames) = remote::link(ws);
                    {
                        let shared = app.state::<Shared>();
                        let mut e = shared.engine.lock().unwrap();
                        e.relay_joined(&addr, Box::new(link));
                        e.relay_protocol(protocol, now_ms());
                    }
                    publish(&app);
                    while let Some(f) = frames.recv().await {
                        on_frame(&app, f);
                    }
                    log::info!("liaison au relais {addr} perdue");
                    app.state::<Shared>().engine.lock().unwrap().relay_lost(None);
                }
                Err(e) => {
                    let reason = match e.downcast_ref::<surveo_net::Refused>() {
                        Some(r) => r.0.clone(),
                        None => format!("{e:#}"),
                    };
                    app.state::<Shared>().engine.lock().unwrap().relay_lost(Some(reason));
                    publish(&app);
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(Duration::from_secs(10));
                    continue;
                }
            }
            publish(&app);
            sync_cast(&app);
        }
    });
}

/// Trame du relais, intégré ou joint : message au moteur, miniature,
/// morceau de rendu ou image d'un écran diffusé.
fn on_frame(app: &tauri::AppHandle, f: Frame) {
    match f {
        Frame::Text(t) => match serde_json::from_str::<ToConsole>(&t) {
            Ok(m) => {
                app.state::<Shared>().engine.lock().unwrap().handle(m, now_ms());
                publish(app);
            }
            Err(e) => log::debug!("message du relais illisible : {e}"),
        },
        Frame::Binary(b) => match decode_console_frame(&b) {
            Some((BinKind::Thumbnail, member, jpeg)) => {
                let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
                let _ = app.emit("thumb", Thumb { member: member.into(), data });
            }
            // Morceau d'un rendu (RENDU-1).
            Some((BinKind::Chunk, member, payload)) => {
                app.state::<Shared>().engine.lock().unwrap().handle_chunk(member, payload, now_ms());
                publish(app);
            }
            // Écran d'un poste diffusé à la classe (DIFF-3), réémis vers les
            // autres postes, ou vu en grand (FOCUS-1) : montré dans l'aperçu
            // ou la vue en grand, et sa tuile garde une miniature par
            // seconde.
            Some((BinKind::Cast, member, payload)) => {
                let shared = app.state::<Shared>();
                let frame = shared.engine.lock().unwrap().station_cast_frame(member, payload).map(|f| (f.jpeg.to_vec(), f.cast, f.focus));
                if let Some((jpeg, cast, focus)) = frame {
                    let due = shared.share_thumbs.lock().unwrap().get(member).is_none_or(|t| t.elapsed() >= Duration::from_secs(1));
                    if due {
                        shared.share_thumbs.lock().unwrap().insert(member.to_string(), Instant::now());
                        let data = base64::engine::general_purpose::STANDARD.encode(&jpeg);
                        let _ = app.emit("thumb", Thumb { member: member.into(), data });
                    }
                    if focus {
                        *shared.focus.lock().unwrap() = Some(jpeg.clone());
                        let _ = app.emit("focus-frame", ());
                    }
                    if cast {
                        *shared.preview.lock().unwrap() = Some(jpeg);
                        let _ = app.emit("cast-frame", ());
                    }
                }
            }
            None => {}
        },
    }
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let store = match arg("--dossier").map(PathBuf::from) {
        Some(d) => Store::new(d),
        None => Store::with_rendus(surveo_platform::data_dir(Component::Console), surveo_platform::files::documents_dir().join("Surveo").join("Rendus")),
    };
    let dir = store.dir.clone();
    let token_file = dir.join("jeton-capture.txt");
    // Relance après une mise à jour : l'ancienne console rend le verrou en
    // s'arrêtant (IMPL.md, 7.7). Sans verrou, la console tourne quand même,
    // comme avant qu'il existe.
    let after_update = std::env::args().any(|a| a == surveo_update::AFTER_UPDATE);
    if after_update {
        surveo_update::finish();
    }
    let mut lock = surveo_update::lock_file(&dir, "console.lock");
    for _ in 0..if after_update { 60 } else { 0 } {
        if !matches!(lock, Ok(None)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
        lock = surveo_update::lock_file(&dir, "console.lock");
    }
    let mut instance_lock = match lock {
        Ok(Some(l)) => Some(l),
        Ok(None) => {
            log::warn!("une autre console utilise déjà {}", dir.display());
            None
        }
        Err(e) => {
            log::warn!("verrou de la console impossible : {e:#}");
            None
        }
    };
    let mut engine = match Engine::new(store, now_ms()) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("Données de la console illisibles ({}) : {e:#}", dir.display());
            std::process::exit(1);
        }
    };
    // Agents livrés avec la console, vérifiés avant d'être proposés aux
    // postes (MAJ-1, MAJ-2).
    let updates = arg("--mises-a-jour").map(PathBuf::from).or_else(|| {
        std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("mises-a-jour")))
    });
    let (set_up, hosts) = (engine.is_set_up(), engine.hosts_relay());
    // Une console jointe ne livre rien : elle reçoit sa version de celle qui
    // porte le relais (MAJ-9), et l'installe au lancement si elle était
    // prête (MAJ-11).
    if let Some(dir) = updates.filter(|_| hosts || !set_up) {
        let (packages, problems) = load_packages(&dir, &surveo_identity::release::project_key(), CONSOLE_VERSION);
        log::info!("{} version(s) livrée(s) avec la console ({})", packages.len(), dir.display());
        engine.set_packages(packages, problems);
    }
    // Module de détection de harcèlement et de détresse, que la console qui
    // porte le relais livre aux postes (SENS-13).
    let module = arg("--module").map(PathBuf::from).or_else(|| std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("module-vigilance"))));
    if let Some(dir) = module.filter(|_| hosts || !set_up) {
        engine.set_vigil_module(load_module(&dir, &surveo_identity::release::project_key()));
    }
    if set_up && !hosts {
        engine.enable_self_update(surveo_identity::release::project_key());
        if let Some(ready) = engine.ready_at_start() {
            log::info!("installation de la version {} de la console, prête depuis le lancement précédent", ready.version);
            // La nouvelle version attend ce verrou pour démarrer.
            drop(instance_lock.take());
            if let Err(e) = surveo_update::install(&ready.path) {
                log::error!("mise à jour {} de la console impossible : {e:#}", ready.version);
                engine.self_update_failed(format!("{e:#}"));
            }
            instance_lock = surveo_update::lock_file(&dir, "console.lock").ok().flatten();
        }
    }
    let _instance_lock = instance_lock;
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Shared {
            engine: Mutex::new(engine),
            relay: Mutex::new(None),
            capture: Mutex::new(None),
            preview: Mutex::new(None),
            focus: Mutex::new(None),
            share_thumbs: Mutex::default(),
            token_file,
        })
        // Dernière image de la diffusion, pour son aperçu dans le panneau.
        .register_uri_scheme_protocol("cast", |ctx, _req| {
            let image = ctx.app_handle().state::<Shared>().preview.lock().unwrap().clone();
            let r = tauri::http::Response::builder().header("Cache-Control", "no-store");
            match image {
                Some(jpeg) => r.header("Content-Type", "image/jpeg").body(jpeg).unwrap(),
                None => r.status(404).body(Vec::new()).unwrap(),
            }
        })
        // Dernière image du poste vu en grand (FOCUS-1).
        .register_uri_scheme_protocol("focus", |ctx, _req| {
            let image = ctx.app_handle().state::<Shared>().focus.lock().unwrap().clone();
            let r = tauri::http::Response::builder().header("Cache-Control", "no-store");
            match image {
                Some(jpeg) => r.header("Content-Type", "image/jpeg").body(jpeg).unwrap(),
                None => r.status(404).body(Vec::new()).unwrap(),
            }
        })
        .setup(move |app| {
            match (set_up, hosts) {
                (true, true) => start_relay(app.handle().clone()),
                (true, false) => start_client(app.handle().clone()),
                _ => {}
            }
            // Une diffusion reprise avec la séance repart (DIFF-1).
            sync_cast(app.handle());
            // Échéances de la séance et des retours d'action.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut tick = tokio::time::interval(Duration::from_secs(1));
                loop {
                    tick.tick().await;
                    let changed = handle.state::<Shared>().engine.lock().unwrap().tick(now_ms());
                    if changed {
                        publish(&handle);
                        sync_cast(&handle);
                    }
                    install_due(&handle);
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            state,
            create_establishment,
            join_establishment,
            start_pairing,
            cancel_pairing,
            revoke_console,
            create_room,
            select_room,
            resize_room,
            place,
            unplace,
            open_session,
            set_end,
            close_session,
            join_session,
            leave_session,
            set_screens,
            set_session_games,
            set_etab_games,
            set_etab_vigil,
            dismiss_vigil_alert,
            identify,
            set_pause,
            set_web,
            set_banned_apps,
            set_exam,
            undo,
            list_apps,
            close_app,
            save_site_list,
            delete_site_list,
            save_app_list,
            delete_app_list,
            save_model,
            delete_model,
            duplicate_model,
            save_poll,
            delete_poll,
            add_files,
            export_library,
            import_library,
            launch_tp,
            stop_tp,
            distribute,
            distribute_dropped,
            launch_poll,
            close_poll,
            show_poll,
            clear_poll,
            send_message,
            save_preset,
            delete_preset,
            write_chat,
            read_chat,
            help_done,
            start_cast,
            open_focus,
            close_focus,
            stop_cast,
            set_cast_zone,
            open_rendus,
            export_package,
            package_file_name,
            set_update_auto,
            approve_update,
            restart_for_update,
            export_audit
        ])
        .run(tauri::generate_context!())
        .expect("échec du lancement de la console");
}
