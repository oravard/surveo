//! Communication dans la séance (SPEC.md, chap. 4 ; IMPL.md, 4.1 et
//! 4.2) : messages, conversations, demandes d'aide, diffusion d'écran,
//! vue en grand de l'écran d'un poste.
//!
//! Tout vit avec la séance (`seance.json`) et disparaît à sa clôture
//! (CHAT-6, DIFF-5). Un poste qui se reconnecte reçoit sa conversation,
//! la diffusion en cours et les messages qu'il n'a pas acquittés
//! (MSG-5) ; sa demande d'aide, il l'annonce lui-même dans son état.
//! Aucun message d'un poste n'est remis à un autre poste (CHAT-2) : la
//! console seule les reçoit.

use super::Engine;
use crate::store::{CastRun, ChatEntry, HelpRequest, SentMessage, Zone};
use crate::view::{CastView, ChatLineView, ChatView, HelpView, MessageView};
use anyhow::{anyhow, bail, ensure, Result};
use std::collections::BTreeSet;
use surveo_identity::random_id;
use surveo_protocol::*;

/// Vue en grand de l'écran d'un poste (FOCUS-1).
pub(super) struct FocusRun {
    pub(super) member: MemberId,
    /// Identifiant porté par les images de la vue.
    id: String,
    /// Dernier envoi au poste, pour renouveler le bail.
    sent_ms: u64,
}

/// Image de l'écran d'un poste, et où la montrer.
#[derive(Debug, PartialEq, Eq)]
pub struct StationFrame<'a> {
    pub jpeg: &'a [u8],
    /// Image de la diffusion : l'aperçu du panneau.
    pub cast: bool,
    /// Image du poste vu en grand : la vue en grand.
    pub focus: bool,
}

impl StationFrame<'_> {
    /// L'image ne sert qu'à la tuile du poste : une autre console de la
    /// séance le regarde en grand, et il n'envoie plus de miniatures.
    pub fn tile_only(&self) -> bool {
        !self.cast && !self.focus
    }
}

/// Au-delà de ce débit, la console écarte les messages d'un élève ;
/// l'agent le retient déjà à [`CHAT_BURST`] et le lui dit (CHAT-5).
const CONSOLE_BURST: usize = 2 * CHAT_BURST;

impl Engine {
    /// Oublie ce que la console tient en mémoire pour la communication de
    /// la séance.
    pub(super) fn comm_clear(&mut self) {
        self.deliveries.clear();
        self.unread.clear();
        self.said.clear();
        self.help_sent.clear();
        self.focus = None;
    }

    /// Un poste rejoint la séance ou y revient : sa conversation, la
    /// diffusion en cours et les messages qui ne lui sont pas parvenus.
    pub(super) fn comm_resync(&mut self, member: &str, now: u64) {
        let Some(s) = &self.session else { return };
        let sid = s.id.clone();
        let waiting: Vec<MessageInfo> = s.messages.iter().filter(|m| m.waiting.contains(member)).map(|m| m.info.clone()).collect();
        let to = Target::Members(vec![member.into()]);
        let lines = self.chat_lines(member, now);
        if !lines.is_empty() {
            self.send(to.clone(), Command::Chat { session: sid.clone(), lines });
        }
        if let Some(c) = self.cast_cmd(member) {
            self.send(to.clone(), c);
        }
        if self.focus.as_ref().is_some_and(|f| f.member == member) {
            self.send_focus(now);
        }
        for info in waiting {
            let mid = info.id.clone();
            let id = self.send(to.clone(), Command::Message { session: sid.clone(), message: info });
            self.deliveries.insert(id, (mid, member.into()));
        }
    }

    /// Le poste fait-il partie de la séance en cours ?
    pub(super) fn in_current_session(&self, member: &str) -> bool {
        let Some(s) = &self.session else { return false };
        s.members.contains(member) || self.online.get(member).is_some_and(|o| o.session.as_ref() == Some(&s.id))
    }

    /// Le poste est connecté et dans la séance, celle de cette console ou
    /// celle à laquelle elle est jointe : il peut recevoir.
    fn reachable(&self, member: &str) -> bool {
        let Some(sid) = self.current_session() else { return false };
        self.online.get(member).is_some_and(|o| o.session.as_ref() == Some(sid))
    }

    // --- Messages (MSG-1 à MSG-5) ----------------------------------------

    /// Envoie un message aux postes visés, sans sélection à toute la
    /// séance (MSG-1) ; il peut renvoyer à un fichier distribué (MSG-3).
    /// Un poste absent le reçoit à son retour (MSG-5). Le message entre
    /// aussi dans la conversation de chaque poste, pour être relu.
    pub fn send_message(&mut self, members: &[MemberId], text: &str, file: Option<String>, now: u64) -> Result<()> {
        if self.joined.is_some() {
            ensure!(file.is_none(), "Seule la console responsable de la séance renvoie à un fichier distribué.");
            return self.act(SessionAction::Message { members: members.to_vec(), text: text.into() }, "Le message n'a pas été envoyé");
        }
        self.send_message_as(None, members, text, file, now)
    }

    /// Message écrit ici, ou par une console jointe sous son nom
    /// (`author`, MULTI-9).
    pub(super) fn send_message_as(&mut self, author: Option<&str>, members: &[MemberId], text: &str, file: Option<String>, now: u64) -> Result<()> {
        let s = self.session.as_ref().ok_or_else(|| anyhow!("Les messages s'envoient pendant une séance."))?;
        let text = text.trim().to_string();
        ensure!(!text.is_empty(), "Écrivez le message.");
        ensure!(text.chars().count() <= MAX_MESSAGE_CHARS, "Un message compte au plus {MAX_MESSAGE_CHARS} caractères.");
        let targets = self.session_targets(members);
        ensure!(!targets.is_empty(), "Aucun poste dans la séance.");
        let file = match file {
            Some(id) => {
                let d = s.files.iter().find(|d| d.file.id == id).ok_or_else(|| anyhow!("Ce fichier n'est plus distribué dans la séance."))?;
                ensure!(
                    d.to.as_ref().is_none_or(|t| targets.iter().all(|m| t.contains(m))),
                    "« {} » n'a pas été distribué à tous ces postes.",
                    d.file.name
                );
                Some(FileRef { id: d.file.id.clone(), name: d.file.name.clone() })
            }
            None => None,
        };
        let author = author.map(String::from);
        let info = MessageInfo { id: random_id(), text: text.clone(), file: file.clone(), author: author.clone() };
        let s = self.session.as_mut().expect("séance ouverte");
        let sid = s.id.clone();
        s.messages.push(SentMessage { info: info.clone(), at_ms: now, waiting: targets.iter().cloned().collect() });
        let entry = |member: Option<MemberId>| ChatEntry { id: info.id.clone(), member, teacher: true, message: true, text: text.clone(), file: file.clone(), author: author.clone(), at_ms: now };
        if members.is_empty() {
            s.chat.push(entry(None));
        } else {
            for m in &targets {
                s.chat.push(entry(Some(m.clone())));
            }
        }
        self.save_session();
        let line = ChatLine { id: info.id.clone(), teacher: true, all: members.is_empty(), message: true, text, file, author, age_ms: 0 };
        for m in targets.iter().filter(|m| self.reachable(m)).cloned().collect::<Vec<_>>() {
            self.send(Target::Members(vec![m]), Command::Chat { session: sid.clone(), lines: vec![line.clone()] });
        }
        let sent = self.send_peda("Message".into(), targets, now, |_, _| Some(Command::Message { session: sid.clone(), message: info.clone() }));
        if let Some(p) = self.pending.last_mut() {
            p.later = "remis à son retour";
        }
        for (id, m) in sent {
            self.deliveries.insert(id, (info.id.clone(), m));
        }
        Ok(())
    }

