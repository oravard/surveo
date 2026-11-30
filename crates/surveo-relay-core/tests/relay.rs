//! Relais réel sur l'interface locale, postes connectés par TLS et console
//! embarquée.

use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use surveo_identity::pairing::{new_key, Exchange, PairGrant, PairRequest};
use surveo_identity::{Establishment, Identity, IdentityFile, Role};
use surveo_net::{handshake, ClientWs, Refused, WsMessage};
use surveo_protocol::*;
use surveo_relay_core::{Frame, LocalConsole, Relay, RelayConfig};

fn info(label: &str) -> AgentInfo {
    AgentInfo { label: label.into(), os: "test".into(), version: "0".into(), kind: PosteKind::Salle, mode: DeployMode::SansAdmin, platform: this_platform() }
}

/// Prochain message du relais à la console, hors liste des consoles
/// connectées.
async fn next_text(c: &mut LocalConsole) -> ToConsole {
    loop {
        match next_any(c).await {
            ToConsole::Consoles { .. } => continue,
            m => return m,
        }
    }
}

async fn next_any(c: &mut LocalConsole) -> ToConsole {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), c.frames.recv()).await.expect("message attendu").unwrap() {
            Frame::Text(t) => return serde_json::from_str(&t).unwrap(),
            Frame::Binary(_) => continue,
        }
    }
}

async fn next_command(ws: &mut ClientWs) -> ToAgent {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), ws.next()).await.unwrap().unwrap().unwrap() {
            WsMessage::Text(t) => return serde_json::from_str(t.as_str()).unwrap(),
            _ => continue,
        }
    }
}

#[tokio::test]
async fn routes_between_members_of_one_establishment() {
    let etab = Establishment::create("Lycée test");
    let trust = etab.trust();
    let relay = Relay::start(RelayConfig { identity: etab.issue("relais", Role::Relay), trust: trust.clone(), port: 0, discovery: None, revocations: None })
        .await
        .unwrap();
    let addr = format!("127.0.0.1:{}", relay.port());
    let mut console = relay.attach_console("console-1", "M. Durand", &[Right::Teacher], &surveo_protocol::ConsoleInfo::default());
    assert_eq!(next_text(&mut console).await, ToConsole::Roster { agents: vec![] });

    // Un poste de la salle B204 se connecte : la salle vient de son certificat.
    let package = etab.package(&"b204".into(), "B204", PosteKind::Salle, vec![]);
    let agent = Identity::enroll_agent(&package, "poste-1").unwrap();
    let (mut ws, relay_peer) = handshake::connect(&addr, &agent, &trust, Some(&info("PC-01"))).await.unwrap();
    assert_eq!(relay_peer.role, Role::Relay);
    match next_text(&mut console).await {
        ToConsole::Online { agent } => assert_eq!((agent.member.as_str(), agent.room.as_deref()), ("poste-1", Some("b204"))),
        other => panic!("{other:?}"),
    }

    // Commande adressée à la salle, puis acquittement remonté à la console.
    let cmd = Command::Identify { number: "07".into(), seconds: 5 };
    console.sender.send(&FromConsole::Send { id: 9, to: Target::Room("b204".into()), cmd: cmd.clone() });
    // La commande porte les rôles de la console émettrice (CONF-3).
    assert_eq!(next_command(&mut ws).await, ToAgent::Command { from: "console-1".into(), rights: vec![Right::Teacher], id: 9, cmd });
    let ack = AgentMsg::Ack { id: 9, ok: true, detail: None };
    ws.send(WsMessage::Text(serde_json::to_string(&ack).unwrap().into())).await.unwrap();
    assert_eq!(next_text(&mut console).await, ToConsole::FromAgent { from: "poste-1".into(), msg: ack.clone() });

    // Une commande pour une autre salle n'arrive pas.
    console.sender.send(&FromConsole::Send { id: 10, to: Target::Room("c102".into()), cmd: Command::Screens { on: true } });
    console.sender.send(&FromConsole::Send { id: 11, to: Target::All, cmd: Command::Screens { on: false } });
    match next_command(&mut ws).await {
        ToAgent::Command { id, .. } => assert_eq!(id, 11),
    }

    // Miniatures : la console reçoit la dernière, préfixée par le poste.
    for i in 0..5u8 {
        ws.send(WsMessage::Binary(encode_agent_frame(BinKind::Thumbnail, &[i]).into())).await.unwrap();
    }
    let mut last = None;
    while last != Some(4) {
        match tokio::time::timeout(Duration::from_secs(5), console.frames.recv()).await.unwrap().unwrap() {
            Frame::Binary(b) => {
                let (kind, member, payload) = decode_console_frame(&b).unwrap();
                assert_eq!((kind, member), (BinKind::Thumbnail, "poste-1"));
                last = Some(payload[0]);
            }
            Frame::Text(t) => panic!("inattendu : {t}"),
        }
    }

    // Morceaux de fichier : tous remis, dans l'ordre, dans les deux sens,
    // contrairement aux miniatures.
    for i in 0..20u64 {
        let c = encode_chunk("rendu-1", i, &[i as u8]);
        ws.send(WsMessage::Binary(encode_agent_frame(BinKind::Chunk, &c).into())).await.unwrap();
    }
    for i in 0..20u64 {
        match tokio::time::timeout(Duration::from_secs(5), console.frames.recv()).await.unwrap().unwrap() {
            Frame::Binary(b) => {
                let (kind, member, payload) = decode_console_frame(&b).unwrap();
                assert_eq!((kind, member), (BinKind::Chunk, "poste-1"));
                assert_eq!(decode_chunk(payload), Some(("rendu-1", i, &[i as u8][..])));
            }
            Frame::Text(t) => panic!("inattendu : {t}"),
        }
    }
    for i in 0..20u64 {
        console.sender.send_binary(&encode_console_frame(BinKind::Chunk, "poste-1", &encode_chunk("tp-1", i, b"x")));
    }
    // Une console ne fait pas passer de miniature vers un poste.
    console.sender.send_binary(&encode_console_frame(BinKind::Thumbnail, "poste-1", b"jpeg"));
    for i in 0..20u64 {
        match tokio::time::timeout(Duration::from_secs(5), ws.next()).await.unwrap().unwrap().unwrap() {
            WsMessage::Binary(b) => {
                let (kind, payload) = decode_agent_frame(&b).unwrap();
                assert_eq!(kind, BinKind::Chunk);
                assert_eq!(decode_chunk(payload), Some(("tp-1", i, &b"x"[..])));
            }
            other => panic!("inattendu : {other:?}"),
        }
    }

    // Le poste se reconnecte : l'ancienne connexion est remplacée, sans
    // annonce de départ.
    let (mut ws2, _) = handshake::connect(&addr, &agent, &trust, Some(&info("PC-01"))).await.unwrap();
    assert!(matches!(next_text(&mut console).await, ToConsole::Online { .. }));
    drop(ws);
    ws2.send(WsMessage::Text(serde_json::to_string(&ack).unwrap().into())).await.unwrap();
    assert!(matches!(next_text(&mut console).await, ToConsole::FromAgent { .. }));
    assert_eq!(relay.agent_count(), 1);
    ws2.close(None).await.unwrap();
    assert_eq!(next_text(&mut console).await, ToConsole::Offline { member: "poste-1".into() });
}

