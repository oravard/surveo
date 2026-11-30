//! Séance de bout en bout (IMPL.md, 1.2, 2.2, 3.1) : relais réel sur ce
//! poste, moteur de la console attaché au relais, et un agent réel qui
//! trouve le relais par la recherche locale, envoie des miniatures de
//! démonstration, suit les restrictions, reçoit TP et fichiers, rend son
//! travail, répond à un sondage, reçoit un message, converse avec
//! l'enseignant, demande de l'aide, reçoit une diffusion et voit son
//! écran diffusé. Une seconde console rejoint l'établissement par un code,
//! se joint au relais de la première, puis en est retirée ; une autre se
//! joint à la séance de la première. Le module de harcèlement et de
//! détresse est tiré par le poste, et ses alertes ne vont qu'aux consoles
//! désignées.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use surveo_agent::comm::{CommHelp, CommView};
use surveo_agent::core::{self, AgentSetup, SessionView, Ui};
use surveo_agent::peda::{PanelView, RenduState};
use surveo_agent::restrict::RestrictionsView;
use surveo_console::engine::{Engine, CONSOLE_VERSION};
use surveo_console::store::Store;
use surveo_console::view::{ConsoleView, StationState};
use surveo_console::{now_ms, DEFAULT_DURATION_MS};
use surveo_identity::{new_member_id, random_id, Identity};
use surveo_platform::proxy::MemoryProxy;
use surveo_console::library::{Model, PollModel};
use surveo_protocol::{decode_console_frame, BinKind, GameBasis, GameLevel, Overrun, ScreenState, ShareState, Step, ToConsole, WebPolicy, WebState, FOCUS_LEASE_MS, FOCUS_RENEW_MS};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use surveo_relay_core::{Frame, Relay, RelayConfig};

/// Port de recherche propre au test, pour ne pas gêner une console en
/// fonctionnement sur ce poste.
const DISCOVERY_PORT: u16 = 47961;

#[derive(Default)]
struct RecordingUi {
    session: Mutex<Option<SessionView>>,
    identified: Mutex<Vec<String>>,
    restrictions: Mutex<RestrictionsView>,
    pause: Mutex<Option<String>>,
    notices: Mutex<Vec<String>>,
    panel: Mutex<Option<PanelView>>,
    comm: Mutex<Option<CommView>>,
    cast_frames: AtomicUsize,
    /// Information de l'élève sur l'analyse des textes (SENS-16).
    vigil_notice: Mutex<Vec<Option<String>>>,
}

impl Ui for RecordingUi {
    fn session(&self, s: Option<&SessionView>) {
        *self.session.lock().unwrap() = s.cloned();
    }
    fn identify(&self, number: &str, _seconds: u32) {
        self.identified.lock().unwrap().push(number.into());
    }
    fn restrictions(&self, r: &RestrictionsView) {
        *self.restrictions.lock().unwrap() = r.clone();
    }
    fn pause(&self, message: Option<&str>) -> Result<(), String> {
        *self.pause.lock().unwrap() = message.map(Into::into);
        Ok(())
    }
    fn notify(&self, text: &str) {
        self.notices.lock().unwrap().push(text.into());
    }
    fn panel(&self, v: &PanelView) {
        *self.panel.lock().unwrap() = Some(v.clone());
    }
    fn comm(&self, v: &CommView) {
        *self.comm.lock().unwrap() = Some(v.clone());
    }
    fn cast_frame(&self, jpeg: &[u8]) {
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
        self.cast_frames.fetch_add(1, Ordering::Relaxed);
    }
    fn vigil_notice(&self, teacher: Option<&str>) {
        self.vigil_notice.lock().unwrap().push(teacher.map(Into::into));
    }
}