    /// Le poste a affiché le message : il n'a plus à lui être renvoyé.
    pub(super) fn message_acked(&mut self, from: &str, id: u64) {
        let Some((mid, member)) = self.deliveries.remove(&id) else { return };
        let Some(s) = self.session.as_mut() else { return };
        if member != from {
            return;
        }
        for m in s.messages.iter_mut().filter(|m| m.info.id == mid) {
            m.waiting.remove(from);
        }
        s.messages.retain(|m| !m.waiting.is_empty());
        self.save_session();
    }

    // --- Messages prédéfinis (MSG-4) -------------------------------------

    pub fn save_preset(&mut self, id: &str, text: &str) -> Result<String> {
        let text = text.trim();
        ensure!(!text.is_empty(), "Écrivez le message.");
        ensure!(text.chars().count() <= MAX_MESSAGE_CHARS, "Un message compte au plus {MAX_MESSAGE_CHARS} caractères.");
        let id = self.library.put_message(crate::library::PresetMessage { id: id.into(), text: text.into() });
        self.save_library();
        Ok(id)
    }

    pub fn delete_preset(&mut self, id: &str) {
        self.library.messages.retain(|m| m.id != id);
        self.save_library();
    }

    // --- Conversation (CHAT-1 à CHAT-6) ------------------------------------

    /// Conversation d'un poste telle qu'il la reçoit : ses lignes et les
    /// lignes écrites à toute la séance.
    fn chat_lines(&self, member: &str, now: u64) -> Vec<ChatLine> {
        let Some(s) = &self.session else { return vec![] };
        s.chat
            .iter()
            .filter(|e| e.member.as_deref().is_none_or(|m| m == member))
            .map(|e| ChatLine {
                id: e.id.clone(),
                teacher: e.teacher,
                all: e.member.is_none(),
                message: e.message,
                text: e.text.clone(),
                file: e.file.clone(),
                author: e.author.clone(),
                age_ms: now.saturating_sub(e.at_ms),
            })
            .collect()
    }

    /// L'enseignant écrit à un poste, ou à toute la séance (`None`) : une
    /// annonce, qui entre dans la conversation de chaque poste (CHAT-3).
    pub fn write_chat(&mut self, member: Option<&str>, text: &str, now: u64) -> Result<()> {
        if self.joined.is_some() {
            if let Some(m) = member {
                self.guest_read(m);
            }
            return self.act(SessionAction::Chat { member: member.map(Into::into), text: text.into() }, "Votre message n'a pas été envoyé");
        }
        self.write_chat_as(None, member, text, now)
    }

    /// Ligne écrite ici, ou par une console jointe sous son nom (`author`,
    /// MULTI-9) : elle ne vaut pas lecture pour cette console-ci.
    pub(super) fn write_chat_as(&mut self, author: Option<&str>, member: Option<&str>, text: &str, now: u64) -> Result<()> {
        ensure!(self.session.is_some(), "Les conversations n'existent que pendant une séance.");
        let text = text.trim().to_string();
        ensure!(!text.is_empty(), "Écrivez votre message.");
        ensure!(text.chars().count() <= MAX_CHAT_CHARS, "Un message de conversation compte au plus {MAX_CHAT_CHARS} caractères.");
        if let Some(m) = member {
            ensure!(self.in_current_session(m), "Ce poste n'est pas dans la séance.");
        }
        let targets = match member {
            Some(m) => vec![m.to_string()],
            None => self.session_targets(&[]),
        };
        let id = random_id();
        let s = self.session.as_mut().expect("séance ouverte");
        let sid = s.id.clone();
        let author = author.map(String::from);
        s.chat.push(ChatEntry { id: id.clone(), member: member.map(Into::into), teacher: true, message: false, text: text.clone(), file: None, author: author.clone(), at_ms: now });
        self.save_session();
        if let (Some(m), None) = (member, &author) {
            self.unread.remove(m);
        }
        let line = ChatLine { id, teacher: true, all: member.is_none(), message: false, text, file: None, author, age_ms: 0 };
        for m in targets.into_iter().filter(|m| self.reachable(m)).collect::<Vec<_>>() {
            self.send(Target::Members(vec![m]), Command::Chat { session: sid.clone(), lines: vec![line.clone()] });
        }
        Ok(())
    }

    /// L'élève écrit à l'enseignant (CHAT-1). La ligne lui est renvoyée,
    /// ce qui lui confirme sa réception ; une ligne déjà reçue (envoyée de
    /// nouveau après une coupure) n'est pas ajoutée deux fois.
    pub(super) fn student_says(&mut self, from: &str, session: &str, id: String, text: String, now: u64) {
        if self.session.as_ref().is_none_or(|s| s.id != session) || !self.in_current_session(from) {
            return;
        }
        let s = self.session.as_ref().expect("séance ouverte");
        let known = s.chat.iter().find(|e| e.id == id && e.member.as_deref() == Some(from)).cloned();
        let entry = match known {
            Some(e) => e,
            None => {
                let text = text.trim().to_string();
                if text.is_empty() || text.chars().count() > MAX_CHAT_CHARS {
                    log::warn!("{from} : message de conversation écarté (longueur)");
                    return;
                }
                let said = self.said.entry(from.into()).or_default();
                while said.front().is_some_and(|t| now >= t + CHAT_WINDOW_MS) {
                    said.pop_front();
                }
                if said.len() >= CONSOLE_BURST {
                    log::warn!("{from} : message de conversation écarté (débit)");
                    return;
                }
                said.push_back(now);
                let e = ChatEntry { id, member: Some(from.into()), teacher: false, message: false, text, file: None, author: None, at_ms: now };
                self.session.as_mut().expect("séance ouverte").chat.push(e.clone());
                self.save_session();
                *self.unread.entry(from.into()).or_default() += 1;
                let name = self.station_name(from);
                self.notice(format!("Nouveau message du {name}"), None, false);
                e
            }
        };
        let line = ChatLine { id: entry.id, teacher: false, all: false, message: false, text: entry.text, file: None, author: None, age_ms: now.saturating_sub(entry.at_ms) };
        self.send(Target::Members(vec![from.into()]), Command::Chat { session: session.into(), lines: vec![line] });
    }