#[tokio::test]
async fn refuses_a_member_of_another_establishment() {
    let etab = Establishment::create("A");
    let other = Establishment::create("B");
    let relay = Relay::start(RelayConfig { identity: etab.issue("relais", Role::Relay), trust: etab.trust(), port: 0, discovery: None, revocations: None })
        .await
        .unwrap();
    let addr = format!("127.0.0.1:{}", relay.port());
    let mut console = relay.attach_console("console-1", "M. Durand", &[Right::Teacher], &surveo_protocol::ConsoleInfo::default());
    let _ = next_text(&mut console).await;

    // Poste d'un autre établissement : il ne reconnaît pas le relais.
    let package = other.package(&"x".into(), "X", PosteKind::Salle, vec![]);
    let intrus = Identity::enroll_agent(&package, "intrus").unwrap();
    let e = handshake::connect(&addr, &intrus, &other.trust(), Some(&info("X"))).await.unwrap_err();
    assert!(e.downcast_ref::<Refused>().is_some(), "{e:#}");

    // Même poste qui ferait confiance au relais : le relais le refuse et le signale.
    let e = handshake::connect(&addr, &intrus, &etab.trust(), Some(&info("X"))).await.unwrap_err();
    assert!(e.to_string().contains("autre établissement"), "{e:#}");
    match next_text(&mut console).await {
        ToConsole::Refused { reason, .. } => assert!(reason.contains("autre établissement"), "{reason}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(relay.agent_count(), 0);
}

/// Un poste trop ancien pour être mis à jour, ou plus récent que la
/// console, est refusé avec un motif qui dit quoi installer (MAJ-6).
#[tokio::test]
async fn refuses_stations_of_another_protocol_with_what_to_install() {
    let etab = Establishment::create("A");
    let trust = etab.trust();
    let relay = Relay::start(RelayConfig { identity: etab.issue("relais", Role::Relay), trust: trust.clone(), port: 0, discovery: None, revocations: None })
        .await
        .unwrap();
    let addr = format!("127.0.0.1:{}", relay.port());
    let mut console = relay.attach_console("console-1", "M. Durand", &Right::ALL, &surveo_protocol::ConsoleInfo::default());
    let _ = next_text(&mut console).await;
    let package = etab.package(&"b204".into(), "B204", PosteKind::Salle, vec![]);
    let agent = Identity::enroll_agent(&package, "poste-1").unwrap();

    let e = handshake::connect_as(&addr, &agent, &trust, Some(&info("PC-01")), MIN_UPDATABLE_PROTOCOL - 1).await.unwrap_err();
    assert!(e.to_string().contains("installer sur ce poste la même version"), "{e:#}");
    let e = handshake::connect_as(&addr, &agent, &trust, Some(&info("PC-01")), PROTOCOL_VERSION + 1).await.unwrap_err();
    assert!(e.to_string().contains("installer la même version sur la console"), "{e:#}");
    for _ in 0..2 {
        assert!(matches!(next_text(&mut console).await, ToConsole::Refused { .. }));
    }
    assert_eq!(relay.agent_count(), 0);
}

/// Prochaine trame binaire reçue par un poste.
async fn next_binary(ws: &mut ClientWs) -> Vec<u8> {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("trame attendue").unwrap().unwrap() {
            WsMessage::Binary(b) => return b.to_vec(),
            _ => continue,
        }
    }
}

#[tokio::test]
async fn cast_frames_fan_out_and_keep_only_the_latest() {
    let etab = Establishment::create("Lycée test");
    let trust = etab.trust();
    let relay = Relay::start(RelayConfig { identity: etab.issue("relais", Role::Relay), trust: trust.clone(), port: 0, discovery: None, revocations: None })
        .await
        .unwrap();
    let addr = format!("127.0.0.1:{}", relay.port());
    let mut console = relay.attach_console("console-1", "M. Durand", &[Right::Teacher], &surveo_protocol::ConsoleInfo::default());
    let _ = next_text(&mut console).await;
    let package = etab.package(&"b204".into(), "B204", PosteKind::Salle, vec![]);
    let mut ws = vec![];
    for m in ["poste-1", "poste-2", "poste-3"] {
        let id = Identity::enroll_agent(&package, m).unwrap();
        let (w, _) = handshake::connect(&addr, &id, &trust, Some(&info(m))).await.unwrap();
        assert!(matches!(next_text(&mut console).await, ToConsole::Online { .. }));
        ws.push(w);
    }

    // Une seule trame de la console, remise aux deux postes visés.
    let frame = encode_fanout_frame(BinKind::Cast, &["poste-1", "poste-2"], &encode_cast("c1", b"image-0"));
    console.sender.send_binary(&frame);
    for w in &mut ws[..2] {
        let b = next_binary(w).await;
        assert_eq!(decode_agent_frame(&b), Some((BinKind::Cast, &encode_cast("c1", b"image-0")[..])));
    }
    // Le poste 3 n'était pas visé : un message de contrôle passe avant
    // toute image.
    console.sender.send(&FromConsole::Send { id: 1, to: Target::Members(vec!["poste-3".into()]), cmd: Command::Screens { on: false } });
    assert!(matches!(tokio::time::timeout(Duration::from_secs(5), ws[2].next()).await.unwrap().unwrap().unwrap(), WsMessage::Text(_)));

    // Un poste lent ne reçoit que la plus récente des images en attente.
    for i in 1..=50u8 {
        console.sender.send_binary(&encode_fanout_frame(BinKind::Cast, &["poste-1"], &encode_cast("c1", &[i; 200_000])));
    }
    let mut last = 0;
    let mut received = 0;
    while last != 50 {
        let b = next_binary(&mut ws[0]).await;
        let (_, payload) = decode_agent_frame(&b).unwrap();
        last = decode_cast(payload).unwrap().1[0];
        received += 1;
    }
    assert!(received < 50, "toutes les images ont été remises : {received}");

    // L'écran d'un poste diffusé monte vers la console (DIFF-3).
    ws[2].send(WsMessage::Binary(encode_agent_frame(BinKind::Cast, &encode_cast("c2", b"ecran")).into())).await.unwrap();
    loop {
        match tokio::time::timeout(Duration::from_secs(5), console.frames.recv()).await.unwrap().unwrap() {
            Frame::Binary(b) => {
                assert_eq!(decode_console_frame(&b), Some((BinKind::Cast, "poste-3", &encode_cast("c2", b"ecran")[..])));
                break;
            }
            Frame::Text(_) => continue,
        }
    }
}

#[tokio::test]
async fn a_station_never_reaches_another_station() {
    // Aucun canal de poste à poste (CHAT-2) : ce qu'un poste écrit ne va
    // qu'aux consoles.
    let etab = Establishment::create("Lycée test");
    let trust = etab.trust();
    let relay = Relay::start(RelayConfig { identity: etab.issue("relais", Role::Relay), trust: trust.clone(), port: 0, discovery: None, revocations: None })
        .await
        .unwrap();
    let addr = format!("127.0.0.1:{}", relay.port());
    let mut console = relay.attach_console("console-1", "M. Durand", &[Right::Teacher], &surveo_protocol::ConsoleInfo::default());
    let _ = next_text(&mut console).await;
    let package = etab.package(&"b204".into(), "B204", PosteKind::Salle, vec![]);
    let a = Identity::enroll_agent(&package, "poste-1").unwrap();
    let b = Identity::enroll_agent(&package, "poste-2").unwrap();
    let (mut wa, _) = handshake::connect(&addr, &a, &trust, Some(&info("A"))).await.unwrap();
    let (mut wb, _) = handshake::connect(&addr, &b, &trust, Some(&info("B"))).await.unwrap();
    let _ = next_text(&mut console).await;
    let _ = next_text(&mut console).await;
    let say = AgentMsg::Say { session: "s".into(), id: "l1".into(), text: "salut poste-2".into() };
    wa.send(WsMessage::Text(serde_json::to_string(&say).unwrap().into())).await.unwrap();
    // Une commande déguisée, envoyée par un poste, n'est pas routée.
    let fake = FromConsole::Send { id: 1, to: Target::All, cmd: Command::Identify { number: "99".into(), seconds: 5 } };
    wa.send(WsMessage::Text(serde_json::to_string(&fake).unwrap().into())).await.unwrap();
    wa.send(WsMessage::Binary(encode_fanout_frame(BinKind::Cast, &["poste-2"], &encode_cast("c", b"x")).into())).await.unwrap();
    assert_eq!(next_text(&mut console).await, ToConsole::FromAgent { from: "poste-1".into(), msg: say });
    let got = tokio::time::timeout(Duration::from_millis(800), async {
        loop {
            match wb.next().await {
                Some(Ok(WsMessage::Text(_))) | Some(Ok(WsMessage::Binary(_))) => return true,
                Some(Ok(_)) => continue,
                _ => return false,
            }
        }
    })
    .await;
    assert!(got.is_err(), "le poste 2 a reçu quelque chose du poste 1");
}

/// Mesure de la diffusion d'écran (IMPL.md, « Dimensionnement », 4.1) :
/// une console embarquée envoie 4 images/s de 200 Ko vers 30 postes
/// réels en TLS, pendant 10 s. Lancer avec
/// `cargo test --release -p surveo-relay-core --test relay -- --ignored --nocapture`.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn measure_cast_to_30_stations() {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;
    use std::time::Instant;
    const STATIONS: usize = 30;
    const FRAME: usize = 200_000;
    const FPS: u64 = 4;
    const SECONDS: u64 = 10;
    let etab = Establishment::create("Lycée test");
    let trust = etab.trust();
    let relay = Relay::start(RelayConfig { identity: etab.issue("relais", Role::Relay), trust: trust.clone(), port: 0, discovery: None, revocations: None })
        .await
        .unwrap();
    let addr = format!("127.0.0.1:{}", relay.port());
    let console = relay.attach_console("console-1", "M. Durand", &[Right::Teacher], &surveo_protocol::ConsoleInfo::default());
    let package = etab.package(&"b204".into(), "B204", PosteKind::Salle, vec![]);
    let t0 = Instant::now();
    let received = Arc::new(AtomicU64::new(0));
    let latency_us = Arc::new(AtomicU64::new(0));
    let mut members = vec![];
    for i in 0..STATIONS {
        let m = format!("poste-{i:02}");
        let id = Identity::enroll_agent(&package, &m).unwrap();
        let (mut ws, _) = handshake::connect(&addr, &id, &trust, Some(&info(&m))).await.unwrap();
        let (received, latency_us) = (received.clone(), latency_us.clone());
        tokio::spawn(async move {
            while let Some(Ok(msg)) = ws.next().await {
                if let WsMessage::Binary(b) = msg {
                    let (_, payload) = decode_agent_frame(&b).unwrap();
                    let (_, jpeg) = decode_cast(payload).unwrap();
                    let sent = u64::from_be_bytes(jpeg[..8].try_into().unwrap());
                    latency_us.fetch_add(t0.elapsed().as_micros() as u64 - sent, Ordering::Relaxed);
                    received.fetch_add(1, Ordering::Relaxed);
                }
            }
        });
        members.push(m);
    }
    while relay.agent_count() < STATIONS {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let refs: Vec<&str> = members.iter().map(String::as_str).collect();
    let cpu = || {
        let s = std::fs::read_to_string("/proc/self/stat").unwrap();
        let f: Vec<&str> = s.rsplit(')').next().unwrap().split_whitespace().collect();
        (f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap()) as f64 / 100.0
    };
    let (c0, w0) = (cpu(), Instant::now());
    let mut tick = tokio::time::interval(Duration::from_millis(1000 / FPS));
    let mut image = vec![0u8; FRAME];
    for n in 0..FPS * SECONDS {
        tick.tick().await;
        image[..8].copy_from_slice(&(t0.elapsed().as_micros() as u64).to_be_bytes());
        image[8] = n as u8;
        console.sender.send_binary(&encode_fanout_frame(BinKind::Cast, &refs, &encode_cast("c1", &image)));
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (cpu_s, wall) = (cpu() - c0, w0.elapsed().as_secs_f64());
    let got = received.load(Ordering::Relaxed);
    let expected = FPS * SECONDS * STATIONS as u64;
    println!("diffusion : {STATIONS} postes, {FPS} images/s de {} Ko, {SECONDS} s", FRAME / 1000);
    println!("  images remises : {got}/{expected} ({:.1} images/s par poste)", got as f64 / STATIONS as f64 / SECONDS as f64);
    println!("  débit sortant du relais : {:.1} Mo/s ({:.0} Mbit/s)", got as f64 * FRAME as f64 / wall / 1e6, got as f64 * FRAME as f64 * 8.0 / wall / 1e6);
    println!("  latence moyenne : {:.1} ms", latency_us.load(Ordering::Relaxed) as f64 / got.max(1) as f64 / 1000.0);
    println!("  processeur (relais et 30 postes simulés, même processus) : {:.0} % d'un cœur", cpu_s / wall * 100.0);
    assert!(got >= expected * 9 / 10, "images perdues : {got}/{expected}");
}

/// Console qui appaire, telle que le moteur de la console la mène :
/// répond à chaque étape reçue du relais, avec ce code et ces rôles.
async fn answer_pairing(console: &mut LocalConsole, etab: &Establishment, code: &str, rights: &[Right]) -> Result<(), String> {
    let ToConsole::Pair { conn, step: PairStep::Start { spake } } = next_text(console).await else { panic!("début d'appairage attendu") };
    let (exchange, mine) = Exchange::start(code).unwrap();
    let sealer = exchange.finish(&spake).unwrap();
    console.sender.send(&FromConsole::Pair { conn, step: PairStep::Reply { spake: mine } });
    let ToConsole::Pair { conn, step: PairStep::Request { sealed } } = next_text(console).await else { panic!("demande attendue") };
    let step = match sealer.open_request(&sealed) {
        Ok(req) => {
            let credential = etab.certify_console("console-2", &req.name, rights, &req.pubkey).unwrap();
            let grant = PairGrant { etab: etab.public.clone(), credential, establishment: None, relays: vec![], extra: serde_json::Value::Null };
            PairStep::Grant { sealed: sealer.seal_grant(&grant) }
        }
        Err(e) => PairStep::Failed { reason: e.to_string() },
    };
    let failed = matches!(step, PairStep::Failed { .. });
    console.sender.send(&FromConsole::Pair { conn, step });
    if failed { Err("refusé".into()) } else { Ok(()) }
}

/// Une nouvelle console rejoint l'établissement par un code, à travers le
/// relais réel, puis se connecte comme les autres consoles ; retirée,
/// elle est déconnectée et refusée (PAIR-1 à PAIR-5, PAIR-11).
#[tokio::test]
async fn a_console_pairs_through_the_relay_then_is_revoked() {
    let etab = Establishment::create("Lycée test");
    let trust = etab.trust();
    let relay = Relay::start(RelayConfig { identity: etab.issue("relais", Role::Relay), trust: trust.clone(), port: 0, discovery: None, revocations: None })
        .await
        .unwrap();
    let addr = format!("127.0.0.1:{}", relay.port());
    let mut host = relay.attach_console("console-1", "M. Durand", &Right::ALL, &surveo_protocol::ConsoleInfo::default());
    let _ = next_text(&mut host).await;
    let (secret, pubkey) = new_key();
    let request = PairRequest { pubkey, name: "Mme Martin".into(), version: "0.6.0".into() };

    // Sans appairage ouvert, le relais refuse.
    let Err(e) = handshake::pair(&addr, "K7QM-4TZP", &request).await else { panic!("appairage sans code ouvert") };
    assert!(e.to_string().contains("aucun appairage en cours"), "{e:#}");
    let _ = next_text(&mut host).await; // refus signalé

    host.sender.send(&FromConsole::PairWindow { open: true });
    // Mauvais code : la console qui appaire le voit, la nouvelle est refusée.
    let (tried, answered) = tokio::join!(handshake::pair(&addr, "K7QM-4TZQ", &request), answer_pairing(&mut host, &etab, "K7QM-4TZP", &[Right::Teacher]));
    assert!(answered.is_err());
    let Err(e) = tried else { panic!("mauvais code accepté") };
    assert!(e.to_string().contains("code d'appairage incorrect"), "{e:#}");

    let (got, answered) = tokio::join!(handshake::pair(&addr, "k7qm 4tzp", &request), answer_pairing(&mut host, &etab, "K7QM-4TZP", &[Right::Teacher]));
    answered.unwrap();
    let Ok(grant) = got else { panic!("appairage refusé") };
    host.sender.send(&FromConsole::PairWindow { open: false });
    let me = Identity::from_file(&IdentityFile { credential: grant.credential, secret }).unwrap();

    // La nouvelle console se connecte : les consoles le voient, avec son nom.
    let (ws, _) = handshake::connect(&addr, &me, &trust, None).await.unwrap();
    loop {
        if let ToConsole::Consoles { consoles } = next_any(&mut host).await {
            if consoles.len() == 2 {
                assert_eq!((consoles[1].name.as_str(), consoles[1].rights.clone()), ("Mme Martin", vec![Right::Teacher]));
                break;
            }
        }
    }

    // Retrait : la liste signée déconnecte la console, puis la refuse.
    let revoked = etab.revoke(None, "console-2");
    host.sender.send(&FromConsole::Revoke { revocations: serde_json::to_string(&revoked).unwrap() });
    let mut ws = ws;
    let closed = tokio::time::timeout(Duration::from_secs(5), async { while let Some(Ok(m)) = ws.next().await { if m.is_close() { break } } }).await;
    assert!(closed.is_ok(), "la console retirée est déconnectée");
    loop {
        if let ToConsole::Revoked { revocations } = next_any(&mut host).await {
            assert_eq!(serde_json::from_str::<surveo_identity::Revocations>(&revocations).unwrap(), revoked);
            break;
        }
    }
    let e = handshake::connect(&addr, &me, &trust, None).await.unwrap_err();
    assert!(e.to_string().contains("console retirée de l'établissement"), "{e:#}");
    // Une liste plus ancienne, ou d'un autre établissement, ne change rien.
    let forged = Establishment::create("B").revoke(None, "console-1");
    host.sender.send(&FromConsole::Revoke { revocations: serde_json::to_string(&forged).unwrap() });
    let (ws, _) = handshake::connect(&addr, &etab.issue_console("console-3", "M. Petit", &[Right::Teacher]), &trust, None).await.unwrap();
    drop(ws);
}

/// Une console qui arrive après un poste reçoit son dernier état, sans
/// attendre qu'il change (RELAIS-7).
#[tokio::test]
async fn a_late_console_gets_the_last_status_of_each_station() {
    let etab = Establishment::create("Lycée test");
    let trust = etab.trust();
    let relay = Relay::start(RelayConfig { identity: etab.issue("relais", Role::Relay), trust: trust.clone(), port: 0, discovery: None, revocations: None })
        .await
        .unwrap();
    let addr = format!("127.0.0.1:{}", relay.port());
    let mut first = relay.attach_console("console-1", "M. Durand", &[Right::Teacher], &surveo_protocol::ConsoleInfo::default());
    let _ = next_text(&mut first).await;
    let package = etab.package(&"b204".into(), "B204", PosteKind::Salle, vec![]);
    let agent = Identity::enroll_agent(&package, "poste-1").unwrap();
    let (mut ws, _) = handshake::connect(&addr, &agent, &trust, Some(&info("PC-01"))).await.unwrap();
    let status = AgentMsg::Status { session: Some("s1".into()), screen: ScreenState::Off, web: WebState::Off, tp: None, files: vec![], help: None, share: ShareState::Off, game: None, vigil: None };
    ws.send(WsMessage::Text(serde_json::to_string(&status).unwrap().into())).await.unwrap();
    let _ = next_text(&mut first).await; // arrivée du poste
    assert_eq!(next_text(&mut first).await, ToConsole::FromAgent { from: "poste-1".into(), msg: status.clone() });

    let mut late = relay.attach_console("console-2", "Mme Martin", &[Right::Teacher], &surveo_protocol::ConsoleInfo::default());
    assert!(matches!(next_text(&mut late).await, ToConsole::Roster { agents } if agents.len() == 1));
    assert_eq!(next_text(&mut late).await, ToConsole::FromAgent { from: "poste-1".into(), msg: status });
}

/// Prochain message de contrôle du relais à une console jointe, hors liste
/// des consoles connectées.
async fn next_remote(ws: &mut ClientWs) -> ToConsole {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("message attendu").unwrap().unwrap() {
            WsMessage::Text(t) => match serde_json::from_str(t.as_str()).unwrap() {
                ToConsole::Consoles { .. } => continue,
                m => return m,
            },
            _ => continue,
        }
    }
}

/// Configuration de l'établissement (IMPL.md, 7.6) : la plus récente est
/// remise à chaque console qui arrive ; une demande de modification va à
/// la console qui embarque le relais, et sa réponse revient à la
/// demandeuse.
#[tokio::test]
async fn the_configuration_reaches_every_console_and_edits_reach_its_holder() {
    let etab = Establishment::create("Lycée test");
    let trust = etab.trust();
    let relay = Relay::start(RelayConfig { identity: etab.issue("relais", Role::Relay), trust: trust.clone(), port: 0, discovery: None, revocations: None })
        .await
        .unwrap();
    let addr = format!("127.0.0.1:{}", relay.port());
    let mut host = relay.attach_console("console-1", "M. Durand", &Right::ALL, &surveo_protocol::ConsoleInfo::default());
    let _ = next_text(&mut host).await;
    let v2 = etab.sign_config(2, r#"{"rooms":[]}"#.into());
    host.sender.send(&FromConsole::Config { config: serde_json::to_string(&v2).unwrap() });
    // Une configuration plus ancienne, ou d'un autre établissement, est écartée.
    host.sender.send(&FromConsole::Config { config: serde_json::to_string(&etab.sign_config(1, "{}".into())).unwrap() });
    let forged = Establishment::create("B").sign_config(9, "{}".into());
    host.sender.send(&FromConsole::Config { config: serde_json::to_string(&forged).unwrap() });
    assert!(matches!(next_text(&mut host).await, ToConsole::Config { config } if serde_json::from_str::<surveo_identity::SignedConfig>(&config).unwrap() == v2));

    let teacher = etab.issue_console("console-2", "Mme Martin", &[Right::Teacher]);
    let (mut ws, _) = handshake::connect(&addr, &teacher, &trust, None).await.unwrap();
    assert!(matches!(next_remote(&mut ws).await, ToConsole::Roster { .. }));
    assert!(matches!(next_remote(&mut ws).await, ToConsole::Config { config } if serde_json::from_str::<surveo_identity::SignedConfig>(&config).unwrap() == v2));

    // La demande arrive à la console qui porte le relais, avec le nom et les
    // rôles du certificat de la demandeuse ; la réponse lui revient.
    let edit = ConfigEdit::Place { room: "b204".into(), member: "poste-1".into(), col: 0, row: 0 };
    ws.send(WsMessage::Text(serde_json::to_string(&FromConsole::Edit { id: 5, edit: edit.clone() }).unwrap().into())).await.unwrap();
    assert_eq!(next_text(&mut host).await, ToConsole::Edit { from: "console-2".into(), name: "Mme Martin".into(), rights: vec![Right::Teacher], id: 5, edit });
    host.sender.send(&FromConsole::Edited { to: "console-2".into(), id: 5, error: Some("Poste inconnu dans cette salle.".into()) });
    assert_eq!(next_remote(&mut ws).await, ToConsole::Edited { id: 5, error: Some("Poste inconnu dans cette salle.".into()) });

    // Seule la console qui porte le relais répond aux demandes.
    ws.send(WsMessage::Text(serde_json::to_string(&FromConsole::Edited { to: "console-1".into(), id: 1, error: None }).unwrap().into())).await.unwrap();
    let v3 = etab.sign_config(3, "{}".into());
    host.sender.send(&FromConsole::Config { config: serde_json::to_string(&v3).unwrap() });
    assert!(matches!(next_text(&mut host).await, ToConsole::Config { .. }), "aucune réponse usurpée avant la configuration");
    assert!(matches!(next_remote(&mut ws).await, ToConsole::Config { config } if config.contains("\"serial\":3")));
}

/// Mise à jour des consoles (IMPL.md, 7.7) : la console qui porte le
/// relais propose sa version à une console jointe et lui en sert les
/// morceaux ; une autre console ne le peut pas ; une console trop ancienne
/// ou plus récente est refusée avec le remède (MAJ-10).
#[tokio::test]
async fn the_relay_console_updates_joined_consoles() {
    let etab = Establishment::create("Lycée test");
    let trust = etab.trust();
    let relay = Relay::start(RelayConfig { identity: etab.issue("relais", Role::Relay), trust: trust.clone(), port: 0, discovery: None, revocations: None })
        .await
        .unwrap();
    let addr = format!("127.0.0.1:{}", relay.port());
    let me = ConsoleInfo { version: "0.10.1".into(), platform: this_platform() };
    let mut host = relay.attach_console("console-1", "M. Durand", &Right::ALL, &me);
    let _ = next_text(&mut host).await;

    // La console jointe dit sa version, que voit la console qui porte le relais.
    let teacher = etab.issue_console("console-2", "Mme Martin", &[Right::Teacher]);
    let old = ConsoleInfo { version: "0.10.0".into(), platform: this_platform() };
    let (mut ws, _, v) = handshake::connect_console(&addr, &teacher, &trust, &old).await.unwrap();
    assert_eq!(v, PROTOCOL_VERSION);
    assert!(matches!(next_remote(&mut ws).await, ToConsole::Roster { .. }));
    loop {
        if let ToConsole::Consoles { consoles } = next_any(&mut host).await {
            if let Some(c) = consoles.iter().find(|c| c.member == "console-2") {
                assert_eq!((c.version.as_str(), c.platform.clone(), c.protocol), ("0.10.0", this_platform(), PROTOCOL_VERSION));
                break;
            }
        }
    }

    // Proposition, demande d'un morceau, morceau servi.
    let file = FileOffer { id: "maj-c".into(), name: "surveo-console".into(), size: 4, sha256: "x".into() };
    let offer = ConsoleUpdate::Offer { update: UpdateOffer { manifest: "{}".into(), sig: "s".into(), file } };
    host.sender.send(&FromConsole::Update { to: Some("console-2".into()), msg: offer.clone() });
    assert_eq!(next_remote(&mut ws).await, ToConsole::Update { from: "console-1".into(), msg: offer.clone() });
    let fetch = ConsoleUpdate::Fetch { file: "maj-c".into(), offset: 0, len: 4 };
    ws.send(WsMessage::Text(serde_json::to_string(&FromConsole::Update { to: None, msg: fetch.clone() }).unwrap().into())).await.unwrap();
    assert_eq!(next_text(&mut host).await, ToConsole::Update { from: "console-2".into(), msg: fetch });
    host.sender.send_binary(&encode_console_frame(BinKind::Chunk, "console-2", &encode_chunk("maj-c", 0, b"prog")));
    let frame = loop {
        match tokio::time::timeout(Duration::from_secs(5), ws.next()).await.unwrap().unwrap().unwrap() {
            WsMessage::Binary(b) => break b,
            _ => continue,
        }
    };
    let (kind, from, payload) = decode_console_frame(&frame).unwrap();
    assert_eq!((kind, from, decode_chunk(payload).unwrap()), (BinKind::Chunk, "console-1", ("maj-c", 0, &b"prog"[..])));

    // Une console jointe ne propose rien à une autre.
    let other = etab.issue_console("console-3", "M. Petit", &[Right::Teacher]);
    let (mut ws3, _, _) = handshake::connect_console(&addr, &other, &trust, &old).await.unwrap();
    ws3.send(WsMessage::Text(serde_json::to_string(&FromConsole::Update { to: Some("console-2".into()), msg: offer }).unwrap().into())).await.unwrap();
    ws3.send(WsMessage::Text(serde_json::to_string(&FromConsole::Peer { to: Some("console-2".into()), msg: PeerMsg::Leave { session: "s".into() } }).unwrap().into())).await.unwrap();
    assert!(matches!(next_remote(&mut ws).await, ToConsole::Peer { .. }), "la proposition usurpée n'est pas remise");

    // Trop ancienne, ou plus récente : refusée avec le remède.
    let e = handshake::connect_console_as(&addr, &other, &trust, &old, MIN_UPDATABLE_CONSOLE_PROTOCOL - 1).await.unwrap_err();
    assert!(e.to_string().contains("installer sur cette console la même version que la console qui porte le relais"), "{e:#}");
    // Plus récente, elle le voit dès le défi du relais.
    let e = handshake::connect_console_as(&addr, &other, &trust, &old, PROTOCOL_VERSION + 1).await.unwrap_err();
    assert!(e.to_string().contains("installer sur la console qui porte le relais la même version que celle-ci"), "{e:#}");
}