/// Attend qu'une condition soit vraie, au plus 10 s.
async fn until(what: &str, mut cond: impl FnMut() -> bool) {
    for _ in 0..200 {
        if cond() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("délai dépassé : {what}");
}

#[tokio::test(flavor = "multi_thread")]
async fn minimal_session_from_station_to_console() {
    let tmp = std::env::temp_dir().join(format!("surveo-e2e-{}", random_id()));

    // Console : établissement, salle, relais intégré.
    let mut engine = Engine::new(Store::new(tmp.join("console")), now_ms()).unwrap();
    engine.create_establishment("Lycée test", "Mme Martin").unwrap();
    let room = engine.create_room("B204", 6, 5).unwrap();
    let r = engine.relay_setup().unwrap();
    let relay = Relay::start(RelayConfig { identity: r.relay, trust: r.trust, port: 0, discovery: Some(DISCOVERY_PORT), revocations: None }).await.unwrap();
    let local = relay.attach_console(&r.console, &r.name, &r.rights, &surveo_protocol::ConsoleInfo::default());
    engine.attach(Box::new(local.sender.clone()));
    let engine = Arc::new(Mutex::new(engine));
    let thumbs = Arc::new(AtomicUsize::new(0));
    let shared = Arc::new(AtomicUsize::new(0));
    let focused = Arc::new(AtomicUsize::new(0));
    {
        let (engine, thumbs, shared, focused) = (engine.clone(), thumbs.clone(), shared.clone(), focused.clone());
        let mut frames = local.frames;
        tokio::spawn(async move {
            while let Some(f) = frames.recv().await {
                match f {
                    Frame::Text(t) => engine.lock().unwrap().handle(serde_json::from_str::<ToConsole>(&t).unwrap(), now_ms()),
                    Frame::Binary(b) => match decode_console_frame(&b).unwrap() {
                        (BinKind::Chunk, member, payload) => engine.lock().unwrap().handle_chunk(member, payload, now_ms()),
                        (BinKind::Thumbnail, _, jpeg) => {
                            assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
                            thumbs.fetch_add(1, Ordering::Relaxed);
                        }
                        // Écran du poste diffusé, réémis par la console (DIFF-3),
                        // ou vu en grand (FOCUS-1).
                        (BinKind::Cast, member, payload) => match engine.lock().unwrap().station_cast_frame(member, payload) {
                            Some(f) if f.cast => {
                                shared.fetch_add(1, Ordering::Relaxed);
                            }
                            Some(f) if f.focus => {
                                focused.fetch_add(1, Ordering::Relaxed);
                            }
                            _ => {}
                        },
                    },
                }
            }
        });
    }
    // Échéances, comme dans l'application : le bail de la vue en grand
    // est renouvelé (FOCUS_RENEW_MS), sauf quand le test suspend le tic.
    let ticking = Arc::new(AtomicBool::new(true));
    {
        let (ticker, ticking) = (engine.clone(), ticking.clone());
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                if ticking.load(Ordering::Relaxed) {
                    ticker.lock().unwrap().tick(now_ms());
                }
            }
        });
    }
    let view = |e: &Arc<Mutex<Engine>>| -> ConsoleView { e.lock().unwrap().view() };

    // Agent : paquet de la salle sans adresse de relais, il doit le trouver
    // par la recherche locale (DECOUV-1, niveau 3).
    let package = engine.lock().unwrap().package(&room).unwrap();
    assert!(package.relays.is_empty());
    let identity = Identity::enroll_agent(&package, &new_member_id("poste")).unwrap();
    let mut setup = AgentSetup::new(tmp.join("agent"), package, identity);
    setup.files_dir = tmp.join("eleve").join("Surveo");
    setup.synthetic_screen = Some(1);
    setup.discovery_port = DISCOVERY_PORT;
    let proxy = Arc::new(MemoryProxy::default());
    *proxy.value.lock().unwrap() = "réglage d'origine".into();
    setup.proxy = proxy.clone();
    let ui = Arc::new(RecordingUi::default());
    let (student, run) = core::prepare(setup, ui.clone()).unwrap();
    tokio::spawn(run);

    // Le poste apparaît allumé, à placer (SALLE-1, SALLE-3).
    until("poste allumé", || view(&engine).room.unwrap().stations.first().is_some_and(|s| s.state == StationState::On)).await;
    let st = view(&engine).room.unwrap().stations[0].clone();
    assert_eq!((st.number.as_str(), st.pos), ("01", None));

    // Identifier (SALLE-4) : le poste affiche le numéro de sa tuile.
    engine.lock().unwrap().identify(&[], now_ms()).unwrap();
    until("numéro affiché", || ui.identified.lock().unwrap().as_slice() == ["01"]).await;

    // Ouverture : le poste rejoint la séance et affiche l'indicateur (REJ-1, REJ-4).
    let end = now_ms() + DEFAULT_DURATION_MS;
    engine.lock().unwrap().open_session(end, now_ms()).unwrap();
    until("poste dans la séance", || view(&engine).room.unwrap().stations[0].state == StationState::InSession).await;
    let shown = ui.session.lock().unwrap().clone().unwrap();
    assert_eq!(shown.teacher, "Mme Martin");
    assert!(shown.ends_at_ms.abs_diff(end) < 5_000);

    // Écrans affichés (AFF-4) : les miniatures arrivent à la console.
    engine.lock().unwrap().set_screens(true).unwrap();
    until("miniatures reçues", || thumbs.load(Ordering::Relaxed) >= 2).await;
    assert_eq!(view(&engine).room.unwrap().stations[0].screen, ScreenState::On);

    // Prolongation (SEANCE-3) : l'indicateur suit la nouvelle heure de fin.
    let later = end + 15 * 60_000;
    engine.lock().unwrap().set_end(later, now_ms()).unwrap();
    until("heure de fin prolongée", || ui.session.lock().unwrap().as_ref().is_some_and(|s| s.ends_at_ms.abs_diff(later) < 5_000)).await;

    // Écran en pause avec un message, puis repris (ECRAN-1 à ECRAN-3).
    let paused = |m: Option<&str>| ui.pause.lock().unwrap().as_deref() == m;
    engine.lock().unwrap().set_pause(&[], Some("Regardez le tableau.".into()), now_ms()).unwrap();
    until("écran en pause", || paused(Some("Regardez le tableau."))).await;
    engine.lock().unwrap().set_pause(&[], None, now_ms()).unwrap();
    until("écran repris", || paused(None)).await;
    engine.lock().unwrap().set_pause(&[], Some(String::new()), now_ms()).unwrap();
    until("écran en pause", || paused(Some("Écran mis en pause par Mme Martin."))).await;

    // Filtrage web (WEB-1) : le poste pose son proxy local ; un site
    // bloqué est refusé et l'élève en est prévenu (WEB-2).
    engine.lock().unwrap().set_web(&[], Some(WebPolicy::Allow { sites: vec!["education.gouv.fr".into()] }), now_ms()).unwrap();
    until("filtrage posé", || proxy.value.lock().unwrap().starts_with("pac ")).await;
    until("filtrage annoncé", || view(&engine).room.unwrap().stations[0].web_state == WebState::On).await;
    let pac = proxy.value.lock().unwrap().clone();
    let port: u16 = pac.trim_start_matches("pac http://127.0.0.1:").trim_end_matches("/proxy.pac").parse().unwrap();
    let mut c = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    c.write_all(b"CONNECT jeux.example:443 HTTP/1.1\r\n\r\n").await.unwrap();
    let mut answer = String::new();
    c.read_to_string(&mut answer).await.unwrap();
    assert!(answer.starts_with("HTTP/1.1 403"));
    until("élève prévenu", || ui.notices.lock().unwrap().iter().any(|n| n == "jeux.example n'est pas accessible pendant la séance de Mme Martin.")).await;
    // Le repérage des jeux, actif par défaut, est dit à l'élève (CLASS-11).
    let spotting = "Les jeux ouverts sont signalés à l'enseignant.";
    assert_eq!(ui.restrictions.lock().unwrap().items, ["Web : seuls quelques sites sont ouverts", spotting]);

    // L'élève coupe le filtrage : la console le signale (MODE-3).
    *proxy.value.lock().unwrap() = "direct".into();
    until("sortie signalée", || view(&engine).room.unwrap().stations[0].web_state == WebState::Escaped).await;
    assert!(view(&engine).alerts[0].text.contains("le filtrage web a été coupé"));
    *proxy.value.lock().unwrap() = pac;

    // Applications interdites (APP-2) : une application ouverte par
    // l'élève est fermée, et l'élève en est prévenu.
    let game = tmp.join("surveo-e2e-jeu");
    std::fs::copy("/bin/sleep", &game).unwrap();
    let out = std::process::Command::new("sh").arg("-c").arg(format!("'{}' 120 >/dev/null 2>&1 & echo $!", game.display())).output().unwrap();
    let pid = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert!(std::path::Path::new(&format!("/proc/{pid}")).exists());
    engine.lock().unwrap().set_banned_apps(&[], vec!["Surveo-E2E-Jeu".into()], now_ms()).unwrap();
    until("application fermée", || !std::path::Path::new(&format!("/proc/{pid}")).exists()).await;
    until("élève prévenu", || ui.notices.lock().unwrap().iter().any(|n| n == "Surveo-E2E-Jeu a été fermée par Mme Martin.")).await;

    // Applications ouvertes d'un poste (APP-1) : la console en reçoit la liste.
    let member = view(&engine).room.unwrap().stations[0].member.clone();
    engine.lock().unwrap().list_apps(&member).unwrap();
    until("applications reçues", || view(&engine).room.unwrap().stations[0].apps.is_some()).await;

    // Repérage des jeux (CLASS-5 à CLASS-9) : un jeu ouvert paraît sur la
    // tuile, comme possible ; l'enseignant le coupe pour sa séance, puis le
    // rétablit.
    let spotted = || view(&engine).room.unwrap().stations[0].game.clone();
    let says = |line: &str| ui.restrictions.lock().unwrap().items.iter().any(|i| i == line);
    let roblox = tmp.join("robloxplayerbeta");
    std::fs::copy("/bin/sleep", &roblox).unwrap();
    let out = std::process::Command::new("sh").arg("-c").arg(format!("'{}' 120 >/dev/null 2>&1 & echo $!", roblox.display())).output().unwrap();
    let roblox_pid = String::from_utf8_lossy(&out.stdout).trim().to_string();
    until("jeu repéré", || spotted().is_some_and(|g| g.basis == GameBasis::App && g.level == GameLevel::Possible && g.app.is_some())).await;
    engine.lock().unwrap().set_session_games(false, now_ms()).unwrap();
    until("repérage coupé", || spotted().is_none() && !says(spotting)).await;
    engine.lock().unwrap().set_session_games(true, now_ms()).unwrap();
    until("jeu repéré de nouveau", || spotted().is_some() && says(spotting)).await;

    // Mode examen (EXAM-1 à EXAM-3) : l'élève le voit avec son heure de
    // fin ; sa liste d'autorisation remplace le filtrage, puis le rend.
    // Aucun repérage des jeux pendant l'examen (CLASS-10).
    let exam_end = now_ms() + 20 * 60_000;
    engine.lock().unwrap().set_exam(Some((exam_end, vec!["moodle.example".into()])), now_ms()).unwrap();
    until("examen affiché", || ui.restrictions.lock().unwrap().exam_ends_at_ms.is_some_and(|t| t.abs_diff(exam_end) < 5_000)).await;
    assert_eq!(ui.restrictions.lock().unwrap().items[0], "Web : seuls les sites de l'examen sont ouverts");
    until("pas de repérage en examen", || spotted().is_none()).await;
    assert!(!says(spotting));
    engine.lock().unwrap().set_exam(None, now_ms()).unwrap();
    until("examen levé", || ui.restrictions.lock().unwrap().exam_ends_at_ms.is_none()).await;
    assert_eq!(ui.restrictions.lock().unwrap().items[0], "Web : seuls quelques sites sont ouverts");
    until("repérage repris après l'examen", || spotted().is_some()).await;
    std::process::Command::new("kill").arg(&roblox_pid).status().unwrap();

    // TP de trois étapes avec un fichier joint (critères 1 et 3 du chap. 3).
    let sujet: Vec<u8> = (0..600_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(tmp.join("sujet.pdf"), &sujet).unwrap();
    let step = |o: &str| Step { objective: o.into(), instructions: "## Consignes".into(), minutes: 20, overrun: Overrun::Nothing };
    let model = {
        let mut e = engine.lock().unwrap();
        let joint = e.add_file(&tmp.join("sujet.pdf")).unwrap();
        e.save_model(Model { id: String::new(), title: "Adressage IPv4".into(), steps: vec![step("Adresser"), step("Tester"), step("Rédiger")], expected: 1, files: vec![joint] })
            .unwrap()
    };
    engine.lock().unwrap().launch_tp(&[], &model, now_ms()).unwrap();
    let panel = || ui.panel.lock().unwrap().clone().unwrap_or_else(|| student.view());
    until("TP affiché", || panel().tp.is_some_and(|t| t.steps.len() == 3 && t.files.iter().all(|f| f.received))).await;
    let joint = std::fs::read_dir(tmp.join("eleve").join("Surveo")).unwrap().next().unwrap().unwrap().path().join("sujet.pdf");
    assert_eq!(std::fs::read(&joint).unwrap(), sujet, "fichier joint reçu en plusieurs morceaux");
    let tile = || view(&engine).room.unwrap().stations[0].clone();
    until("étape en cours vue de la console", || tile().tp.is_some_and(|t| t.step == Some(0) && t.known)).await;
    student.set_step(0, true);
    until("étape 2 vue de la console", || tile().tp.is_some_and(|t| t.step == Some(1))).await;
    assert_eq!((tile().files_total, tile().files_received), (1, 1));

    // Distribution : un fichier de l'élève du même nom reste intact.
    let folder = joint.parent().unwrap().to_path_buf();
    std::fs::write(folder.join("cours.txt"), b"notes de l'eleve").unwrap();
    std::fs::write(tmp.join("cours.txt"), b"cours du professeur").unwrap();
    {
        let mut e = engine.lock().unwrap();
        let f = e.add_file(&tmp.join("cours.txt")).unwrap();
        e.distribute(&[], vec![f], now_ms()).unwrap();
    }
    until("fichier distribué reçu", || folder.join("cours (2).txt").exists()).await;
    until("élève prévenu", || ui.notices.lock().unwrap().iter().any(|n| n == "Mme Martin vous a envoyé « cours.txt ».")).await;
    assert_eq!(std::fs::read(folder.join("cours.txt")).unwrap(), b"notes de l'eleve");

    // Rendu (RENDU-1, RENDU-2) : rangé côté enseignant, accusé chez l'élève.
    let travail = tmp.join("compte-rendu.odt");
    std::fs::write(&travail, b"mon compte rendu").unwrap();
    student.submit(&travail).unwrap();
    until("rendu reçu", || panel().rendus.iter().any(|r| matches!(r.state, RenduState::Received { .. }))).await;
    let rangé = engine.lock().unwrap().rendus_dir(Some(&member)).unwrap().join("compte-rendu.odt");
    assert_eq!(std::fs::read(rangé).unwrap(), b"mon compte rendu");
    until("compte des rendus", || tile().tp.is_some_and(|t| t.rendus == 1)).await;

    // Sondage : la réponse remonte, les résultats montrés reviennent sans nom.
    let q = PollModel { id: String::new(), question: "Où en êtes-vous ?".into(), options: vec!["Fini".into(), "Bloqué".into()], multiple: false };
    engine.lock().unwrap().launch_poll(&[], q, None, now_ms()).unwrap();
    until("sondage affiché", || panel().poll.is_some_and(|p| p.open)).await;
    student.answer(vec![1]);
    until("réponse reçue", || view(&engine).session.unwrap().poll.unwrap().counts == [0, 1]).await;
    engine.lock().unwrap().show_poll(true, now_ms()).unwrap();
    until("résultats montrés", || panel().poll.is_some_and(|p| p.results == Some(vec![0, 1]))).await;

    // Message à toute la séance : au premier plan, avec le nom de
    // l'enseignant, et gardé dans la conversation (MSG-1, MSG-2).
    let comm = || ui.comm.lock().unwrap().clone().unwrap_or_else(|| student.comm());
    engine.lock().unwrap().send_message(&[], "Rangez vos affaires.", None, now_ms()).unwrap();
    until("message affiché", || comm().messages.len() == 1).await;
    assert_eq!((comm().teacher.as_str(), comm().messages[0].text.as_str()), ("Mme Martin", "Rangez vos affaires."));
    until("message remis", || view(&engine).session.unwrap().messages.is_empty()).await;
    student.dismiss_message(&comm().messages[0].id);
    assert!(comm().messages.is_empty() && comm().lines[0].message);

    // Conversation (CHAT-1, CHAT-4) : la ligne de l'élève arrive à la
    // console et lui est confirmée ; la réponse le prévient discrètement.
    student.say("Je suis bloqué à l'étape 2").unwrap();
    let chat = || view(&engine).session.unwrap().chats.into_iter().find(|c| c.member.as_deref() == Some(member.as_str()));
    until("ligne reçue par l'enseignant", || chat().is_some_and(|c| c.unread == 1)).await;
    until("ligne confirmée", || comm().lines.iter().any(|l| !l.teacher && l.sent)).await;
    engine.lock().unwrap().write_chat(Some(&member), "J'arrive.", now_ms()).unwrap();
    until("réponse reçue", || comm().unread == 1).await;
    assert!(ui.notices.lock().unwrap().iter().any(|n| n.starts_with("Mme Martin vous a écrit")));

    // Demande d'aide (AIDE-1 à AIDE-4) : son rang, puis prise en compte.
    student.ask_help();
    until("demande dans la file", || view(&engine).session.unwrap().help.len() == 1).await;
    until("rang connu de l'élève", || comm().help == CommHelp::Waiting { rank: Some(1) }).await;
    assert_eq!(tile().help, Some(1));
    engine.lock().unwrap().help_done(&member).unwrap();
    until("prise en compte", || matches!(comm().help, CommHelp::Taken { .. })).await;
    until("plus de demande annoncée", || view(&engine).session.unwrap().help.is_empty() && tile().help.is_none()).await;

    // Diffusion de l'écran de l'enseignant (DIFF-1, DIFF-2).
    engine.lock().unwrap().start_cast(&[], None, now_ms()).unwrap();
    until("diffusion annoncée", || comm().cast.is_some_and(|c| c.source == "Mme Martin")).await;
    let jpeg = [0xFF, 0xD8, 0xFF, 0xD9];
    for _ in 0..40 {
        if ui.cast_frames.load(Ordering::Relaxed) > 0 {
            break;
        }
        assert!(engine.lock().unwrap().teacher_cast_frame(&jpeg));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ui.cast_frames.load(Ordering::Relaxed) > 0, "image de la diffusion reçue");
    engine.lock().unwrap().stop_cast().unwrap();
    until("diffusion arrêtée", || comm().cast.is_none()).await;

    // Écran du poste vu en grand (FOCUS-1) : ses images montent vers la
    // console seule, et l'élève n'en voit rien (FOCUS-5).
    assert!(engine.lock().unwrap().start_cast(&[], Some(&member), now_ms()).is_err(), "pas sans l'avoir vu (FOCUS-4)");
    engine.lock().unwrap().open_focus(&member, now_ms()).unwrap();
    until("images de la vue en grand reçues", || focused.load(Ordering::Relaxed) >= 2).await;
    assert!(comm().sharing.is_none() && comm().cast.is_none());
    assert_eq!(tile().screen, ScreenState::On);

    // Montré à la classe depuis la vue (DIFF-3) : l'élève en est informé,
    // ses images repartent vers les autres postes ; à l'arrêt, la vue en
    // grand continue, puis, fermée, les miniatures reprennent.
    engine.lock().unwrap().start_cast(&[], Some(&member), now_ms()).unwrap();
    until("élève informé", || comm().sharing.is_some_and(|s| !s.asking)).await;
    until("images du poste reçues", || shared.load(Ordering::Relaxed) >= 2).await;
    assert_eq!(view(&engine).session.unwrap().cast.unwrap().share, ShareState::On);
    assert!(tile().sharing);
    engine.lock().unwrap().stop_cast().unwrap();
    until("partage arrêté", || comm().sharing.is_none()).await;
    let n = focused.load(Ordering::Relaxed);
    until("vue en grand reprise", || focused.load(Ordering::Relaxed) > n).await;
    engine.lock().unwrap().close_focus();
    let n = thumbs.load(Ordering::Relaxed);
    until("miniatures reprises", || thumbs.load(Ordering::Relaxed) > n).await;

    // Une console qui ne renouvelle plus la vue en grand (fermée, lien
    // coupé) : le poste revient de lui-même aux miniatures.
    engine.lock().unwrap().open_focus(&member, now_ms()).unwrap();
    until("vue en grand rouverte", || tile().screen == ScreenState::On && focused.load(Ordering::Relaxed) > n).await;
    ticking.store(false, Ordering::Relaxed);
    let n = thumbs.load(Ordering::Relaxed);
    let lease = Instant::now();
    while thumbs.load(Ordering::Relaxed) == n {
        assert!(lease.elapsed() < Duration::from_millis(FOCUS_LEASE_MS + 5_000), "bail de la vue en grand jamais échu");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(lease.elapsed() >= Duration::from_millis(FOCUS_LEASE_MS - FOCUS_RENEW_MS - 1_000), "bail échu trop tôt");
    ticking.store(true, Ordering::Relaxed);
    engine.lock().unwrap().close_focus();
    engine.lock().unwrap().start_cast(&[], None, now_ms()).unwrap();
    until("diffusion annoncée", || comm().cast.is_some()).await;

    // Clôture (SEANCE-5) : retour à l'état d'origine, confirmé au
    // récapitulatif (RESTR-5) ; plus aucune miniature ni restriction.
    engine.lock().unwrap().close_session(now_ms(), false).unwrap();
    until("indicateur retiré", || ui.session.lock().unwrap().is_none()).await;
    until("pause levée", || paused(None)).await;
    until("réglage d'origine rétabli", || *proxy.value.lock().unwrap() == "réglage d'origine").await;
    until("remise en état confirmée", || view(&engine).closure.unwrap().restored == ["poste 01"]).await;
    // Fichiers distribués retirés, celui de l'élève intact (DISTRIB-6, DISTRIB-7).
    assert!(!joint.exists() && !folder.join("cours (2).txt").exists());
    assert_eq!(std::fs::read(folder.join("cours.txt")).unwrap(), b"notes de l'eleve");
    assert!(student.view().ended.is_some() && !student.view().can_submit, "zone de dépôt fermée (RENDU-8)");
    // Diffusion arrêtée, conversation plus accessible (critère 8 du chap. 4).
    assert!(comm().cast.is_none() && comm().lines.is_empty() && !comm().in_session);
    assert_eq!(view(&engine).room.unwrap().stations[0].state, StationState::On);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let n = thumbs.load(Ordering::Relaxed);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(thumbs.load(Ordering::Relaxed), n, "des miniatures arrivent encore après la clôture");

    let _ = std::fs::remove_dir_all(&tmp);
}

/// Mise à jour de bout en bout (IMPL.md, 7.5) : la console livre l'agent
/// de sa version, signé ; un poste plus ancien ne le reçoit pas pendant la
/// séance de sa salle (MAJ-4), puis le tire à travers le relais, vérifie
/// la signature et l'empreinte, et l'installe (MAJ-1, MAJ-2).
#[tokio::test(flavor = "multi_thread")]
async fn an_older_station_updates_itself_after_the_session() {
    use surveo_console::engine::{load_packages, CONSOLE_VERSION};
    use surveo_identity::release::{Product, ProjectKey, Release};
    use surveo_protocol::{this_platform, CHUNK_SIZE};

    let tmp = std::env::temp_dir().join(format!("surveo-e2e-maj-{}", random_id()));
    let key = ProjectKey::generate();

    // Console, avec l'agent de sa version pour ce système.
    let mut engine = Engine::new(Store::new(tmp.join("console")), now_ms()).unwrap();
    engine.create_establishment("Lycée test", "Mme Martin").unwrap();
    let room = engine.create_room("B204", 6, 5).unwrap();
    let program: Vec<u8> = (0..(3 * CHUNK_SIZE as usize + 1234)).map(|i| (i % 251) as u8).collect();
    let shipped = tmp.join("mises-a-jour");
    std::fs::create_dir_all(&shipped).unwrap();
    std::fs::write(shipped.join("surveo-agent-test"), &program).unwrap();
    let release = Release::new(Product::Agent, &this_platform(), CONSOLE_VERSION, program.len() as u64, &surveo_platform::files::sha256_hex(&program));
    surveo_identity::save_json(&shipped.join("surveo-agent-test.maj"), &key.sign(&release), false).unwrap();
    let (packages, problems) = load_packages(&shipped, &key.verifying_key(), CONSOLE_VERSION);
    assert!(problems.is_empty(), "{problems:?}");
    engine.set_packages(packages, problems);

    let r = engine.relay_setup().unwrap();
    let relay = Relay::start(RelayConfig { identity: r.relay, trust: r.trust, port: 0, discovery: None, revocations: None }).await.unwrap();
    let addr = format!("127.0.0.1:{}", relay.port());
    let local = relay.attach_console(&r.console, &r.name, &r.rights, &surveo_protocol::ConsoleInfo::default());
    engine.attach(Box::new(local.sender.clone()));
    let engine = Arc::new(Mutex::new(engine));
    {
        let (handler, ticker) = (engine.clone(), engine.clone());
        let mut frames = local.frames;
        tokio::spawn(async move {
            while let Some(f) = frames.recv().await {
                if let Frame::Text(t) = f {
                    handler.lock().unwrap().handle(serde_json::from_str::<ToConsole>(&t).unwrap(), now_ms());
                }
            }
        });
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(100)).await;
                ticker.lock().unwrap().tick(now_ms());
            }
        });
    }
    let tile = || engine.lock().unwrap().view().room.unwrap().stations.first().cloned();

    // La séance est ouverte avant que le poste n'arrive.
    engine.lock().unwrap().open_session(now_ms() + DEFAULT_DURATION_MS, now_ms()).unwrap();

    // Agent d'une version plus ancienne, qui fait confiance à la clé du test.
    let mut package = engine.lock().unwrap().package(&room).unwrap();
    package.relays = vec![addr];
    let identity = Identity::enroll_agent(&package, &new_member_id("poste")).unwrap();
    let mut setup = AgentSetup::new(tmp.join("agent"), package, identity);
    setup.files_dir = tmp.join("eleve").join("Surveo");
    setup.discovery_port = 47962;
    setup.proxy = Arc::new(MemoryProxy::default());
    setup.info.version = "0.0.1".into();
    setup.update_key = key.verifying_key();
    let installed: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
    {
        let installed = installed.clone();
        setup.installer = Arc::new(move |path: &std::path::Path| {
            installed.lock().unwrap().push(std::fs::read(path)?);
            Ok(())
        });
    }
    let ui = Arc::new(RecordingUi::default());
    let (_student, run) = core::prepare(setup, ui.clone()).unwrap();
    tokio::spawn(run);

    until("poste dans la séance", || tile().is_some_and(|s| s.state == StationState::InSession)).await;
    let t = tile().unwrap();
    assert_eq!(t.version.as_deref(), Some("0.0.1"));
    assert_eq!(t.update.as_deref(), Some(format!("À mettre à jour en {CONSOLE_VERSION} après la séance").as_str()));
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(installed.lock().unwrap().is_empty(), "rien ne s'installe pendant la séance (MAJ-4)");

    // Fin de la séance : la mise à jour part, arrive intacte, s'installe.
    engine.lock().unwrap().close_session(now_ms(), false).unwrap();
    until("mise à jour installée", || !installed.lock().unwrap().is_empty()).await;
    assert_eq!(installed.lock().unwrap()[0], program);
    until("installation annoncée", || tile().and_then(|s| s.update).as_deref() == Some("Mise à jour : installation…")).await;
    let audit = engine.lock().unwrap().view().audit.unwrap();
    assert!(audit.iter().any(|a| a.action == format!("Mise à jour en {CONSOLE_VERSION} proposée") && a.target == "poste 01"), "{audit:?}");

    // Une console sans le rôle enseignant n'est pas obéie (CONF-3), sauf
    // pour identifier un poste (SALLE-4) ou voir son écran (MULTI-8).
    let mut other = relay.attach_console("console-technicien", "M. Petit", &[surveo_protocol::Right::Technician], &surveo_protocol::ConsoleInfo::default());
    let cmd = surveo_protocol::Command::ListApps;
    other.sender.send(&surveo_protocol::FromConsole::Send { id: 4242, to: surveo_protocol::Target::All, cmd });
    let refusal = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(f) = other.frames.recv().await {
            if let Frame::Text(t) = f {
                if let Ok(ToConsole::FromAgent { msg: surveo_protocol::AgentMsg::Ack { id: 4242, ok, detail }, .. }) = serde_json::from_str(&t) {
                    return (ok, detail);
                }
            }
        }
        panic!("relais fermé");
    })
    .await
    .expect("réponse du poste");
    assert_eq!(refusal, (false, Some("la console n'a pas le rôle enseignant".into())));
    let cmd = surveo_protocol::Command::Identify { number: "07".into(), seconds: 3 };
    other.sender.send(&surveo_protocol::FromConsole::Send { id: 4243, to: surveo_protocol::Target::All, cmd });
    until("poste identifié par le technicien", || ui.identified.lock().unwrap().as_slice() == ["07"]).await;

    let _ = std::fs::remove_dir_all(&tmp);
}