    /// L'enseignant a lu la conversation d'un poste.
    pub fn read_chat(&mut self, member: &str) {
        self.unread.remove(member);
        self.guest_read(member);
    }

    // --- Demandes d'aide (AIDE-1 à AIDE-4) -----------------------------------

    /// État de communication annoncé par un poste : sa demande d'aide et
    /// le partage de son écran.
    pub(super) fn agent_comm(&mut self, from: &str, help: Option<String>, share: ShareState, now: u64) {
        let Some(o) = self.online.get_mut(from) else { return };
        let before = std::mem::replace(&mut o.share, share.clone());
        o.help = help.clone();
        if !self.in_current_session(from) {
            return;
        }
        self.help_status(from, help, now);
        if share != before {
            self.share_status(from, share);
        }
    }

    /// Une demande d'aide entre dans la file à son arrivée (AIDE-2) ; une
    /// demande absente de l'état du poste a été annulée par l'élève
    /// (AIDE-3).
    fn help_status(&mut self, from: &str, help: Option<String>, now: u64) {
        let s = self.session.as_mut().expect("séance ouverte");
        match help {
            Some(id) if s.help_taken.contains(&id) => {
                // Traitée pendant que le poste ne le savait pas encore.
                if self.help_sent.get(from) != Some(&(id.clone(), None)) {
                    let sid = s.id.clone();
                    self.send(Target::Members(vec![from.into()]), Command::Help { session: sid, request: id.clone(), state: HelpState::Taken });
                    self.help_sent.insert(from.into(), (id, None));
                }
                return;
            }
            Some(id) => {
                if !s.help.iter().any(|r| r.member == from && r.id == id) {
                    s.help.retain(|r| r.member != from);
                    s.help.push(HelpRequest { id, member: from.into(), at_ms: now });
                    let rank = s.help.len();
                    self.save_session();
                    let name = self.station_name(from);
                    self.notice(format!("Le {name} demande de l'aide"), Some(format!("Rang {rank} dans la file.")), false);
                }
            }
            None => {
                if s.help.iter().any(|r| r.member == from) {
                    s.help.retain(|r| r.member != from);
                    self.save_session();
                }
                self.help_sent.remove(from);
            }
        }
        self.send_ranks();
    }

    /// Renvoie à chaque poste de la file son rang, s'il a changé.
    fn send_ranks(&mut self) {
        let Some(s) = &self.session else { return };
        let sid = s.id.clone();
        let queue: Vec<(MemberId, String, u32)> = s.help.iter().enumerate().map(|(i, r)| (r.member.clone(), r.id.clone(), i as u32 + 1)).collect();
        for (member, id, rank) in queue {
            if !self.online.contains_key(&member) || self.help_sent.get(&member) == Some(&(id.clone(), Some(rank))) {
                continue;
            }
            self.send(Target::Members(vec![member.clone()]), Command::Help { session: sid.clone(), request: id.clone(), state: HelpState::Waiting { rank } });
            self.help_sent.insert(member, (id, Some(rank)));
        }
    }

    /// L'enseignant marque la demande d'un poste comme traitée : elle se
    /// lève, sans toucher les autres, et l'élève voit qu'elle a été prise
    /// en compte (AIDE-3, AIDE-4).
    pub fn help_done(&mut self, member: &str) -> Result<()> {
        if self.joined.is_some() {
            return self.act(SessionAction::HelpDone { member: member.into() }, "La demande d'aide n'a pas été marquée comme traitée");
        }
        let s = self.session.as_mut().ok_or_else(|| anyhow!("Aucune séance ouverte."))?;
        let i = s.help.iter().position(|r| r.member == member).ok_or_else(|| anyhow!("Ce poste n'attend plus d'aide."))?;
        let r = s.help.remove(i);
        s.help_taken.insert(r.id.clone());
        let sid = s.id.clone();
        self.save_session();
        if self.online.contains_key(member) {
            self.send(Target::Members(vec![member.into()]), Command::Help { session: sid, request: r.id.clone(), state: HelpState::Taken });
            self.help_sent.insert(member.into(), (r.id, None));
        }
        self.send_ranks();
        Ok(())
    }

    pub(super) fn station_help(&self, member: &str) -> Option<u32> {
        let s = self.session.as_ref()?;
        s.help.iter().position(|r| r.member == member).map(|i| i as u32 + 1)
    }

    // --- Diffusion d'écran (DIFF-1 à DIFF-6) ---------------------------------

    /// Postes qui reçoivent la diffusion en cours.
    fn cast_receivers(&self) -> Vec<MemberId> {
        let Some(c) = self.session.as_ref().and_then(|s| s.cast.as_ref()) else { return vec![] };
        let all = match &c.to {
            Some(t) => t.iter().cloned().collect(),
            None => self.session_targets(&[]),
        };
        all.into_iter().filter(|m| Some(m) != c.source.as_ref()).collect()
    }

    fn cast_source_name(&self, c: &CastRun) -> String {
        match &c.source {
            Some(m) => format!("Le {}", self.station_name(m)),
            None => self.session.as_ref().map(|s| s.teacher.clone()).unwrap_or_default(),
        }
    }

    /// La diffusion telle qu'un poste de la séance doit la connaître :
    /// reçue, envoyée (il en est la source), ou aucune.
    pub(super) fn cast_cmd(&self, member: &str) -> Option<Command> {
        let s = self.session.as_ref()?;
        let cast = s.cast.as_ref().and_then(|c| {
            if c.source.as_deref() == Some(member) {
                // La source apprend qui montre son écran (DIFF-3).
                Some(CastInfo { id: c.id.clone(), source: s.teacher.clone(), send: true })
            } else if self.cast_receivers().iter().any(|m| m == member) {
                Some(CastInfo { id: c.id.clone(), source: self.cast_source_name(c), send: false })
            } else {
                None
            }
        });
        Some(Command::Cast { session: s.id.clone(), cast })
    }

