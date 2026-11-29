//! Communication côté élève (SPEC.md, chap. 4 ; IMPL.md, 4.1) :
//! messages au premier plan, conversation avec l'enseignant, demande
//! d'aide, diffusion d'écran reçue ou partagée.
//!
//! Rien n'est écrit sur le poste : la conversation vit le temps de la
//! séance (CHAT-6), et la console la renvoie au poste qui se reconnecte
//! ou redémarre. Un message de l'élève écrit pendant une coupure part au
//! retour de la connexion ; la console le confirme en le renvoyant.

use crate::core::Ui;
use serde::Serialize;
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use surveo_identity::random_id;
use surveo_protocol::*;
use tokio::sync::mpsc;
use ts_rs::TS;

/// Message affiché à l'élève quand il écrit trop vite (CHAT-5).
pub const TOO_FAST: &str = "Vous envoyez des messages trop vite : patientez un instant.";

#[derive(Clone, Debug)]
struct Line {
    id: String,
    teacher: bool,
    all: bool,
    message: bool,
    text: String,
    file: Option<FileRef>,
    /// Écrite par une console jointe, sous ce nom (MULTI-9).
    author: Option<String>,
    at_ms: u64,
    /// Ligne de l'élève reçue par la console.
    sent: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Help {
    None,
    /// Demande en cours ; le rang est connu quand la console l'a reçue.
    Waiting { id: String, rank: Option<u32> },
    /// Prise en compte par l'enseignant (AIDE-4).
    Taken { at_ms: u64 },
}

// --- Ce que les fenêtres affichent (types TypeScript engendrés) --------

#[derive(Serialize, Clone, Debug, PartialEq, Eq, TS)]
#[ts(export)]
pub struct CommView {
    pub teacher: String,
    /// Autres consoles jointes à la séance : elles lisent aussi la
    /// conversation (MULTI-9).
    pub with: Vec<String>,
    pub in_session: bool,
    /// Messages au premier plan, du plus ancien au plus récent (MSG-2).
    pub messages: Vec<CommMessage>,
    pub lines: Vec<CommLine>,
    /// Lignes de l'enseignant pas encore lues (CHAT-4).
    pub unread: u32,
    /// Dernier envoi refusé, expliqué à l'élève (CHAT-5).
    pub chat_error: Option<String>,
    pub max_chars: u32,
    pub help: CommHelp,
    /// Diffusion reçue (DIFF-2).
    pub cast: Option<CommCast>,
    /// L'écran du poste est montré à la classe, ou l'accord de l'élève est
    /// demandé (DIFF-3, DIFF-4).
    pub sharing: Option<CommShare>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq, TS)]
#[ts(export)]
pub struct CommMessage {
    pub id: String,
    pub text: String,
    pub file: Option<FileRef>,
    /// Qui l'a écrit, s'il ne s'agit pas de l'enseignant de la séance
    /// (MULTI-9).
    pub author: Option<String>,
    #[ts(type = "number")]
    pub at_ms: u64,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq, TS)]
#[ts(export)]
pub struct CommLine {
    pub id: String,
    pub teacher: bool,
    pub all: bool,
    pub message: bool,
    pub text: String,
    pub file: Option<FileRef>,
    pub author: Option<String>,
    #[ts(type = "number")]
    pub at_ms: u64,
    /// Ligne de l'élève reçue par l'enseignant.
    pub sent: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq, TS)]
#[ts(export)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum CommHelp {
    None,
    Waiting { rank: Option<u32> },
    Taken {
        #[ts(type = "number")]
        at_ms: u64,
    },
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq, TS)]
#[ts(export)]
pub struct CommCast {
    pub id: String,
    /// « M. Durand », « Le poste 07 ».
    pub source: String,
    /// L'élève a fermé la fenêtre : l'indicateur propose de la rouvrir.
    pub hidden: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq, TS)]
#[ts(export)]
pub struct CommShare {
    /// L'enseignant qui montre l'écran du poste.
    pub teacher: String,
    /// Poste personnel : l'accord de l'élève est demandé (DIFF-4).
    pub asking: bool,
}