/// Moteur attaché à un flux de trames du relais, et ses échéances.
fn drive(engine: Arc<Mutex<Engine>>, frames: tokio::sync::mpsc::Receiver<Frame>) {
    drive_counting(engine, frames, Arc::default());
}

/// De même, en comptant les images reçues pour la vue en grand.
fn drive_counting(engine: Arc<Mutex<Engine>>, mut frames: tokio::sync::mpsc::Receiver<Frame>, focused: Arc<AtomicUsize>) {
    let ticker = engine.clone();
    tokio::spawn(async move {
        while let Some(f) = frames.recv().await {
            match f {
                Frame::Text(t) => engine.lock().unwrap().handle(serde_json::from_str::<ToConsole>(&t).unwrap(), now_ms()),
                Frame::Binary(b) => match decode_console_frame(&b) {
                    Some((BinKind::Cast, member, payload)) => {
                        if engine.lock().unwrap().station_cast_frame(member, payload).is_some_and(|f| f.focus) {
                            focused.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Some((BinKind::Chunk, member, payload)) => engine.lock().unwrap().handle_chunk(member, payload, now_ms()),
                    _ => {}
                },
            }
        }
    });
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(100)).await;
            ticker.lock().unwrap().tick(now_ms());
        }
    });
}

/// Une seconde console rejoint l'établissement par un code, à travers le
/// relais réel de la première, s'y joint, voit le poste dans la séance de
/// l'autre sans pouvoir en ouvrir une dans la même salle, puis est retirée
/// (PAIR-1 à PAIR-11, RELAIS-7, MULTI-5).
#[tokio::test(flavor = "multi_thread")]
async fn a_second_console_pairs_joins_the_relay_and_is_revoked() {
    use surveo_console::remote;
    use surveo_protocol::Right;
    let tmp = std::env::temp_dir().join(format!("surveo-e2e-{}", random_id()));
    let mut host = Engine::new(Store::new(tmp.join("console")), now_ms()).unwrap();
    host.create_establishment("Lycée test", "M. Durand").unwrap();
    let room = host.create_room("B204", 6, 5).unwrap();
    let r = host.relay_setup().unwrap();
    let relay = Relay::start(RelayConfig { identity: r.relay, trust: r.trust, port: 0, discovery: None, revocations: None }).await.unwrap();
    let addr = format!("127.0.0.1:{}", relay.port());
    let local = relay.attach_console(&r.console, &r.name, &r.rights, &surveo_protocol::ConsoleInfo::default());
    host.attach(Box::new(local.sender.clone()));
    let host = Arc::new(Mutex::new(host));
    drive(host.clone(), local.frames);

    // Un poste de la salle entre dans la séance de la première console.
    let mut package = host.lock().unwrap().package(&room).unwrap();
    package.relays = vec![addr.clone()];
    let identity = Identity::enroll_agent(&package, &new_member_id("poste")).unwrap();
    let mut setup = AgentSetup::new(tmp.join("agent"), package, identity);
    setup.files_dir = tmp.join("eleve").join("Surveo");
    setup.discovery_port = 47963;
    setup.proxy = Arc::new(MemoryProxy::default());
    let (_student, run) = core::prepare(setup, Arc::new(RecordingUi::default())).unwrap();
    tokio::spawn(run);
    host.lock().unwrap().open_session(now_ms() + DEFAULT_DURATION_MS, now_ms()).unwrap();
    let host_tile = || host.lock().unwrap().view().room.unwrap().stations.first().cloned();
    until("poste dans la séance", || host_tile().is_some_and(|s| s.state == StationState::InSession)).await;

    // Code d'appairage : enseignant seulement, par défaut (PAIR-3).
    let code = host.lock().unwrap().start_pairing(&[Right::Teacher], now_ms()).unwrap();
    let Err(e) = remote::pair("ZZZZ-ZZZZ", "Mme Martin", Some(&addr), "0.6.0", 47964).await else { panic!("mauvais code accepté") };
    assert_eq!(e.to_string(), "Code d'appairage incorrect ou expiré.");
    let (grant, secret, via) = remote::pair(&code.to_lowercase(), "Mme Martin", Some(&addr), "0.6.0", 47964).await.unwrap();
    let mut joined = Engine::new(Store::new(tmp.join("console-2")), now_ms()).unwrap();
    joined.join_establishment(grant, secret, "Mme Martin", &via, now_ms()).unwrap();
    assert_eq!(joined.rights(), &[Right::Teacher]);

    // Elle se joint au relais, et voit le poste dans la séance de l'autre.
    let (me, trust, known) = joined.client_identity().unwrap();
    let (ws, at, _) = remote::connect(&me, &trust, &known, CONSOLE_VERSION, 47964).await.unwrap();
    assert_eq!(at, addr);
    let (link, frames) = remote::link(ws);
    joined.relay_joined(&at, Box::new(link));
    let joined = Arc::new(Mutex::new(joined));
    drive(joined.clone(), frames);
    let tile = || joined.lock().unwrap().view().room.unwrap().stations.first().cloned();
    until("poste vu dans une autre séance", || tile().is_some_and(|s| s.state == StationState::Elsewhere)).await;
    let err = joined.lock().unwrap().open_session(now_ms() + DEFAULT_DURATION_MS, now_ms()).unwrap_err().to_string();
    assert!(err.contains("par une autre console"), "{err}");
    let row = || host.lock().unwrap().view().consoles.unwrap().consoles.into_iter().find(|c| c.name == "Mme Martin");
    until("seconde console connectée", || row().is_some_and(|c| c.connected)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(host_tile().unwrap().state, StationState::InSession, "la séance de la première console tient");

    // Retrait : la seconde console est déconnectée, puis refusée.
    let member = row().unwrap().member;
    host.lock().unwrap().revoke_console(&member, now_ms()).unwrap();
    until("seconde console déconnectée", || row().is_some_and(|c| !c.connected && c.revoked)).await;
    let Err(e) = remote::connect(&me, &trust, &[addr.clone()], CONSOLE_VERSION, 47964).await else { panic!("console retirée acceptée") };
    assert!(e.to_string().contains("console retirée de l'établissement"), "{e:#}");
    let audit = host.lock().unwrap().view().audit.unwrap();
    assert!(audit.iter().any(|a| a.action == "Console appairée (enseignant)" && a.target == "Mme Martin"), "{audit:?}");
    assert!(audit.iter().any(|a| a.action == "Console retirée de l'établissement" && a.target == "Mme Martin"), "{audit:?}");

    let _ = std::fs::remove_dir_all(&tmp);
}

/// Configuration de l'établissement à travers le relais réel (RECONF-6,
/// RECONF-7) : une console jointe voit le plan et les numéros de la
/// console qui porte le relais, y place un poste et y crée une salle ; un
/// enseignant seul ne crée pas de salle.
#[tokio::test(flavor = "multi_thread")]
async fn a_joined_console_shares_the_rooms_of_the_relay_console() {
    use surveo_console::remote;
    use surveo_console::store::Pos;
    use surveo_protocol::Right;
    let tmp = std::env::temp_dir().join(format!("surveo-e2e-{}", random_id()));
    let mut host = Engine::new(Store::new(tmp.join("console")), now_ms()).unwrap();
    host.create_establishment("Lycée test", "M. Durand").unwrap();
    let room = host.create_room("B204", 6, 5).unwrap();
    let r = host.relay_setup().unwrap();
    let relay = Relay::start(RelayConfig { identity: r.relay, trust: r.trust, port: 0, discovery: None, revocations: None }).await.unwrap();
    let addr = format!("127.0.0.1:{}", relay.port());
    let local = relay.attach_console(&r.console, &r.name, &r.rights, &surveo_protocol::ConsoleInfo::default());
    host.attach(Box::new(local.sender.clone()));
    let host = Arc::new(Mutex::new(host));
    drive(host.clone(), local.frames);

    // Un technicien rejoint l'établissement, puis le relais.
    let code = host.lock().unwrap().start_pairing(&[Right::Teacher, Right::Technician], now_ms()).unwrap();
    let (grant, secret, via) = remote::pair(&code, "M. Petit", Some(&addr), "0.8.1", 47965).await.unwrap();
    let mut tech = Engine::new(Store::new(tmp.join("console-2")), now_ms()).unwrap();
    tech.join_establishment(grant, secret, "M. Petit", &via, now_ms()).unwrap();
    let (me, trust, known) = tech.client_identity().unwrap();
    let (ws, at, _) = remote::connect(&me, &trust, &known, CONSOLE_VERSION, 47965).await.unwrap();
    let (link, frames) = remote::link(ws);
    tech.relay_joined(&at, Box::new(link));
    let tech = Arc::new(Mutex::new(tech));
    drive(tech.clone(), frames);

    // Un poste de la salle se connecte : la console qui porte le relais le
    // numérote, et la console jointe voit le même numéro.
    let mut package = host.lock().unwrap().package(&room).unwrap();
    package.relays = vec![addr.clone()];
    let identity = Identity::enroll_agent(&package, &new_member_id("poste")).unwrap();
    let member = identity.member().to_string();
    let mut setup = AgentSetup::new(tmp.join("agent"), package, identity);
    setup.files_dir = tmp.join("eleve").join("Surveo");
    setup.discovery_port = 47966;
    setup.proxy = Arc::new(MemoryProxy::default());
    let (_student, run) = core::prepare(setup, Arc::new(RecordingUi::default())).unwrap();
    tokio::spawn(run);
    let tile = |e: &Arc<Mutex<Engine>>| e.lock().unwrap().view().room.and_then(|r| r.stations.first().cloned());
    until("poste numéroté vu par la console jointe", || tile(&tech).is_some_and(|s| s.number == "01" && s.state == StationState::On)).await;

    // Elle le place sur le plan : la console qui porte le relais l'applique,
    // et les deux plans concordent.
    tech.lock().unwrap().place(&member, Pos { col: 3, row: 2 }).unwrap();
    let placed = |e: &Arc<Mutex<Engine>>| tile(e).is_some_and(|s| s.pos == Some(Pos { col: 3, row: 2 }));
    until("poste placé sur les deux consoles", || placed(&host) && placed(&tech)).await;

    // Elle crée une salle, qu'elle choisit dès qu'elle arrive.
    let c102 = tech.lock().unwrap().create_room("C102", 4, 3).unwrap();
    until("salle créée", || tech.lock().unwrap().view().room.is_some_and(|r| r.id == c102)).await;
    assert_eq!(host.lock().unwrap().view().rooms.len(), 2);
    let serial = |e: &Arc<Mutex<Engine>>| e.lock().unwrap().view().config.serial;
    until("même configuration", || serial(&host) == serial(&tech)).await;
    let audit = host.lock().unwrap().view().audit.unwrap();
    assert!(audit.iter().any(|a| a.action == "Salle créée (4 × 3)" && a.who == "M. Petit"), "{audit:?}");

    let _ = std::fs::remove_dir_all(&tmp);
}

/// Plusieurs consoles sur une séance, à travers le relais réel (MULTI-6 à
/// MULTI-11) : une console enseignant se joint à la séance de la
/// première, l'élève la voit nommée et lit ce qu'elle lui écrit ; elle
/// regarde son écran en grand sans rien changer chez la responsable, puis
/// quitte la séance.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_console_joins_the_session_of_the_first() {
    use surveo_console::remote;
    use surveo_protocol::Right;
    let tmp = std::env::temp_dir().join(format!("surveo-e2e-{}", random_id()));
    let mut host = Engine::new(Store::new(tmp.join("console")), now_ms()).unwrap();
    host.create_establishment("Lycée test", "M. Durand").unwrap();
    let room = host.create_room("B204", 6, 5).unwrap();
    let r = host.relay_setup().unwrap();
    let relay = Relay::start(RelayConfig { identity: r.relay, trust: r.trust, port: 0, discovery: None, revocations: None }).await.unwrap();
    let addr = format!("127.0.0.1:{}", relay.port());
    let local = relay.attach_console(&r.console, &r.name, &r.rights, &surveo_protocol::ConsoleInfo::default());
    host.attach(Box::new(local.sender.clone()));
    let host = Arc::new(Mutex::new(host));
    let host_focused = Arc::new(AtomicUsize::new(0));
    drive_counting(host.clone(), local.frames, host_focused.clone());

    // Un poste de la salle, dans la séance de la première console.
    let mut package = host.lock().unwrap().package(&room).unwrap();
    package.relays = vec![addr.clone()];
    let identity = Identity::enroll_agent(&package, &new_member_id("poste")).unwrap();
    let member = identity.member().to_string();
    let mut setup = AgentSetup::new(tmp.join("agent"), package, identity);
    setup.files_dir = tmp.join("eleve").join("Surveo");
    setup.synthetic_screen = Some(1);
    setup.discovery_port = 47967;
    setup.proxy = Arc::new(MemoryProxy::default());
    let ui = Arc::new(RecordingUi::default());
    let (_student, run) = core::prepare(setup, ui.clone()).unwrap();
    tokio::spawn(run);
    host.lock().unwrap().open_session(now_ms() + DEFAULT_DURATION_MS, now_ms()).unwrap();
    let tile = |e: &Arc<Mutex<Engine>>| e.lock().unwrap().view().room.and_then(|r| r.stations.first().cloned());
    until("poste dans la séance", || tile(&host).is_some_and(|s| s.state == StationState::InSession)).await;

    // Une collègue rejoint l'établissement, puis le relais.
    let code = host.lock().unwrap().start_pairing(&[Right::Teacher], now_ms()).unwrap();
    let (grant, secret, via) = remote::pair(&code, "Mme Martin", Some(&addr), "0.9.0", 47968).await.unwrap();
    let mut other = Engine::new(Store::new(tmp.join("console-2")), now_ms()).unwrap();
    other.join_establishment(grant, secret, "Mme Martin", &via, now_ms()).unwrap();
    let (me, trust, known) = other.client_identity().unwrap();
    let (ws, at, _) = remote::connect(&me, &trust, &known, CONSOLE_VERSION, 47968).await.unwrap();
    let (link, frames) = remote::link(ws);
    other.relay_joined(&at, Box::new(link));
    let other = Arc::new(Mutex::new(other));
    let focused = Arc::new(AtomicUsize::new(0));
    drive_counting(other.clone(), frames, focused.clone());

    // La salle lui dit la séance de M. Durand ; elle s'y joint (MULTI-6).
    until("séance annoncée", || other.lock().unwrap().view().joinable.is_some_and(|j| j.can_join)).await;
    other.lock().unwrap().join_session(now_ms()).unwrap();
    until("séance rejointe", || other.lock().unwrap().view().session.is_some()).await;
    until("poste dans la séance, vu par la console jointe", || tile(&other).is_some_and(|s| s.state == StationState::InSession)).await;
    assert_eq!(other.lock().unwrap().view().session.unwrap().teacher, "M. Durand");
    // L'élève la voit nommée (MULTI-9) ; la responsable aussi (MULTI-10).
    until("console jointe nommée chez l'élève", || ui.session.lock().unwrap().as_ref().is_some_and(|s| s.with == ["Mme Martin"])).await;
    assert_eq!(host.lock().unwrap().view().session.unwrap().guests[0].name, "Mme Martin");

    // Elle écrit à l'élève : la ligne lui arrive sous son nom.
    other.lock().unwrap().write_chat(Some(&member), "Je passe te voir.", now_ms()).unwrap();
    let line = || ui.comm.lock().unwrap().as_ref().and_then(|c| c.lines.iter().find(|l| l.text == "Je passe te voir.").cloned());
    until("ligne reçue par l'élève", || line().is_some()).await;
    assert_eq!(line().unwrap().author.as_deref(), Some("Mme Martin"));

    // Elle regarde l'écran du poste en grand : la responsable n'en voit
    // rien et garde son plan (MULTI-7).
    other.lock().unwrap().open_focus(&member, now_ms()).unwrap();
    until("images de la vue en grand reçues", || focused.load(Ordering::Relaxed) >= 2).await;
    assert_eq!(host_focused.load(Ordering::Relaxed), 0);
    assert!(host.lock().unwrap().view().session.unwrap().focus.is_none());

    // Elle quitte la séance : l'indicateur ne la nomme plus.
    other.lock().unwrap().leave_session(now_ms()).unwrap();
    until("console jointe partie", || ui.session.lock().unwrap().as_ref().is_some_and(|s| s.with.is_empty())).await;
    assert!(host.lock().unwrap().view().session.unwrap().guests.is_empty());
    let audit = host.lock().unwrap().view().audit.unwrap();
    assert!(audit.iter().any(|a| a.action == "Console jointe à la séance" && a.who == "Mme Martin"), "{audit:?}");

    let _ = std::fs::remove_dir_all(&tmp);
}