    /// Diffuse l'écran de l'enseignant (`source` vide) ou celui d'un poste
    /// (DIFF-3) vers les postes visés, sans sélection toute la séance
    /// (DIFF-1). Une diffusion en cours est remplacée.
    pub fn start_cast(&mut self, members: &[MemberId], source: Option<&str>, now: u64) -> Result<()> {
        ensure!(self.session.is_some(), "La diffusion n'existe que pendant une séance.");
        if let Some(m) = source {
            ensure!(self.reachable(m), "Ce poste n'est pas connecté à la séance.");
            // L'enseignant ne montre jamais un écran sans l'avoir vu (FOCUS-4).
            ensure!(self.focus.as_ref().is_some_and(|f| f.member == m), "Ouvrez d'abord l'écran de ce poste en grand.");
        }
        let to: Option<BTreeSet<MemberId>> = (!members.is_empty()).then(|| members.iter().filter(|m| Some(m.as_str()) != source).cloned().collect());
        if to.as_ref().is_some_and(|t| t.is_empty()) {
            bail!("Choisissez d'autres postes que celui dont l'écran est diffusé.");
        }
        let mut before: BTreeSet<MemberId> = self.cast_receivers().into_iter().collect();
        before.extend(self.session.as_ref().and_then(|s| s.cast.as_ref()).and_then(|c| c.source.clone()));
        let s = self.session.as_mut().expect("séance ouverte");
        s.cast = Some(CastRun { id: random_id(), source: source.map(Into::into), to, zone: None, at_ms: now });
        self.save_session();
        let receivers = self.cast_receivers();
        // Les postes de la diffusion remplacée qui n'en sont plus.
        for m in before.into_iter().filter(|m| !receivers.contains(m) && Some(m.as_str()) != source && self.reachable(m)).collect::<Vec<_>>() {
            if let Some(c) = self.cast_cmd(&m) {
                self.send(Target::Members(vec![m]), c);
            }
        }
        if let Some(src) = source {
            if let Some(c) = self.cast_cmd(src) {
                self.send(Target::Members(vec![src.into()]), c);
            }
        }
        let label = match source {
            Some(m) => format!("Diffusion de l'écran du {}", self.station_name(m)),
            None => "Diffusion de votre écran".into(),
        };
        self.send_peda(label, receivers, now, |e, m| e.cast_cmd(m));
        if let Some(p) = self.pending.last_mut() {
            p.later = "reçue à son retour";
        }
        Ok(())
    }

    /// Arrête la diffusion : la fenêtre disparaît chez les élèves (DIFF-5).
    pub fn stop_cast(&mut self) -> Result<()> {
        ensure!(self.session.as_ref().is_some_and(|s| s.cast.is_some()), "Aucune diffusion en cours.");
        let mut involved = self.cast_receivers();
        involved.extend(self.session.as_ref().and_then(|s| s.cast.as_ref()).and_then(|c| c.source.clone()));
        let s = self.session.as_mut().expect("séance ouverte");
        s.cast = None;
        let sid = s.id.clone();
        self.save_session();
        for m in involved.into_iter().filter(|m| self.online.contains_key(m)).collect::<Vec<_>>() {
            self.send(Target::Members(vec![m]), Command::Cast { session: sid.clone(), cast: None });
        }
        Ok(())
    }

    /// Diffusion de l'écran de l'enseignant en cours, et sa zone : la
    /// capture de l'application la suit.
    pub fn teacher_cast(&self) -> Option<(String, Option<Zone>)> {
        let c = self.session.as_ref()?.cast.as_ref()?;
        c.source.is_none().then(|| (c.id.clone(), c.zone))
    }

    /// Zone de l'écran de l'enseignant à diffuser, ou tout l'écran
    /// (DIFF-1 ; SPEC.md, 4.9).
    pub fn set_cast_zone(&mut self, zone: Option<Zone>) -> Result<()> {
        if let Some(z) = zone {
            let ok = [z.x, z.y, z.w, z.h].iter().all(|v| v.is_finite()) && z.x >= 0.0 && z.y >= 0.0 && z.w >= 0.05 && z.h >= 0.05 && z.x + z.w <= 1.0001 && z.y + z.h <= 1.0001;
            ensure!(ok, "Cette zone n'est pas dans l'écran.");
        }
        let c = self.session.as_mut().and_then(|s| s.cast.as_mut()).filter(|c| c.source.is_none()).ok_or_else(|| anyhow!("Vous ne diffusez pas votre écran."))?;
        c.zone = zone;
        self.save_session();
        Ok(())
    }

    /// La capture de l'écran de l'enseignant a échoué : la diffusion
    /// s'arrête, et l'enseignant sait pourquoi (RETOUR-5).
    pub fn cast_failed(&mut self, reason: &str) {
        if self.teacher_cast().is_some() {
            let _ = self.stop_cast();
            self.notice("La diffusion de votre écran est impossible", Some(reason.into()), true);
        }
    }

    /// Le partage de l'écran du poste source a changé (DIFF-4) : un refus
    /// de l'élève, ou une capture impossible, arrête la diffusion.
    fn share_status(&mut self, from: &str, share: ShareState) {
        let is_source = self.session.as_ref().and_then(|s| s.cast.as_ref()).is_some_and(|c| c.source.as_deref() == Some(from));
        if !is_source {
            return;
        }
        let name = self.station_name(from);
        match share {
            ShareState::Refused => {
                let _ = self.stop_cast();
                self.notice(format!("L'élève du {name} a refusé que son écran soit montré"), Some("Rien n'a été diffusé.".into()), true);
            }
            ShareState::Unavailable { reason } => {
                let _ = self.stop_cast();
                self.notice(format!("L'écran du {name} ne peut pas être diffusé"), Some(reason), true);
            }
            _ => {}
        }
    }

    /// Envoie une image de la diffusion aux postes qui la reçoivent, en
    /// une seule trame vers le relais.
    fn forward_cast(&self, payload: &[u8]) {
        let targets: Vec<MemberId> = self.cast_receivers().into_iter().filter(|m| self.reachable(m)).collect();
        if targets.is_empty() {
            return;
        }
        let refs: Vec<&str> = targets.iter().map(String::as_str).collect();
        if let Some(link) = &self.link {
            link.send_binary(&encode_fanout_frame(BinKind::Cast, &refs, payload));
        }
    }

    /// Image de l'écran de l'enseignant ; rend `false` s'il ne diffuse
    /// pas.
    pub fn teacher_cast_frame(&self, jpeg: &[u8]) -> bool {
        let Some((id, _)) = self.teacher_cast() else { return false };
        self.forward_cast(&encode_cast(&id, jpeg));
        true
    }