/// Communication de l'agent, partagée entre la connexion et les fenêtres.
pub struct Comm {
    ui: Arc<dyn Ui>,
    kind: PosteKind,
    out: mpsc::UnboundedSender<AgentMsg>,
    changes: mpsc::Sender<()>,
    session: Option<(SessionId, String)>,
    /// Consoles jointes à la séance (MULTI-9).
    with: Vec<String>,
    connected: bool,
    /// Messages déjà affichés dans cette séance : un message renvoyé ne
    /// s'affiche qu'une fois (MSG-5).
    seen: HashSet<String>,
    shown: Vec<CommMessage>,
    lines: Vec<Line>,
    unread: u32,
    /// Heures des derniers messages de l'élève (CHAT-5).
    recent: VecDeque<u64>,
    chat_error: Option<String>,
    help: Help,
    cast: Option<CastInfo>,
    cast_hidden: bool,
    /// Diffusion dont ce poste est la source, et l'accord de l'élève pour
    /// celle-ci sur un poste personnel.
    share: Option<CastInfo>,
    consent: Option<bool>,
}

impl Comm {
    pub fn new(ui: Arc<dyn Ui>, kind: PosteKind, out: mpsc::UnboundedSender<AgentMsg>, changes: mpsc::Sender<()>) -> Self {
        Self {
            ui,
            kind,
            out,
            changes,
            session: None,
            with: vec![],
            connected: false,
            seen: HashSet::new(),
            shown: vec![],
            lines: vec![],
            unread: 0,
            recent: VecDeque::new(),
            chat_error: None,
            help: Help::None,
            cast: None,
            cast_hidden: false,
            share: None,
            consent: None,
        }
    }

    fn send(&self, m: AgentMsg) {
        if self.connected {
            let _ = self.out.send(m);
        }
    }

    fn changed(&self) {
        let _ = self.changes.try_send(());
    }

    fn publish(&self) {
        self.ui.comm(&self.view());
    }

    fn teacher(&self) -> String {
        self.session.as_ref().map(|s| s.1.clone()).unwrap_or_default()
    }

    // --- Séance et connexion ---------------------------------------------

    /// Le poste entre dans une séance ; une autre séance repart de zéro.
    /// Dans la même séance, seules les consoles jointes changent.
    pub fn begin(&mut self, info: &SessionInfo) {
        if self.session.as_ref().is_some_and(|s| s.0 == info.id) {
            if self.with != info.with {
                self.with = info.with.clone();
                self.publish();
            }
            return;
        }
        self.reset();
        self.session = Some((info.id.clone(), info.teacher.clone()));
        self.with = info.with.clone();
        self.publish();
    }

    /// Fin de la séance : la conversation n'est plus accessible et toute
    /// diffusion s'arrête (critère 8 du chap. 4).
    pub fn end(&mut self) {
        if self.session.is_none() {
            return;
        }
        self.reset();
        self.publish();
        self.changed();
    }

    fn reset(&mut self) {
        let connected = self.connected;
        *self = Self::new(self.ui.clone(), self.kind, self.out.clone(), self.changes.clone());
        self.connected = connected;
    }

    /// La connexion s'établit ou se perd ; à son retour, rend les
    /// messages de l'élève qui n'ont pas été reçus.
    pub fn set_connected(&mut self, connected: bool) -> Vec<AgentMsg> {
        self.connected = connected;
        let Some((sid, _)) = &self.session else { return vec![] };
        if !connected {
            return vec![];
        }
        self.lines.iter().filter(|l| !l.teacher && !l.sent).map(|l| AgentMsg::Say { session: sid.clone(), id: l.id.clone(), text: l.text.clone() }).collect()
    }

    // --- Messages (MSG-1 à MSG-5) ------------------------------------------

    /// Un message de l'enseignant s'affiche au premier plan (MSG-2), une
    /// seule fois même s'il est renvoyé (MSG-5).
    pub fn message(&mut self, info: MessageInfo, now: u64) {
        if !self.seen.insert(info.id.clone()) {
            return;
        }
        self.shown.push(CommMessage { id: info.id, text: info.text, file: info.file, author: info.author, at_ms: now });
        self.publish();
    }

    /// L'élève referme le message d'un geste (MSG-2).
    pub fn dismiss_message(&mut self, id: &str) {
        self.shown.retain(|m| m.id != id);
        self.publish();
    }

    // --- Conversation (CHAT-1 à CHAT-6) --------------------------------------