/// Mise à jour d'une console jointe à travers le relais réel (MAJ-9 à
/// MAJ-12) : la console qui porte le relais propose sa version, la console
/// jointe la vérifie, la tire et la garde prête, intacte ; une version
/// proche attend que l'enseignant redémarre.
#[tokio::test(flavor = "multi_thread")]
async fn a_joined_console_receives_the_version_of_the_relay_console() {
    use surveo_console::engine::Package;
    use surveo_console::remote;
    use surveo_identity::release::{Product, ProjectKey, Release};
    use surveo_protocol::{this_platform, ConsoleInfo, FileOffer, Right, UpdateOffer, CHUNK_SIZE};
    let tmp = std::env::temp_dir().join(format!("surveo-e2e-{}", random_id()));
    let mut host = Engine::new(Store::new(tmp.join("console")), now_ms()).unwrap();
    host.create_establishment("Lycée test", "M. Durand").unwrap();
    host.create_room("B204", 6, 5).unwrap();

    // La console qui porte le relais livre une version plus récente, signée.
    let key = ProjectKey::generate();
    let data: Vec<u8> = (0..3 * CHUNK_SIZE as usize + 17).map(|i| (i % 251) as u8).collect();
    let program = tmp.join("surveo-console-99.0.0");
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(&program, &data).unwrap();
    let sha = surveo_platform::files::sha256_hex(&data);
    let signed = key.sign(&Release::new(Product::Console, &this_platform(), "99.0.0", data.len() as u64, &sha));
    let file = FileOffer { id: "maj-console-99.0.0".into(), name: "surveo-console".into(), size: data.len() as u64, sha256: sha };
    let offer = UpdateOffer { manifest: signed.manifest, sig: signed.sig, file };
    host.set_packages(vec![Package { product: Product::Console, platform: this_platform(), version: "99.0.0".into(), offer, path: program }], vec![]);

    let r = host.relay_setup().unwrap();
    let relay = Relay::start(RelayConfig { identity: r.relay, trust: r.trust, port: 0, discovery: None, revocations: None }).await.unwrap();
    let addr = format!("127.0.0.1:{}", relay.port());
    let me = ConsoleInfo { version: CONSOLE_VERSION.into(), platform: this_platform() };
    let local = relay.attach_console(&r.console, &r.name, &r.rights, &me);
    host.attach(Box::new(local.sender.clone()));
    let host = Arc::new(Mutex::new(host));
    drive(host.clone(), local.frames);

    let code = host.lock().unwrap().start_pairing(&[Right::Teacher], now_ms()).unwrap();
    let (grant, secret, via) = remote::pair(&code, "Mme Martin", Some(&addr), CONSOLE_VERSION, 47969).await.unwrap();
    let mut joined = Engine::new(Store::new(tmp.join("console-2")), now_ms()).unwrap();
    joined.join_establishment(grant, secret, "Mme Martin", &via, now_ms()).unwrap();
    joined.enable_self_update(key.verifying_key());
    let (id, trust, known) = joined.client_identity().unwrap();
    let (ws, at, protocol) = remote::connect(&id, &trust, &known, CONSOLE_VERSION, 47969).await.unwrap();
    let (link, frames) = remote::link(ws);
    joined.relay_joined(&at, Box::new(link));
    joined.relay_protocol(protocol, now_ms());
    let joined = Arc::new(Mutex::new(joined));
    drive(joined.clone(), frames);

    // Elle la reçoit, la tire et la garde prête : même protocole, elle
    // attend l'enseignant.
    let banner = || joined.lock().unwrap().view().console_update;
    until("version de la console prête", || banner().is_some_and(|b| b.can_restart)).await;
    assert_eq!(banner().unwrap().text, "Version 99.0.0 de la console prête");
    let row = || host.lock().unwrap().view().consoles.unwrap().consoles.into_iter().find(|c| c.name == "Mme Martin").unwrap();
    until("mise à jour prête vue de la console qui porte le relais", || row().update.is_some_and(|u| u.contains("prête"))).await;
    assert_eq!(row().version.as_deref(), Some(CONSOLE_VERSION));
    assert!(joined.lock().unwrap().take_install().is_none(), "rien sans l'enseignant");
    joined.lock().unwrap().restart_for_update().unwrap();
    let ready = joined.lock().unwrap().take_install().unwrap();
    assert_eq!(std::fs::read(&ready.path).unwrap(), data, "arrivée intacte");
    until("installation annoncée", || row().update.is_some_and(|u| u.contains("installation"))).await;
    let audit = host.lock().unwrap().view().audit.unwrap();
    assert!(audit.iter().any(|a| a.action == "Mise à jour de la console en 99.0.0 proposée" && a.target == "console de Mme Martin"), "{audit:?}");

    let _ = std::fs::remove_dir_all(&tmp);
}