    /// Image de l'écran d'un poste (trame [`BinKind::Cast`] du poste
    /// `from`) : celle de la diffusion est réémise vers les autres postes,
    /// celle de la vue en grand ne va qu'à la console (FOCUS-1). Rend
    /// l'image et où la montrer, ou rien si elle n'appartient à aucune des
    /// deux.
    /// Le poste ne capture qu'une fois pour toutes les consoles qui le
    /// regardent en grand (MULTI-7) : toute image de son écran va à la vue
    /// en grand, et à sa tuile pour un poste de la séance.
    pub fn station_cast_frame<'a>(&self, from: &str, payload: &'a [u8]) -> Option<StationFrame<'a>> {
        let (id, jpeg) = decode_cast(payload)?;
        let cast = self.session.as_ref().and_then(|s| s.cast.as_ref()).is_some_and(|c| c.id == id && c.source.as_deref() == Some(from));
        let focus = self.focus.as_ref().is_some_and(|f| f.member == from);
        if cast {
            self.forward_cast(payload);
        }
        (cast || focus || self.reachable(from)).then_some(StationFrame { jpeg, cast, focus })
    }

    // --- Vue en grand (FOCUS-1 à FOCUS-7) ------------------------------------

    /// Ouvre l'écran d'un poste en grand : le poste le capture comme pour
    /// une diffusion, vers la console seule (IMPL.md, 4.2). Une autre vue
    /// ouverte se ferme.
    pub fn open_focus(&mut self, member: &str, now: u64) -> Result<()> {
        ensure!(self.current_session().is_some(), "La vue en grand n'existe que pendant une séance.");
        ensure!(self.reachable(member), "Ce poste n'est pas connecté à la séance.");
        if self.focus.as_ref().is_some_and(|f| f.member == member) {
            return Ok(());
        }
        self.close_focus();
        self.focus = Some(FocusRun { member: member.into(), id: random_id(), sent_ms: 0 });
        self.send_focus(now);
        // Une console jointe sans le rôle enseignant agit en technicien
        // (MULTI-10).
        if self.joined.is_some() && !self.rights().contains(&Right::Teacher) {
            let name = self.station_name(member);
            self.audit("Écran vu en grand", &name, now);
        }
        Ok(())
    }

    /// Ferme la vue en grand ; le poste revient aux miniatures, ou reste
    /// diffusé si la diffusion de son écran continue (FOCUS-6, FOCUS-7).
    pub fn close_focus(&mut self) {
        let Some(f) = self.focus.take() else { return };
        let Some(sid) = self.current_session().cloned() else { return };
        if self.online.contains_key(&f.member) {
            self.send(Target::Members(vec![f.member]), Command::Focus { session: sid, focus: None });
        }
    }

    /// Poste dont l'écran est vu en grand.
    pub fn focused(&self) -> Option<&MemberId> {
        self.focus.as_ref().map(|f| &f.member)
    }

    /// Envoie (ou renouvelle) la vue en grand au poste.
    fn send_focus(&mut self, now: u64) {
        let Some(sid) = self.current_session().cloned() else { return };
        let Some(f) = self.focus.as_mut() else { return };
        f.sent_ms = now;
        let (member, id) = (f.member.clone(), f.id.clone());
        if self.online.contains_key(&member) {
            self.send(Target::Members(vec![member]), Command::Focus { session: sid, focus: Some(id) });
        }
    }

    /// Renouvelle le bail de la vue en grand ([`FOCUS_RENEW_MS`]).
    pub(super) fn focus_tick(&mut self, now: u64) {
        if self.focus.as_ref().is_some_and(|f| now.saturating_sub(f.sent_ms) >= FOCUS_RENEW_MS) {
            self.send_focus(now);
        }
    }

    /// Le poste vu en grand annonce une autre séance : il l'a quittée, la
    /// vue se ferme (FOCUS-7). Un poste qui revient sans séance va la
    /// rejoindre : la vue l'attend.
    pub(super) fn focus_status(&mut self, from: &str, session: Option<&SessionId>) {
        let current = self.current_session();
        if self.focus.as_ref().is_some_and(|f| f.member == from) && session.is_some_and(|x| Some(x) != current) {
            self.focus = None;
        }
    }

    // --- Vue ---------------------------------------------------------------

    pub(super) fn help_view(&self) -> Vec<HelpView> {
        let Some(s) = &self.session else { return vec![] };
        s.help.iter().map(|r| HelpView { member: r.member.clone(), station: self.station_name(&r.member), at_ms: r.at_ms, online: self.online.contains_key(&r.member) }).collect()
    }

    /// Conversations : celle de chaque poste qui en a une, et les lignes
    /// écrites à toute la séance ; la plus récemment active d'abord.
    pub(super) fn chats_view(&self) -> Vec<ChatView> {
        let Some(s) = &self.session else { return vec![] };
        let line = |e: &ChatEntry| ChatLineView {
            id: e.id.clone(),
            teacher: e.teacher,
            all: e.member.is_none(),
            message: e.message,
            text: e.text.clone(),
            file: e.file.as_ref().map(|f| f.name.clone()),
            author: e.author.clone(),
            at_ms: e.at_ms,
        };
        let mut members: Vec<Option<MemberId>> = vec![];
        for e in s.chat.iter().rev() {
            if !members.contains(&e.member) {
                members.push(e.member.clone());
            }
        }
        members
            .into_iter()
            .map(|m| ChatView {
                station: m.as_deref().map_or_else(|| "Toute la séance".into(), |m| self.station_name(m)),
                unread: m.as_ref().and_then(|m| self.unread.get(m)).copied().unwrap_or(0),
                lines: s.chat.iter().filter(|e| e.member == m).map(line).collect(),
                member: m,
            })
            .collect()
    }

    pub(super) fn messages_view(&self) -> Vec<MessageView> {
        let Some(s) = &self.session else { return vec![] };
        s.messages
            .iter()
            .map(|m| {
                let mut waiting: Vec<String> = m.waiting.iter().map(|x| self.station_name(x)).collect();
                waiting.sort();
                MessageView { text: m.info.text.clone(), at_ms: m.at_ms, waiting }
            })
            .collect()
    }

    pub(super) fn cast_view(&self) -> Option<CastView> {
        let c = self.session.as_ref()?.cast.as_ref()?;
        let receivers = self.cast_receivers();
        Some(CastView {
            id: c.id.clone(),
            source: c.source.clone(),
            source_name: match &c.source {
                Some(m) => self.station_name(m),
                None => "votre écran".into(),
            },
            all: c.to.is_none(),
            targets: receivers.len() as u32,
            receiving: receivers.iter().filter(|m| self.reachable(m)).count() as u32,
            zone: c.zone,
            share: c.source.as_ref().and_then(|m| self.online.get(m)).map(|o| o.share.clone()).unwrap_or_default(),
            at_ms: c.at_ms,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{engine, in_session, presence, Recorder, T0};
    use super::*;
    use crate::store::Store;

    fn status(e: &mut Engine, member: &str, sid: &str, help: Option<&str>, share: ShareState) {
        let msg = AgentMsg::Status { session: Some(sid.into()), screen: ScreenState::Off, web: WebState::Off, tp: None, files: vec![], help: help.map(Into::into), share, game: None, vigil: None };
        e.handle(ToConsole::FromAgent { from: member.into(), msg }, T0);
    }

    fn ack(e: &mut Engine, member: &str, id: u64) {
        e.handle(ToConsole::FromAgent { from: member.into(), msg: AgentMsg::Ack { id, ok: true, detail: None } }, T0);
    }

    /// Commandes envoyées, avec leur identifiant et leur poste.
    fn sent(rec: &Recorder) -> Vec<(u64, MemberId, Command)> {
        rec.ids_to()
            .into_iter()
            .map(|(id, to, cmd)| {
                let m = match to {
                    Target::Members(m) => m[0].clone(),
                    _ => "*".into(),
                };
                (id, m, cmd)
            })
            .collect()
    }

    #[test]
    fn a_message_reaches_present_stations_then_absent_ones_on_return() {
        let (mut e, rec, _) = engine();
        let sid = in_session(&mut e, &["a", "b"]);
        e.handle(ToConsole::Offline { member: "b".into() }, T0);
        rec.take();
        assert!(e.send_message(&[], "  ", None, T0).is_err());
        e.send_message(&[], "Rangez vos affaires.", None, T0).unwrap();
        let out = sent(&rec);
        // Le poste présent reçoit la ligne de conversation, puis le message.
        let msgs: Vec<&(u64, MemberId, Command)> = out.iter().filter(|(_, _, c)| matches!(c, Command::Message { .. })).collect();
        assert_eq!(msgs.len(), 1);
        assert!(out.iter().any(|(_, m, c)| m == "a" && matches!(c, Command::Chat { lines, .. } if lines[0].message && lines[0].all)));
        let (id, _, _) = msgs[0];
        ack(&mut e, "a", *id);
        e.tick(T0 + crate::ACK_TIMEOUT_MS);
        let n = e.take_notices().pop().unwrap();
        assert_eq!(n.text, "Message : envoyé à 1 poste · 1 en attente (poste 02), remis à son retour");
        assert_eq!(e.view().session.unwrap().messages[0].waiting, ["poste 02"]);

        // Au retour du poste, il reçoit sa conversation et le message (MSG-5).
        let p = presence(&e, "b");
        e.handle(ToConsole::Online { agent: p }, T0 + 1000);
        let back = sent(&rec);
        let m = back.iter().find(|(_, _, c)| matches!(c, Command::Message { .. })).expect("message renvoyé");
        assert!(back.iter().any(|(_, _, c)| matches!(c, Command::Chat { lines, .. } if lines.len() == 1 && lines[0].age_ms == 1000)));
        let mid = m.0;
        ack(&mut e, "b", mid);
        assert!(e.view().session.unwrap().messages.is_empty());
        // Remis : il ne repart plus à la reconnexion suivante.
        let p = presence(&e, "b");
        e.handle(ToConsole::Online { agent: p }, T0 + 2000);
        assert!(!sent(&rec).iter().any(|(_, _, c)| matches!(c, Command::Message { .. })));
        let _ = sid;
    }

    #[test]
    fn a_message_points_only_to_a_file_the_stations_received() {
        let (mut e, rec, dir) = engine();
        in_session(&mut e, &["a", "b"]);
        std::fs::write(dir.join("cours.pdf"), b"cours").unwrap();
        let f = e.add_file(&dir.join("cours.pdf")).unwrap();
        e.distribute(&["a".into()], vec![f], T0).unwrap();
        let fid = e.session.as_ref().unwrap().files[0].file.id.clone();
        rec.take();
        let err = e.send_message(&[], "Ouvrez le cours.", Some(fid.clone()), T0).unwrap_err().to_string();
        assert_eq!(err, "« cours.pdf » n'a pas été distribué à tous ces postes.");
        e.send_message(&["a".into()], "Ouvrez le cours.", Some(fid.clone()), T0).unwrap();
        let out = sent(&rec);
        assert!(out.iter().any(|(_, m, c)| m == "a" && matches!(c, Command::Message { message, .. } if message.file == Some(FileRef { id: fid.clone(), name: "cours.pdf".into() }))));
        // Un message à un seul poste entre dans sa seule conversation.
        let chats = e.view().session.unwrap().chats;
        assert_eq!((chats.len(), chats[0].member.as_deref()), (1, Some("a")));
    }

    #[test]
    fn conversations_are_private_and_announcements_reach_everyone() {
        let (mut e, rec, _) = engine();
        let sid = in_session(&mut e, &["a", "b"]);
        rec.take();
        let say = |e: &mut Engine, m: &str, id: &str, t: &str, now: u64| {
            e.handle(ToConsole::FromAgent { from: m.into(), msg: AgentMsg::Say { session: sid.clone(), id: id.into(), text: t.into() } }, now)
        };
        say(&mut e, "a", "l1", "Je suis bloqué à l'étape 2", T0);
        // La ligne revient au seul poste qui l'a écrite (CHAT-1, CHAT-2).
        let out = sent(&rec);
        assert_eq!(out.len(), 1);
        assert!(matches!(&out[0], (_, m, Command::Chat { lines, .. }) if m == "a" && !lines[0].teacher));
        assert_eq!(e.take_notices()[0].text, "Nouveau message du poste 01");
        assert_eq!(e.view().room.unwrap().stations[0].unread, 1);
        // Envoyée de nouveau après une coupure : pas en double.
        say(&mut e, "a", "l1", "Je suis bloqué à l'étape 2", T0);
        assert_eq!(e.session.as_ref().unwrap().chat.len(), 1);
        rec.take();

        e.write_chat(Some("a"), "J'arrive.", T0).unwrap();
        assert_eq!(e.view().room.unwrap().stations[0].unread, 0, "répondre, c'est avoir lu");
        e.write_chat(None, "Pensez à enregistrer.", T0).unwrap();
        let out = sent(&rec);
        assert_eq!(out.iter().filter(|(_, m, _)| m == "b").count(), 1, "le poste 02 ne reçoit que l'annonce");
        let chats = e.view().session.unwrap().chats;
        assert_eq!(chats.iter().map(|c| c.station.as_str()).collect::<Vec<_>>(), ["Toute la séance", "poste 01"]);

        // Un poste qui arrive reçoit les annonces, pas les conversations des autres.
        let p = presence(&e, "c");
        e.handle(ToConsole::Online { agent: p }, T0);
        let lines: Vec<ChatLine> = sent(&rec).into_iter().filter_map(|(_, m, c)| match c {
            Command::Chat { lines, .. } if m == "c" => Some(lines),
            _ => None,
        }).flatten().collect();
        assert_eq!(lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["Pensez à enregistrer."]);
        assert!(e.write_chat(None, &"x".repeat(MAX_CHAT_CHARS + 1), T0).is_err());

        // Débit : au-delà, la console écarte ce que l'élève envoie (CHAT-5).
        for i in 0..CONSOLE_BURST + 3 {
            say(&mut e, "b", &format!("b{i}"), "encore", T0 + 1);
        }
        assert_eq!(e.session.as_ref().unwrap().chat.iter().filter(|x| x.member.as_deref() == Some("b")).count(), CONSOLE_BURST);
        say(&mut e, "b", "tard", "plus tard", T0 + 1 + CHAT_WINDOW_MS);
        assert!(e.session.as_ref().unwrap().chat.iter().any(|x| x.id == "tard"));

        // La conversation ne survit pas à la séance (CHAT-6).
        e.close_session(T0 + 5000, false).unwrap();
        assert!(e.view().session.is_none());
        let again = Engine::new(Store::new(e.store.dir.clone()), T0 + 6000).unwrap();
        assert!(again.view().session.is_none());
    }

    #[test]
    fn help_requests_keep_their_order() {
        let (mut e, rec, _) = engine();
        let sid = in_session(&mut e, &["a", "b", "c"]);
        rec.take();
        status(&mut e, "b", &sid, Some("hb"), ShareState::Off);
        status(&mut e, "a", &sid, Some("ha"), ShareState::Off);
        let ranks = |rec: &Recorder| -> Vec<(MemberId, HelpState)> {
            sent(rec).into_iter().filter_map(|(_, m, c)| match c {
                Command::Help { state, .. } => Some((m, state)),
                _ => None,
            }).collect()
        };
        assert_eq!(ranks(&rec), [("b".into(), HelpState::Waiting { rank: 1 }), ("a".into(), HelpState::Waiting { rank: 2 })]);
        // Le même état renvoyé ne change rien.
        status(&mut e, "a", &sid, Some("ha"), ShareState::Off);
        assert!(ranks(&rec).is_empty());
        let help: Vec<String> = e.view().session.unwrap().help.into_iter().map(|h| h.station).collect();
        assert_eq!(help, ["poste 02", "poste 01"]);
        assert_eq!(e.view().room.unwrap().stations.iter().map(|s| s.help).collect::<Vec<_>>(), [Some(2), Some(1), None]);

        // Marquer la première comme traitée la retire sans toucher la
        // seconde, qui passe au premier rang (critère 4).
        e.help_done("b").unwrap();
        assert_eq!(ranks(&rec), [("b".into(), HelpState::Taken), ("a".into(), HelpState::Waiting { rank: 1 })]);
        // Le poste n'a pas encore appris la nouvelle : sa demande n'entre
        // pas de nouveau dans la file.
        status(&mut e, "b", &sid, Some("hb"), ShareState::Off);
        assert_eq!(e.view().session.unwrap().help.len(), 1);
        // L'élève annule sa demande (AIDE-3).
        status(&mut e, "a", &sid, None, ShareState::Off);
        assert!(e.view().session.unwrap().help.is_empty());
        assert!(e.help_done("a").is_err());
        // Une nouvelle demande après coupure : la console renvoie le rang.
        status(&mut e, "c", &sid, Some("hc"), ShareState::Off);
        rec.take();
        let p = presence(&e, "c");
        e.handle(ToConsole::Online { agent: p }, T0);
        status(&mut e, "c", &sid, Some("hc"), ShareState::Off);
        assert_eq!(ranks(&rec), [("c".into(), HelpState::Waiting { rank: 1 })]);
    }

    fn casts(rec: &Recorder) -> Vec<(MemberId, Option<CastInfo>)> {
        sent(rec).into_iter().filter_map(|(_, m, c)| match c {
            Command::Cast { cast, .. } => Some((m, cast)),
            _ => None,
        }).collect()
    }

    #[test]
    fn the_teacher_screen_reaches_the_session_in_one_frame() {
        let (mut e, rec, _) = engine();
        in_session(&mut e, &["a", "b"]);
        rec.take();
        assert!(!e.teacher_cast_frame(b"jpeg"), "rien à diffuser");
        e.start_cast(&[], None, T0).unwrap();
        let sent_casts = casts(&rec);
        assert_eq!(sent_casts.len(), 2);
        assert!(sent_casts.iter().all(|(_, c)| c.as_ref().is_some_and(|c| c.source == "M. Durand" && !c.send)));
        let (id, _) = e.teacher_cast().unwrap();
        assert!(e.teacher_cast_frame(b"jpeg"));
        let frame = rec.1.lock().unwrap().pop().unwrap();
        let (kind, members, payload) = decode_fanout_frame(&frame).unwrap();
        assert_eq!((kind, members), (BinKind::Cast, vec!["a", "b"]));
        assert_eq!(decode_cast(payload), Some((id.as_str(), &b"jpeg"[..])));

        // Une zone de l'écran (DIFF-1), dans les bornes.
        assert!(e.set_cast_zone(Some(Zone { x: 0.6, y: 0.0, w: 0.6, h: 0.5 })).is_err());
        e.set_cast_zone(Some(Zone { x: 0.5, y: 0.0, w: 0.5, h: 0.5 })).unwrap();
        assert_eq!(e.teacher_cast().unwrap().1, Some(Zone { x: 0.5, y: 0.0, w: 0.5, h: 0.5 }));

        // Un poste qui rejoint la séance reçoit la diffusion.
        let p = presence(&e, "c");
        e.handle(ToConsole::Online { agent: p }, T0);
        assert!(casts(&rec).iter().any(|(m, c)| m == "c" && c.is_some()));

        // Arrêt : la fenêtre disparaît chez les élèves (DIFF-5).
        e.stop_cast().unwrap();
        let stopped = casts(&rec);
        assert!(stopped.len() >= 2 && stopped.iter().all(|(_, c)| c.is_none()));
        assert!(!e.teacher_cast_frame(b"jpeg"));
    }

    #[test]
    fn a_station_screen_is_shown_to_the_others_and_stops_if_refused() {
        let (mut e, rec, _) = engine();
        let sid = in_session(&mut e, &["a", "b", "c"]);
        rec.take();
        // Jamais sans l'avoir vu en grand (FOCUS-4).
        assert!(e.start_cast(&[], Some("a"), T0).is_err());
        e.open_focus("a", T0).unwrap();
        e.start_cast(&[], Some("a"), T0).unwrap();
        let sent_casts = casts(&rec);
        // La source sait que son écran est montré (DIFF-3) ; les autres le
        // reçoivent.
        assert!(sent_casts.iter().any(|(m, c)| m == "a" && c.as_ref().is_some_and(|c| c.send && c.source == "M. Durand")));
        assert_eq!(sent_casts.iter().filter(|(m, c)| m != "a" && c.as_ref().is_some_and(|c| c.source == "Le poste 01")).count(), 2);
        assert!(e.view().room.unwrap().stations[0].sharing);
        let id = e.view().session.unwrap().cast.unwrap().id;

        // L'image du poste repart vers les deux autres, pas vers lui.
        let payload = encode_cast(&id, b"ecran");
        assert_eq!(e.station_cast_frame("a", &payload), Some(StationFrame { jpeg: b"ecran", cast: true, focus: true }));
        let frame = rec.1.lock().unwrap().pop().unwrap();
        assert_eq!(decode_fanout_frame(&frame).unwrap().1, vec!["b", "c"]);
        assert!(e.station_cast_frame("b", &payload).unwrap().tile_only(), "seule la source diffuse");
        assert!(rec.1.lock().unwrap().is_empty());
        // Vu en grand, toute image du poste va à la vue (MULTI-7).
        assert_eq!(e.station_cast_frame("a", &encode_cast("autre", b"x")), Some(StationFrame { jpeg: b"x", cast: false, focus: true }));

        // Remplacée par la diffusion de l'enseignant à un poste seulement :
        // les autres ne la reçoivent plus.
        e.start_cast(&["b".into()], None, T0).unwrap();
        let replaced = casts(&rec);
        assert!(replaced.iter().any(|(m, c)| m == "c" && c.is_none()));
        assert!(replaced.iter().any(|(m, c)| m == "a" && c.is_none()));

        // Poste personnel qui refuse (DIFF-4) : la diffusion s'arrête.
        e.open_focus("c", T0).unwrap();
        e.start_cast(&[], Some("c"), T0).unwrap();
        e.take_notices();
        status(&mut e, "c", &sid, None, ShareState::Asking);
        assert_eq!(e.view().session.unwrap().cast.unwrap().share, ShareState::Asking);
        status(&mut e, "c", &sid, None, ShareState::Refused);
        assert!(e.view().session.unwrap().cast.is_none());
        assert_eq!(e.take_notices().pop().unwrap().text, "L'élève du poste 03 a refusé que son écran soit montré");

        // Toute diffusion s'arrête à la fin de la séance (critère 8).
        e.start_cast(&[], None, T0).unwrap();
        e.close_session(T0 + 1000, false).unwrap();
        assert!(e.teacher_cast().is_none());
    }

    fn focuses(rec: &Recorder) -> Vec<(MemberId, Option<String>)> {
        sent(rec).into_iter().filter_map(|(_, m, c)| match c {
            Command::Focus { focus, .. } => Some((m, focus)),
            _ => None,
        }).collect()
    }

    #[test]
    fn a_station_seen_in_large_reaches_the_console_only() {
        let (mut e, rec, _) = engine();
        let sid = in_session(&mut e, &["a", "b"]);
        rec.take();
        e.open_focus("a", T0).unwrap();
        let [(m, Some(id))] = &focuses(&rec)[..] else { panic!("vue en grand non envoyée") };
        assert_eq!(m, "a");
        let id = id.clone();
        assert_eq!(e.view().session.unwrap().focus.as_deref(), Some("a"));
        assert!(casts(&rec).is_empty(), "rien n'est diffusé (FOCUS-5)");

        // Ses images vont à la vue en grand, sans être réémises.
        let payload = encode_cast(&id, b"ecran");
        assert_eq!(e.station_cast_frame("a", &payload), Some(StationFrame { jpeg: b"ecran", cast: false, focus: true }));
        assert!(rec.1.lock().unwrap().is_empty());
        // Un autre poste de la séance, vu en grand par une autre console :
        // l'image sert à sa tuile.
        assert!(e.station_cast_frame("b", &payload).unwrap().tile_only());
        assert_eq!(e.station_cast_frame("inconnu", &payload), None);

        // Le bail se renouvelle, avec le même identifiant.
        e.tick(T0 + 1000);
        assert!(focuses(&rec).is_empty());
        e.tick(T0 + FOCUS_RENEW_MS);
        assert_eq!(focuses(&rec), [("a".into(), Some(id.clone()))]);

        // Montré à la classe depuis la vue, qui reste ouverte (FOCUS-6) ;
        // l'arrêt de la diffusion ne la ferme pas.
        e.start_cast(&[], Some("a"), T0).unwrap();
        let cast = e.view().session.unwrap().cast.unwrap().id;
        assert_eq!(e.station_cast_frame("a", &encode_cast(&cast, b"x")), Some(StationFrame { jpeg: b"x", cast: true, focus: true }));
        e.close_focus();
        assert_eq!(focuses(&rec), [("a".into(), None)]);
        assert!(e.view().session.unwrap().cast.is_some(), "la diffusion continue");
        assert!(e.start_cast(&[], Some("a"), T0).is_err());
        e.stop_cast().unwrap();

        // Une autre vue remplace la première ; le poste qui revient la
        // retrouve.
        e.open_focus("a", T0).unwrap();
        e.open_focus("b", T0).unwrap();
        let f = focuses(&rec);
        assert_eq!(f.len(), 3);
        assert_eq!(f[1], ("a".into(), None));
        assert_eq!(f[2].0, "b");
        e.handle(ToConsole::Offline { member: "b".into() }, T0);
        e.tick(T0 + 10 * FOCUS_RENEW_MS);
        assert!(focuses(&rec).is_empty(), "rien vers un poste déconnecté");
        assert_eq!(e.view().session.unwrap().focus.as_deref(), Some("b"));
        let p = presence(&e, "b");
        e.handle(ToConsole::Online { agent: p }, T0);
        assert_eq!(focuses(&rec), [("b".into(), f[2].1.clone())]);

        // Le poste annonce une autre séance : la vue se ferme (FOCUS-7).
        status(&mut e, "b", "autre-seance", None, ShareState::Off);
        assert!(e.view().session.unwrap().focus.is_none());

        // Fermée aussi à la clôture.
        status(&mut e, "b", &sid, None, ShareState::Off);
        e.open_focus("b", T0).unwrap();
        e.close_session(T0 + 1000, false).unwrap();
        assert!(e.focused().is_none());
        assert!(e.open_focus("b", T0).is_err());
    }

    #[test]
    fn presets_follow_the_teacher() {
        let (mut e, _, dir) = engine();
        let id = e.save_preset("", "Regardez le tableau.").unwrap();
        e.save_preset(&id, "Regardez le tableau, s'il vous plaît.").unwrap();
        e.save_preset("", "On range.").unwrap();
        let again = Engine::new(Store::new(dir), T0).unwrap();
        let texts: Vec<String> = again.view().library.messages.into_iter().map(|m| m.text).collect();
        assert_eq!(texts, ["Regardez le tableau, s'il vous plaît.", "On range."]);
        e.delete_preset(&id);
        assert_eq!(e.view().library.messages.len(), 1);
    }
}