    /// Lignes reçues de la console : nouvelles, ou déjà connues (une ligne
    /// de l'élève qui revient est confirmée). Un nouveau message de
    /// l'enseignant est signalé discrètement (CHAT-4).
    pub fn chat(&mut self, lines: Vec<ChatLine>, now: u64) {
        let mut fresh = None;
        for l in lines {
            match self.lines.iter_mut().find(|x| x.id == l.id) {
                Some(x) => x.sent = true,
                None => {
                    // Un message est déjà au premier plan : il ne compte pas
                    // comme non lu.
                    if l.teacher && !l.message {
                        self.unread += 1;
                        fresh = Some(l.author.clone().unwrap_or_else(|| self.teacher()));
                    }
                    self.lines.push(Line {
                        id: l.id,
                        teacher: l.teacher,
                        all: l.all,
                        message: l.message,
                        text: l.text,
                        file: l.file,
                        author: l.author,
                        at_ms: now.saturating_sub(l.age_ms),
                        sent: true,
                    });
                }
            }
        }
        self.lines.sort_by_key(|l| l.at_ms);
        if let Some(who) = fresh {
            self.ui.notify(&format!("{who} vous a écrit : ouvrez Surveo pour lire son message."));
        }
        self.publish();
    }

    /// L'élève écrit à l'enseignant, dans les limites de CHAT-5 ; rend le
    /// refus, en mots simples.
    pub fn say(&mut self, text: &str, now: u64) -> Result<(), String> {
        let Some((sid, _)) = self.session.clone() else { return Err("La séance est terminée.".into()) };
        let text = text.trim();
        let refuse = if text.is_empty() {
            Some("Écrivez votre message.".to_string())
        } else if text.chars().count() > MAX_CHAT_CHARS {
            Some(format!("Votre message est trop long : {MAX_CHAT_CHARS} caractères au plus."))
        } else {
            while self.recent.front().is_some_and(|t| now >= t + CHAT_WINDOW_MS) {
                self.recent.pop_front();
            }
            (self.recent.len() >= CHAT_BURST).then(|| TOO_FAST.to_string())
        };
        if let Some(e) = refuse {
            self.chat_error = Some(e.clone());
            self.publish();
            return Err(e);
        }
        self.recent.push_back(now);
        let id = random_id();
        self.lines.push(Line { id: id.clone(), teacher: false, all: false, message: false, text: text.into(), file: None, author: None, at_ms: now, sent: false });
        self.chat_error = None;
        self.send(AgentMsg::Say { session: sid, id, text: text.into() });
        self.publish();
        Ok(())
    }

    /// L'élève a lu la conversation.
    pub fn read_chat(&mut self) {
        if self.unread > 0 {
            self.unread = 0;
            self.publish();
        }
    }

    // --- Demande d'aide (AIDE-1 à AIDE-4) -----------------------------------

    /// L'élève demande de l'aide d'un seul geste (AIDE-1).
    pub fn ask_help(&mut self) {
        if self.session.is_none() || matches!(self.help, Help::Waiting { .. }) {
            return;
        }
        self.help = Help::Waiting { id: random_id(), rank: None };
        self.publish();
        self.changed();
    }

    /// L'élève annule sa demande (AIDE-3).
    pub fn cancel_help(&mut self) {
        if matches!(self.help, Help::Waiting { .. }) {
            self.help = Help::None;
            self.publish();
            self.changed();
        }
    }

    /// Demande annoncée dans l'état du poste.
    pub fn help_id(&self) -> Option<String> {
        match &self.help {
            Help::Waiting { id, .. } => Some(id.clone()),
            _ => None,
        }
    }

    /// Rang de la demande, ou sa prise en compte (AIDE-4).
    pub fn help_state(&mut self, request: &str, state: HelpState, now: u64) {
        let Help::Waiting { id, rank } = &mut self.help else { return };
        if id != request {
            return;
        }
        match state {
            HelpState::Waiting { rank: r } => *rank = Some(r),
            HelpState::Taken => {
                self.help = Help::Taken { at_ms: now };
                self.changed();
            }
        }
        self.publish();
    }

    // --- Diffusion (DIFF-1 à DIFF-6) -----------------------------------------