/// Une console appairée à `host` par un code, jointe à son relais.
async fn paired_console(host: &Arc<Mutex<Engine>>, addr: &str, dir: std::path::PathBuf, name: &str, port: u16) -> Arc<Mutex<Engine>> {
    use surveo_console::remote;
    let code = host.lock().unwrap().start_pairing(&[surveo_protocol::Right::Teacher], now_ms()).unwrap();
    let (grant, secret, via) = remote::pair(&code, name, Some(addr), CONSOLE_VERSION, port).await.unwrap();
    let mut e = Engine::new(Store::new(dir), now_ms()).unwrap();
    e.join_establishment(grant, secret, name, &via, now_ms()).unwrap();
    let (me, trust, known) = e.client_identity().unwrap();
    let (ws, at, _) = remote::connect(&me, &trust, &known, CONSOLE_VERSION, port).await.unwrap();
    let (link, frames) = remote::link(ws);
    e.relay_joined(&at, Box::new(link));
    let e = Arc::new(Mutex::new(e));
    drive(e.clone(), frames);
    e
}

/// Champ où l'élève écrit, tenu par le test.
struct ScriptedField(Arc<Mutex<Option<surveo_platform::typing::Field>>>);

impl surveo_agent::vigil::FieldSource for ScriptedField {
    fn focused(&mut self) -> Option<surveo_platform::typing::Field> {
        self.0.lock().unwrap().clone()
    }
}