    /// Diffusion reçue ou partagée, ou plus aucune (DIFF-5).
    pub fn cast(&mut self, cast: Option<CastInfo>) {
        match cast {
            None => {
                self.cast = None;
                self.share = None;
                self.consent = None;
            }
            Some(c) if c.send => {
                self.cast = None;
                if self.share.as_ref().is_none_or(|s| s.id != c.id) {
                    self.consent = None;
                }
                self.share = Some(c);
            }
            Some(c) => {
                if self.cast.as_ref().is_none_or(|x| x.id != c.id) {
                    self.cast_hidden = false;
                }
                self.share = None;
                self.consent = None;
                self.cast = Some(c);
            }
        }
        self.publish();
        self.changed();
    }

    /// Image de la diffusion reçue, pour la fenêtre de diffusion.
    pub fn cast_frame(&self, id: &str, jpeg: &[u8]) {
        if self.cast.as_ref().is_some_and(|c| c.id == id) {
            self.ui.cast_frame(jpeg);
        }
    }

    /// L'élève ferme la fenêtre de diffusion, ou la rouvre (DIFF-6).
    pub fn hide_cast(&mut self, hidden: bool) {
        if self.cast.is_some() && self.cast_hidden != hidden {
            self.cast_hidden = hidden;
            self.publish();
        }
    }

    /// Accord, ou refus, de l'élève d'un poste personnel (DIFF-4).
    pub fn consent(&mut self, accept: bool) {
        if self.share.is_some() && self.consent.is_none() {
            self.consent = Some(accept);
            self.publish();
            self.changed();
        }
    }

    /// Diffusion dont l'écran du poste doit partir : sur un poste
    /// personnel, seulement avec l'accord de l'élève (DIFF-4, COMM-2).
    pub fn wanted_share(&self) -> Option<String> {
        let s = self.share.as_ref()?;
        (self.kind == PosteKind::Salle || self.consent == Some(true)).then(|| s.id.clone())
    }

    /// Partage annoncé à la console, d'après l'accord et la capture.
    pub fn share_state(&self, capture: &ShareState) -> ShareState {
        if self.share.is_none() {
            return ShareState::Off;
        }
        match (self.kind, self.consent) {
            (PosteKind::Personnel, None) => ShareState::Asking,
            (PosteKind::Personnel, Some(false)) => ShareState::Refused,
            _ => capture.clone(),
        }
    }

    // --- Vue -----------------------------------------------------------------