/// Classifieur d'essai : « détresse » quand la phrase parle de mourir.
struct WordClassifier;

impl surveo_agent::vigil::model::Classify for WordClassifier {
    fn classify(&mut self, text: &str) -> Result<Vec<f32>, String> {
        Ok(if text.contains("mourir") { vec![0.01, 0.01, 0.97, 0.01] } else { vec![0.97, 0.01, 0.01, 0.01] })
    }
}

/// Module de harcèlement et de détresse de bout en bout, à travers le
/// relais réel (SENS-2 à SENS-16) : activé par l'établissement, tiré et
/// vérifié par le poste ; pendant la séance, une phrase de détresse
/// écrite par l'élève donne une alerte à la console responsable et à la
/// console désignée, et pas à une autre ; l'examen suspend l'analyse ; la
/// désactivation efface le module du poste.
#[tokio::test(flavor = "multi_thread")]
async fn a_distress_sentence_alerts_the_designated_consoles_only() {
    use surveo_identity::release::{Module, ModuleFile, ProjectKey, MODULE_FILE};
    use surveo_platform::files::sha256_hex;
    use surveo_protocol::{AlertLevel, AlertMotive};
    let tmp = std::env::temp_dir().join(format!("surveo-e2e-{}", random_id()));

    // Module signé par une clé d'essai, que le poste reconnaît.
    let key = ProjectKey::generate();
    let mdir = tmp.join("module-vigilance");
    let model = vec![3u8; 600_000];
    let mut described = vec![];
    for (name, platform, data) in [("modele.onnx", None, &model[..]), ("libonnxruntime.so", Some("linux-x86_64"), &b"moteur"[..]), ("onnxruntime.dll", Some("windows-x86_64"), &b"moteur"[..])] {
        let d = platform.map_or(mdir.clone(), |p| mdir.join(p));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(name), data).unwrap();
        described.push(ModuleFile { name: name.into(), platform: platform.map(Into::into), size: data.len() as u64, sha256: sha256_hex(data) });
    }
    let labels = ["neutre", "toxique", "détresse", "harcèlement"].map(String::from).to_vec();
    let m = Module { v: 1, module: "vigilance".into(), version: "1".into(), labels, files: described };
    surveo_identity::save_json(&mdir.join(MODULE_FILE), &key.sign_module(&m), false).unwrap();

    let mut host = Engine::new(Store::new(tmp.join("console")), now_ms()).unwrap();
    host.create_establishment("Lycée test", "M. Durand").unwrap();
    let room = host.create_room("B204", 6, 5).unwrap();
    host.set_vigil_module(surveo_console::engine::load_module(&mdir, &key.verifying_key()));
    let r = host.relay_setup().unwrap();
    let relay = Relay::start(RelayConfig { identity: r.relay, trust: r.trust, port: 0, discovery: None, revocations: None }).await.unwrap();
    let addr = format!("127.0.0.1:{}", relay.port());
    let local = relay.attach_console(&r.console, &r.name, &r.rights, &surveo_protocol::ConsoleInfo::default());
    host.attach(Box::new(local.sender.clone()));
    let host = Arc::new(Mutex::new(host));
    drive(host.clone(), local.frames);

    // La vie scolaire est désignée ; Mme Martin ne l'est pas.
    let school = paired_console(&host, &addr, tmp.join("vie-scolaire"), "Vie scolaire", 47971).await;
    let other = paired_console(&host, &addr, tmp.join("console-3"), "Mme Martin", 47972).await;
    let school_id = school.lock().unwrap().client_identity().unwrap().0.member().to_string();

    // Un poste de la salle, avec un classifieur et un champ d'essai.
    let mut package = host.lock().unwrap().package(&room).unwrap();
    package.relays = vec![addr.clone()];
    let identity = Identity::enroll_agent(&package, &new_member_id("poste")).unwrap();
    let mut setup = AgentSetup::new(tmp.join("agent"), package, identity);
    setup.files_dir = tmp.join("eleve").join("Surveo");
    setup.discovery_port = 47973;
    setup.proxy = Arc::new(MemoryProxy::default());
    setup.update_key = key.verifying_key();
    setup.vigil_period = Duration::from_millis(100);
    let field = Arc::new(Mutex::new(None));
    let (f, loads) = (field.clone(), Arc::new(AtomicUsize::new(0)));
    let l = loads.clone();
    setup.vigil_engine = Some(Arc::new(move |i: &surveo_agent::vigil::module::Installed| {
        assert_eq!(std::fs::read(i.path("libonnxruntime.so")).unwrap(), b"moteur", "le moteur de ce système");
        l.fetch_add(1, Ordering::Relaxed);
        Ok((Box::new(WordClassifier) as Box<dyn surveo_agent::vigil::model::Classify>, Box::new(ScriptedField(f.clone())) as Box<dyn surveo_agent::vigil::FieldSource>))
    }));
    let ui = Arc::new(RecordingUi::default());
    let (_student, run) = core::prepare(setup, ui.clone()).unwrap();
    tokio::spawn(run);
    let card = || host.lock().unwrap().view().vigil.unwrap();
    until("poste connecté", || card().online == 1).await;
    assert_eq!(card().ready, 0, "désactivé par défaut (SENS-2)");

    // Activé : le poste tire le module et le dit prêt (SENS-13).
    host.lock().unwrap().set_etab_vigil(true, &[school_id]).unwrap();
    until("module prêt sur le poste", || card().ready == 1).await;
    assert!(tmp.join("agent/vigilance/1/modele.onnx").exists());

    // Séance : l'analyse a lieu, l'élève en est informé (SENS-16).
    host.lock().unwrap().open_session(now_ms() + DEFAULT_DURATION_MS, now_ms()).unwrap();
    let line = || ui.restrictions.lock().unwrap().items.iter().any(|i| i == surveo_agent::restrict::VIGIL_LINE);
    until("indicateur de l'analyse", line).await;
    assert_eq!(ui.vigil_notice.lock().unwrap().as_slice(), [Some("M. Durand".to_string())]);

    // L'élève écrit un message de détresse et l'envoie (SENS-9).
    let write = |t: &str| *field.lock().unwrap() = Some(surveo_platform::typing::Field { key: "messagerie".into(), text: t.into() });
    write("");
    tokio::time::sleep(Duration::from_millis(300)).await;
    write("je veux mourir");
    tokio::time::sleep(Duration::from_millis(300)).await;
    write("");
    let alerts = |e: &Arc<Mutex<Engine>>| e.lock().unwrap().view().vigil_alerts;
    until("alerte à la console responsable", || alerts(&host).len() == 1).await;
    until("alerte à la console désignée", || alerts(&school).len() == 1).await;
    let (a, b) = (alerts(&host).remove(0), alerts(&school).remove(0));
    assert_eq!((a.level, a.motive, a.station.as_str(), a.teacher), (AlertLevel::Concerning, AlertMotive::Distress, "Poste 01", None));
    assert_eq!((b.room.as_str(), b.teacher.as_deref()), ("B204", Some("M. Durand")));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(alerts(&other).is_empty(), "une console non désignée ne reçoit rien (SENS-14)");
    // Une phrase ordinaire ne donne rien.
    write("Je ne trouve pas le fichier.");
    tokio::time::sleep(Duration::from_millis(300)).await;
    write("");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(alerts(&host).len(), 1);

    // Examen : aucune analyse (IA-4), le modèle est déchargé.
    host.lock().unwrap().set_exam(Some((now_ms() + 600_000, vec![])), now_ms()).unwrap();
    until("analyse suspendue pendant l'examen", || !line()).await;
    write("je vais mourir");
    tokio::time::sleep(Duration::from_millis(300)).await;
    write("");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(alerts(&host).len(), 1);
    host.lock().unwrap().set_exam(None, now_ms()).unwrap();
    until("analyse reprise après l'examen", line).await;
    assert_eq!(loads.load(Ordering::Relaxed), 2);

    // Désactivé : l'analyse cesse, le module est effacé du poste (SENS-2).
    host.lock().unwrap().set_etab_vigil(false, &[]).unwrap();
    until("module effacé du poste", || !tmp.join("agent/vigilance").exists()).await;
    until("analyse arrêtée", || !line()).await;
    until("carte à jour", || card().ready == 0).await;
    let audit = host.lock().unwrap().view().audit.unwrap();
    assert!(audit.iter().any(|a| a.action == "Détection de harcèlement et de détresse activée" && a.target == "Console responsable de la séance, Vie scolaire"), "{audit:?}");

    let _ = std::fs::remove_dir_all(&tmp);
}