    pub fn view(&self) -> CommView {
        CommView {
            teacher: self.teacher(),
            with: self.with.clone(),
            in_session: self.session.is_some(),
            messages: self.shown.clone(),
            lines: self
                .lines
                .iter()
                .map(|l| CommLine {
                    id: l.id.clone(),
                    teacher: l.teacher,
                    all: l.all,
                    message: l.message,
                    text: l.text.clone(),
                    file: l.file.clone(),
                    author: l.author.clone(),
                    at_ms: l.at_ms,
                    sent: l.sent,
                })
                .collect(),
            unread: self.unread,
            chat_error: self.chat_error.clone(),
            max_chars: MAX_CHAT_CHARS as u32,
            help: match &self.help {
                Help::None => CommHelp::None,
                Help::Waiting { rank, .. } => CommHelp::Waiting { rank: *rank },
                Help::Taken { at_ms } => CommHelp::Taken { at_ms: *at_ms },
            },
            cast: self.cast.as_ref().map(|c| CommCast { id: c.id.clone(), source: c.source.clone(), hidden: self.cast_hidden }),
            sharing: self.share.as_ref().filter(|_| self.consent != Some(false)).map(|s| CommShare {
                teacher: s.source.clone(),
                asking: self.kind == PosteKind::Personnel && self.consent.is_none(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::SessionView;
    use crate::restrict::RestrictionsView;
    use std::sync::Mutex;

    #[derive(Default)]
    struct TestUi {
        view: Mutex<Option<CommView>>,
        notices: Mutex<Vec<String>>,
        frames: Mutex<u32>,
    }

    impl Ui for TestUi {
        fn session(&self, _: Option<&SessionView>) {}
        fn identify(&self, _: &str, _: u32) {}
        fn restrictions(&self, _: &RestrictionsView) {}
        fn pause(&self, _: Option<&str>) -> Result<(), String> {
            Ok(())
        }
        fn notify(&self, t: &str) {
            self.notices.lock().unwrap().push(t.into());
        }
        fn comm(&self, v: &CommView) {
            *self.view.lock().unwrap() = Some(v.clone());
        }
        fn cast_frame(&self, _: &[u8]) {
            *self.frames.lock().unwrap() += 1;
        }
    }

    const T0: u64 = 1_800_000_000_000;

    fn rig(kind: PosteKind) -> (Comm, Arc<TestUi>, mpsc::UnboundedReceiver<AgentMsg>) {
        let ui = Arc::new(TestUi::default());
        let (tx, rx) = mpsc::unbounded_channel();
        let (changes, _) = mpsc::channel(4);
        let mut c = Comm::new(ui.clone(), kind, tx, changes);
        c.begin(&SessionInfo { id: "s1".into(), room: None, teacher: "M. Durand".into(), remaining_ms: 3_600_000, margin_ms: 600_000, with: vec![], games: false });
        (c, ui, rx)
    }

    fn line(id: &str, teacher: bool, text: &str) -> ChatLine {
        ChatLine { id: id.into(), teacher, all: false, message: false, text: text.into(), file: None, author: None, age_ms: 0 }
    }

    #[test]
    fn a_message_comes_forward_once() {
        let (mut c, _, _) = rig(PosteKind::Salle);
        let m = MessageInfo { id: "m1".into(), text: "Rangez vos affaires.".into(), file: None, author: None };
        c.message(m.clone(), T0);
        c.message(m, T0);
        assert_eq!(c.view().messages.len(), 1, "renvoyé après une coupure : affiché une fois");
        c.dismiss_message("m1");
        assert!(c.view().messages.is_empty());
        c.message(MessageInfo { id: "m1".into(), text: "x".into(), file: None, author: None }, T0);
        assert!(c.view().messages.is_empty(), "déjà lu");
    }

    #[test]
    fn chat_waits_for_the_connection_and_respects_its_limits() {
        let (mut c, ui, mut rx) = rig(PosteKind::Salle);
        // Hors connexion : la ligne attend.
        c.say("Je suis bloqué", T0).unwrap();
        assert!(rx.try_recv().is_err());
        assert!(!c.view().lines[0].sent);
        let again = c.set_connected(true);
        let AgentMsg::Say { id, text, .. } = &again[0] else { panic!("{again:?}") };
        assert_eq!(text, "Je suis bloqué");
        // La console la renvoie : reçue.
        c.chat(vec![line(id, false, "Je suis bloqué")], T0 + 100);
        assert!(c.view().lines[0].sent && c.view().lines.len() == 1);
        assert!(ui.notices.lock().unwrap().is_empty());

        // Réponse de l'enseignant : notification discrète (CHAT-4).
        c.chat(vec![line("t1", true, "J'arrive")], T0 + 200);
        assert_eq!(c.view().unread, 1);
        assert_eq!(ui.notices.lock().unwrap().as_slice(), ["M. Durand vous a écrit : ouvrez Surveo pour lire son message."]);
        c.read_chat();
        assert_eq!(c.view().unread, 0);
        // La conversation renvoyée à la reconnexion ne compte rien de neuf.
        c.chat(vec![line(id, false, "Je suis bloqué"), line("t1", true, "J'arrive")], T0 + 300);
        assert_eq!((c.view().unread, c.view().lines.len()), (0, 2));

        // Limites (CHAT-5).
        assert!(c.say(&"x".repeat(MAX_CHAT_CHARS + 1), T0).unwrap_err().contains("trop long"));
        for i in 1..CHAT_BURST {
            c.say(&format!("message {i}"), T0 + i as u64).unwrap();
        }
        assert_eq!(c.say("encore", T0 + 10).unwrap_err(), TOO_FAST);
        assert_eq!(c.view().chat_error.as_deref(), Some(TOO_FAST));
        c.say("plus tard", T0 + CHAT_WINDOW_MS + 1).unwrap();

        // Fin de la séance : plus de conversation (CHAT-6).
        c.end();
        assert!(c.view().lines.is_empty() && !c.view().in_session);
        assert!(c.say("après", T0).is_err());
    }

    /// Une console jointe : l'élève sait qu'elle lit la conversation, et
    /// qui lui a écrit (MULTI-9).
    #[test]
    fn the_student_knows_who_joined_and_who_wrote() {
        let (mut c, ui, _) = rig(PosteKind::Salle);
        let info = SessionInfo { id: "s1".into(), room: None, teacher: "M. Durand".into(), remaining_ms: 3_600_000, margin_ms: 600_000, with: vec!["Mme Martin".into()], games: false };
        c.say("Bonjour", T0).unwrap();
        c.begin(&info);
        assert_eq!((c.view().with, c.view().lines.len()), (vec!["Mme Martin".to_string()], 1), "même séance : la conversation reste");
        let mut l = line("t1", true, "Je regarde");
        l.author = Some("Mme Martin".into());
        c.chat(vec![l], T0);
        assert_eq!(c.view().lines[1].author.as_deref(), Some("Mme Martin"));
        assert_eq!(ui.notices.lock().unwrap().as_slice(), ["Mme Martin vous a écrit : ouvrez Surveo pour lire son message."]);
        c.message(MessageInfo { id: "m1".into(), text: "Pause".into(), file: None, author: Some("Mme Martin".into()) }, T0);
        assert_eq!(c.view().messages[0].author.as_deref(), Some("Mme Martin"));
    }

    #[test]
    fn help_shows_its_rank_then_that_it_was_taken() {
        let (mut c, _, _) = rig(PosteKind::Salle);
        c.ask_help();
        let id = c.help_id().unwrap();
        assert_eq!(c.view().help, CommHelp::Waiting { rank: None });
        c.help_state(&id, HelpState::Waiting { rank: 2 }, T0);
        assert_eq!(c.view().help, CommHelp::Waiting { rank: Some(2) });
        c.help_state("autre", HelpState::Taken, T0);
        assert_eq!(c.view().help, CommHelp::Waiting { rank: Some(2) });
        c.help_state(&id, HelpState::Taken, T0 + 5);
        assert_eq!((c.view().help, c.help_id()), (CommHelp::Taken { at_ms: T0 + 5 }, None));
        // Nouvelle demande, puis annulation par l'élève (AIDE-3).
        c.ask_help();
        assert_ne!(c.help_id().unwrap(), id);
        c.cancel_help();
        assert_eq!(c.help_id(), None);
    }

    #[test]
    fn a_personal_station_shares_its_screen_only_with_consent() {
        let (mut c, _, _) = rig(PosteKind::Personnel);
        let share = CastInfo { id: "c1".into(), source: "M. Durand".into(), send: true };
        c.cast(Some(share.clone()));
        assert_eq!((c.wanted_share(), c.share_state(&ShareState::On)), (None, ShareState::Asking));
        assert_eq!(c.view().sharing, Some(CommShare { teacher: "M. Durand".into(), asking: true }));
        c.consent(false);
        assert_eq!((c.wanted_share(), c.share_state(&ShareState::On)), (None, ShareState::Refused));
        assert_eq!(c.view().sharing, None);
        // Demandé à chaque diffusion (DIFF-4).
        c.cast(Some(CastInfo { id: "c2".into(), ..share }));
        assert_eq!(c.share_state(&ShareState::On), ShareState::Asking);
        c.consent(true);
        assert_eq!((c.wanted_share().as_deref(), c.share_state(&ShareState::On)), (Some("c2"), ShareState::On));
        c.cast(None);
        assert_eq!((c.wanted_share(), c.share_state(&ShareState::On)), (None, ShareState::Off));

        // Un poste de salle partage sans accord demandé, et en est informé.
        let (mut s, _, _) = rig(PosteKind::Salle);
        s.cast(Some(CastInfo { id: "c3".into(), source: "M. Durand".into(), send: true }));
        assert_eq!(s.wanted_share().as_deref(), Some("c3"));
        assert_eq!(s.view().sharing, Some(CommShare { teacher: "M. Durand".into(), asking: false }));
    }

    #[test]
    fn a_received_cast_shows_its_frames_until_it_stops() {
        let (mut c, ui, _) = rig(PosteKind::Salle);
        c.cast(Some(CastInfo { id: "c1".into(), source: "M. Durand".into(), send: false }));
        c.cast_frame("c1", b"jpeg");
        c.cast_frame("ancienne", b"jpeg");
        assert_eq!(*ui.frames.lock().unwrap(), 1);
        c.hide_cast(true);
        assert!(c.view().cast.unwrap().hidden);
        // La même diffusion renvoyée ne rouvre pas la fenêtre fermée.
        c.cast(Some(CastInfo { id: "c1".into(), source: "M. Durand".into(), send: false }));
        assert!(c.view().cast.unwrap().hidden);
        c.cast(None);
        c.cast_frame("c1", b"jpeg");
        assert_eq!((*ui.frames.lock().unwrap(), c.view().cast), (1, None));
    }
}
