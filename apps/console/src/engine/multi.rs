//! Plusieurs consoles sur une séance (SPEC.md, MULTI-1 à MULTI-11 ;
//! IMPL.md, 6.5).
//!
//! La console responsable, celle qui a ouvert la séance (MULTI-2), en
//! garde seule l'état et seule commande les postes. Elle annonce sa séance
//! à toutes les consoles ([`PeerMsg::Session`]) ; une console qui s'y joint
//! reçoit ensuite son état à chaque changement ([`PeerMsg::State`]), et lui
//! demande ce qu'elle veut faire ([`PeerMsg::Act`]) : la responsable vérifie
//! ses rôles et le fait en son nom. Seule la vue en grand part directement
//! de la console jointe vers le poste, qui tient un bail par console : elle
//! ne change rien à la séance.

use super::*;
use serde::{Deserialize, Serialize};

/// Console jointe à la séance de celle-ci.
pub(super) struct Guest {
    name: String,
    rights: Vec<Right>,
    /// Elle affiche les écrans (MULTI-7).
    screens: bool,
}

/// Séance d'une autre console, telle qu'elle l'annonce (MULTI-6).
pub(super) struct Announced {
    session: SessionId,
    lead: MemberId,
    teacher: String,
}

/// Séance d'une autre console à laquelle celle-ci est jointe.
pub(super) struct Joined {
    pub(super) session: SessionId,
    lead: MemberId,
    teacher: String,
    room: RoomId,
    state: Option<Shared>,
    /// Cette console affiche les écrans, pour elle seule (MULTI-7).
    screens: bool,
    /// Lignes de l'élève lues ici, par poste (CHAT-4).
    read: HashMap<MemberId, usize>,
    /// Actions demandées, en attente de réponse : ce que dit leur refus.
    acts: HashMap<u64, String>,
}

/// État de la séance que la responsable envoie aux consoles jointes : sa
/// vue de la séance et des postes de la salle.
#[derive(Serialize, Deserialize, Clone)]
pub(super) struct Shared {
    session: SessionView,
    stations: Vec<StationView>,
}

/// Une console jointe observe avec l'un de ces rôles (MULTI-8).
const GUEST_RIGHTS: [Right; 2] = [Right::Teacher, Right::Technician];

fn student_lines(s: &SessionView, member: &str) -> usize {
    s.chats.iter().filter(|c| c.member.as_deref() == Some(member)).map(|c| c.lines.iter().filter(|l| !l.teacher).count()).sum()
}

impl Joined {
    pub(super) fn room_id(&self) -> &str {
        &self.room
    }
}

impl Engine {
    /// Séance dont cette console montre les postes : la sienne, ou celle
    /// à laquelle elle est jointe.
    pub(super) fn current_session(&self) -> Option<&SessionId> {
        self.session.as_ref().map(|s| &s.id).or(self.joined.as_ref().map(|j| &j.session))
    }

    fn send_peer(&self, to: Option<&str>, msg: PeerMsg) {
        self.send_raw(FromConsole::Peer { to: to.map(Into::into), msg });
    }

    /// Message d'une autre console, remis par le relais.
    pub(super) fn peer(&mut self, from: MemberId, name: &str, rights: &[Right], msg: PeerMsg, now: u64) {
        match msg {
            PeerMsg::Session { session, room, teacher, open } => self.announced(from, session, room, teacher, open),
            PeerMsg::Join { session, screens } => self.guest_join(&from, name, rights, &session, screens, now),
            PeerMsg::Leave { session } => {
                if self.session.as_ref().is_some_and(|s| s.id == session) {
                    self.guest_left(&from, now);
                }
            }
            PeerMsg::Refused { session, reason } => {
                if self.joined.as_ref().is_some_and(|j| j.session == session && j.lead == from) {
                    self.joined = None;
                    self.close_focus();
                    self.notice("Impossible de se joindre à la séance", Some(reason), true);
                }
            }
            PeerMsg::State { session, state } => self.state_received(&from, &session, &state),
            PeerMsg::Act { session, id, action } => {
                let error = self.guest_act(&from, name, rights, &session, action, now).err().map(|e| format!("{e:#}"));
                self.send_peer(Some(&from), PeerMsg::Done { id, error });
                self.push_state(false);
            }
            PeerMsg::Done { id, error } => {
                let Some(j) = self.joined.as_mut() else { return };
                let Some(label) = j.acts.remove(&id) else { return };
                if let Some(e) = error {
                    self.notice(label, Some(e), true);
                }
            }
            PeerMsg::Notice { text, detail, warning } => {
                if self.joined.as_ref().is_some_and(|j| j.lead == from) {
                    self.notice(text, detail, warning);
                }
            }
        }
    }

    // --- Console responsable --------------------------------------------

    /// Annonce la séance de cette console à toutes les autres, ou à une
    /// seule : à son ouverture et à chaque arrivée d'une console.
    pub(super) fn announce(&self) {
        let Some(s) = &self.session else { return };
        self.send_peer(None, PeerMsg::Session { session: s.id.clone(), room: s.room.clone(), teacher: s.teacher.clone(), open: true });
    }

    /// La séance est close : les consoles jointes en sortent (MULTI-11).
    pub(super) fn announce_end(&mut self, s: &Session) {
        self.send_peer(None, PeerMsg::Session { session: s.id.clone(), room: s.room.clone(), teacher: s.teacher.clone(), open: false });
        self.guests.clear();
        self.shared_sent = None;
    }

    /// Noms des consoles jointes, que les postes affichent (MULTI-9).
    pub(super) fn guest_names(&self) -> Vec<String> {
        self.guests.values().map(|g| g.name.clone()).collect()
    }

    /// Les postes envoient leurs miniatures tant que l'une des consoles de
    /// la séance affiche les écrans (AFF-4, MULTI-7).
    pub(super) fn screens_wanted(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.screens) || self.guests.values().any(|g| g.screens)
    }

    pub(super) fn send_screens(&mut self) {
        let Some(room) = self.session.as_ref().map(|s| s.room.clone()) else { return };
        let on = self.screens_wanted();
        self.send(Target::Room(room), Command::Screens { on });
    }

    /// Une console demande à se joindre à la séance, ou s'y retrouve après
    /// une déconnexion (MULTI-6) : elle reçoit l'état de la séance, et les
    /// postes envoient leurs miniatures si elle affiche les écrans.
    fn guest_join(&mut self, from: &str, name: &str, rights: &[Right], session: &str, screens: bool, now: u64) {
        let Some(s) = &self.session else { return };
        if s.id != session {
            return self.send_peer(Some(from), PeerMsg::Refused { session: session.into(), reason: "Cette séance est terminée.".into() });
        }
        if !GUEST_RIGHTS.iter().any(|r| rights.contains(r)) {
            let reason = format!("La console de {name} n'a ni le rôle enseignant, ni le rôle technicien.");
            return self.send_peer(Some(from), PeerMsg::Refused { session: session.into(), reason });
        }
        if !self.guests.contains_key(from) {
            self.guests.insert(from.into(), Guest { name: name.into(), rights: rights.to_vec(), screens: false });
            let room = s.room.clone();
            let room_name = self.room_name(&room);
            self.audit_by(name, "Console jointe à la séance", &room_name, now);
            self.notice(format!("La console de {name} s'est jointe à la séance"), None, false);
            // L'indicateur des postes la nomme (MULTI-9).
            self.send_session(Target::Room(room), now);
        }
        let g = self.guests.get_mut(from).expect("console jointe");
        if g.screens != screens {
            g.screens = screens;
            self.send_screens();
        }
        self.push_state_to(from);
    }

    /// Une console quitte la séance, ou n'est plus connectée au relais.
    fn guest_left(&mut self, from: &str, now: u64) {
        let Some(g) = self.guests.remove(from) else { return };
        let Some(room) = self.session.as_ref().map(|s| s.room.clone()) else { return };
        let room_name = self.room_name(&room);
        self.audit_by(&g.name, "Console partie de la séance", &room_name, now);
        self.notice(format!("La console de {} a quitté la séance", g.name), None, false);
        self.send_session(Target::Room(room), now);
        if g.screens && !self.screens_wanted() {
            self.send_screens();
        }
    }

    /// Consoles connectées au relais : celles qui sont parties quittent la
    /// séance ; les autres apprennent qu'elle est ouverte.
    pub(super) fn consoles_changed(&mut self, now: u64) {
        let gone: Vec<MemberId> = self.guests.keys().filter(|m| !self.consoles.iter().any(|c| &c.member == *m)).cloned().collect();
        for m in gone {
            self.guest_left(&m, now);
        }
        self.announce();
    }

    /// Action d'une console jointe, faite ici en son nom si ses rôles le
    /// permettent (MULTI-8). Le retour poste par poste lui revient.
    fn guest_act(&mut self, from: &str, name: &str, rights: &[Right], session: &str, action: SessionAction, now: u64) -> Result<()> {
        ensure!(self.session.as_ref().is_some_and(|s| s.id == session) && self.guests.contains_key(from), "Cette console n'est pas jointe à la séance.");
        let needed = action.rights();
        ensure!(needed.iter().any(|r| rights.contains(r)), "La console de {name} n'a pas le rôle {}.", needed[0].label());
        let teacher = rights.contains(&Right::Teacher);
        let pending = self.pending.len();
        match action {
            SessionAction::Screens { on } => {
                let g = self.guests.get_mut(from).expect("console jointe");
                g.screens = on;
                self.send_screens();
                // Une console sans le rôle enseignant agit en technicien
                // (MULTI-10).
                if !teacher {
                    let room = self.session.as_ref().map(|s| self.room_name(&s.room)).unwrap_or_default();
                    self.audit_by(name, if on { "Écrans affichés" } else { "Écrans masqués" }, &room, now);
                }
            }
            SessionAction::Message { members, text } => self.send_message_as(Some(name), &members, &text, None, now)?,
            SessionAction::Chat { member, text } => self.write_chat_as(Some(name), member.as_deref(), &text, now)?,
            SessionAction::HelpDone { member } => self.help_done(&member)?,
        }
        for p in &mut self.pending[pending..] {
            p.guest = Some(from.into());
        }
        Ok(())
    }

    /// Retour d'une action faite pour une console jointe : il lui revient.
    pub(super) fn report_to_guest(&self, guest: &str, n: Notice) {
        self.send_peer(Some(guest), PeerMsg::Notice { text: n.text, detail: n.detail, warning: n.warning });
    }

    fn shared(&self) -> Option<String> {
        let s = self.session.as_ref()?;
        let mut session = self.session_view()?;
        session.focus = None;
        let stations = self.room_view(&s.room).map(|r| r.stations).unwrap_or_default();
        Some(serde_json::to_string(&Shared { session, stations }).expect("sérialisation de la séance"))
    }

    /// Envoie l'état de la séance aux consoles jointes, s'il a changé
    /// depuis le dernier envoi, ou toujours (`force`).
    pub(super) fn push_state(&mut self, force: bool) {
        if self.guests.is_empty() {
            return;
        }
        let Some(state) = self.shared() else { return };
        if !force && self.shared_sent.as_ref() == Some(&state) {
            return;
        }
        let sid = self.session.as_ref().expect("séance ouverte").id.clone();
        for g in self.guests.keys() {
            self.send_peer(Some(g), PeerMsg::State { session: sid.clone(), state: state.clone() });
        }
        self.shared_sent = Some(state);
    }

    fn push_state_to(&mut self, guest: &str) {
        let (Some(state), Some(s)) = (self.shared(), &self.session) else { return };
        self.send_peer(Some(guest), PeerMsg::State { session: s.id.clone(), state });
    }

    // --- Console jointe -------------------------------------------------

    /// Annonce d'une séance par une autre console : la salle la montre, et
    /// une console jointe s'y retrouve après une déconnexion (MULTI-11).
    fn announced(&mut self, from: MemberId, session: SessionId, room: RoomId, teacher: String, open: bool) {
        if !open {
            self.announced.retain(|_, a| a.session != session);
            if self.joined.as_ref().is_some_and(|j| j.session == session) {
                self.joined = None;
                self.close_focus();
                self.notice(format!("La séance de {teacher} est terminée"), None, false);
            }
            return;
        }
        self.announced.insert(room, Announced { session: session.clone(), lead: from.clone(), teacher });
        if let Some(j) = self.joined.as_mut().filter(|j| j.session == session) {
            j.lead = from.clone();
            let screens = j.screens;
            self.send_peer(Some(&from), PeerMsg::Join { session, screens });
        }
    }

    /// Se joindre à la séance ouverte par une autre console dans la salle
    /// choisie (MULTI-6).
    pub fn join_session(&mut self, now: u64) -> Result<()> {
        ensure!(GUEST_RIGHTS.iter().any(|r| self.rights().contains(r)), "Cette console n'a ni le rôle enseignant, ni le rôle technicien.");
        ensure!(self.session.is_none(), "Clôturez d'abord votre séance.");
        ensure!(self.joined.is_none(), "Cette console est déjà jointe à une séance.");
        let room = self.current_room()?;
        let a = self.announced.get(&room).ok_or_else(|| anyhow!("Aucune séance d'une autre console dans cette salle."))?;
        ensure!(self.consoles.iter().any(|c| c.member == a.lead), "La console de {} n'est pas connectée.", a.teacher);
        let (session, lead, teacher) = (a.session.clone(), a.lead.clone(), a.teacher.clone());
        self.send_peer(Some(&lead), PeerMsg::Join { session: session.clone(), screens: false });
        let target = format!("{} ({teacher})", self.room_name(&room));
        self.joined = Some(Joined { session, lead, teacher, room, state: None, screens: false, read: HashMap::new(), acts: HashMap::new() });
        self.audit("Séance rejointe", &target, now);
        Ok(())
    }

    /// Quitter la séance à laquelle cette console est jointe ; rien ne
    /// change sur les postes, sinon que l'indicateur ne la nomme plus.
    pub fn leave_session(&mut self, now: u64) -> Result<()> {
        ensure!(self.joined.is_some(), "Cette console n'est jointe à aucune séance.");
        self.close_focus();
        let j = self.joined.take().expect("séance rejointe");
        self.send_peer(Some(&j.lead), PeerMsg::Leave { session: j.session });
        let target = format!("{} ({})", self.room_name(&j.room), j.teacher);
        self.audit("Séance quittée", &target, now);
        Ok(())
    }

    /// De retour sur le relais : la console jointe se retrouve dans la
    /// séance (MULTI-11).
    pub(super) fn rejoin(&self) {
        if let Some(j) = &self.joined {
            self.send_peer(Some(&j.lead), PeerMsg::Join { session: j.session.clone(), screens: j.screens });
        }
    }

    /// Demande une action à la console responsable (MULTI-8) ; `refused`
    /// dit ce qui n'a pas été fait si elle la refuse.
    pub(super) fn act(&mut self, action: SessionAction, refused: &str) -> Result<()> {
        let needed = action.rights();
        ensure!(needed.iter().any(|r| self.rights().contains(r)), "Cette console n'a pas le rôle {}.", needed[0].label());
        ensure!(self.link.is_some(), "Cette console n'est pas reliée au relais de l'établissement.");
        let id = self.next_id;
        self.next_id += 1;
        let j = self.joined.as_mut().expect("séance rejointe");
        j.acts.insert(id, refused.into());
        let (lead, session) = (j.lead.clone(), j.session.clone());
        self.send_peer(Some(&lead), PeerMsg::Act { session, id, action });
        Ok(())
    }

    /// La console jointe affiche ou masque les écrans, pour elle seule.
    pub(super) fn guest_screens(&mut self, on: bool) -> Result<()> {
        self.act(SessionAction::Screens { on }, if on { "Les écrans n'ont pas pu être affichés" } else { "Les écrans n'ont pas pu être masqués" })?;
        self.joined.as_mut().expect("séance rejointe").screens = on;
        Ok(())
    }

    /// Conversation d'un poste lue sur cette console jointe.
    pub(super) fn guest_read(&mut self, member: &str) {
        let Some(j) = self.joined.as_mut() else { return };
        let n = j.state.as_ref().map_or(0, |s| student_lines(&s.session, member));
        j.read.insert(member.into(), n);
    }

    /// État de la séance reçu de la console responsable. Une nouvelle
    /// demande d'aide et un nouveau message d'élève sont signalés, comme
    /// chez elle.
    fn state_received(&mut self, from: &str, session: &str, state: &str) {
        let Some(j) = self.joined.as_mut().filter(|j| j.session == session && j.lead == from) else { return };
        let new: Shared = match serde_json::from_str(state) {
            Ok(s) => s,
            Err(e) => return log::warn!("état de la séance illisible : {e}"),
        };
        let mut notices = vec![];
        match &j.state {
            None => {
                // Ce qui précède l'arrivée de la console compte comme lu.
                for c in new.session.chats.iter().filter_map(|c| c.member.clone()) {
                    let n = student_lines(&new.session, &c);
                    j.read.insert(c, n);
                }
            }
            Some(old) => {
                for h in new.session.help.iter().filter(|h| !old.session.help.iter().any(|o| o.member == h.member)) {
                    notices.push(format!("Le {} demande de l'aide", h.station));
                }
                for c in new.session.chats.iter().filter_map(|c| c.member.as_ref().map(|m| (m, &c.station))) {
                    if student_lines(&new.session, c.0) > student_lines(&old.session, c.0) {
                        notices.push(format!("Nouveau message du {}", c.1));
                    }
                }
            }
        }
        j.state = Some(new);
        for n in notices {
            self.notice(n, None, false);
        }
    }

    /// Ce que la console jointe montre de la séance : l'état reçu de la
    /// responsable, avec ses propres écrans, vue en grand et lectures.
    pub(super) fn joined_view(&self) -> Option<SessionView> {
        let j = self.joined.as_ref()?;
        let mut v = j.state.as_ref()?.session.clone();
        v.screens_on = j.screens;
        v.focus = self.focused().cloned();
        v.lead = Some(LeadView { online: self.consoles.iter().any(|c| c.member == j.lead) });
        for c in &mut v.chats {
            c.unread = c.member.as_ref().map_or(0, |m| {
                let lines = c.lines.iter().filter(|l| !l.teacher).count();
                lines.saturating_sub(j.read.get(m).copied().unwrap_or(0)) as u32
            });
        }
        Some(v)
    }

    /// Tuile d'un poste de la séance rejointe : ce qu'en dit la
    /// responsable, avec ce que cette console sait elle-même du poste.
    pub(super) fn joined_station(&self, mut st: StationView) -> StationView {
        let Some(j) = &self.joined else { return st };
        let Some(s) = &j.state else { return st };
        let Some(lead) = s.stations.iter().find(|x| x.member == st.member) else { return st };
        if st.state == StationState::InSession {
            st.pause = lead.pause.clone();
            st.web = lead.web.clone();
            st.banned_apps = lead.banned_apps.clone();
            st.tp = lead.tp.clone();
            st.files_total = lead.files_total;
            st.files_received = lead.files_received;
            st.answered = lead.answered;
            st.help = lead.help;
            st.sharing = lead.sharing;
        }
        let lines = student_lines(&s.session, &st.member);
        st.unread = lines.saturating_sub(j.read.get(&st.member).copied().unwrap_or(0)) as u32;
        st
    }

    /// Séance d'une autre console dans la salle choisie (MULTI-6).
    pub(super) fn joinable_view(&self) -> Option<JoinableView> {
        let room = self.room.as_ref()?;
        if let Some(j) = self.joined.as_ref().filter(|j| j.state.is_none()) {
            return Some(JoinableView { teacher: j.teacher.clone(), can_join: false, joining: true });
        }
        if self.session.is_some() || self.joined.is_some() {
            return None;
        }
        let a = self.announced.get(room)?;
        let can_join = GUEST_RIGHTS.iter().any(|r| self.rights().contains(r)) && self.consoles.iter().any(|c| c.member == a.lead);
        Some(JoinableView { teacher: a.teacher.clone(), can_join, joining: false })
    }

    /// Consoles jointes, pour la vue de la responsable (MULTI-10).
    pub(super) fn guests_view(&self) -> Vec<GuestView> {
        self.guests.values().map(|g| GuestView { name: g.name.clone(), rights: g.rights.clone() }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use super::*;

    fn presence_of(e: &Engine) -> ConsolePresence {
        let c = &e.profile.as_ref().unwrap().console.credential.cert;
        ConsolePresence { member: c.member.clone(), name: c.name.clone(), rights: c.rights.clone(), version: CONSOLE_VERSION.into(), platform: this_platform(), protocol: PROTOCOL_VERSION }
    }

    /// Remet à `to`, comme le relais, les messages de `from` aux autres
    /// consoles ; rend le reste de ce que `from` a envoyé.
    fn deliver(from: &Engine, rec: &Recorder, to: &mut Engine, now: u64) -> Vec<FromConsole> {
        let (me, dest) = (presence_of(from), presence_of(to).member);
        let mut rest = vec![];
        for m in rec.raw() {
            match m {
                FromConsole::Peer { to: t, msg } if t.as_ref().is_none_or(|t| *t == dest) => {
                    to.handle(ToConsole::Peer { from: me.member.clone(), name: me.name.clone(), rights: me.rights.clone(), msg }, now)
                }
                FromConsole::Peer { .. } => {}
                FromConsole::Config { config } => to.handle(ToConsole::Config { config }, now),
                other => rest.push(other),
            }
        }
        rest
    }

    fn connected(e: &mut Engine, consoles: Vec<ConsolePresence>) {
        e.handle(ToConsole::Consoles { consoles }, T0);
    }

    /// Une console responsable avec deux postes en séance, et une console
    /// jointe au relais qui voit ces postes.
    fn two_consoles(rights: &[Right]) -> (Engine, Recorder, Engine, Recorder, SessionId) {
        let (mut host, rec, _) = engine();
        let (mut other, orec) = joined(&mut host, &rec, rights);
        let sid = in_session(&mut host, &["a", "b"]);
        // La configuration qui numérote les postes, puis les postes.
        deliver(&host, &rec, &mut other, T0);
        for m in ["a", "b"] {
            let p = presence(&host, m);
            other.handle(ToConsole::Online { agent: p }, T0);
            status(&mut other, m, Some(&sid));
        }
        let both = vec![presence_of(&host), presence_of(&other)];
        connected(&mut host, both.clone());
        connected(&mut other, both);
        deliver(&host, &rec, &mut other, T0);
        (host, rec, other, orec, sid)
    }

    fn chats_to(sent: &[FromConsole], member: &str) -> Vec<ChatLine> {
        sent.iter()
            .filter_map(|m| match m {
                FromConsole::Send { to: Target::Members(t), cmd: Command::Chat { lines, .. }, .. } if t == &[member.to_string()] => Some(lines.clone()),
                _ => None,
            })
            .flatten()
            .collect()
    }

    #[test]
    fn a_joined_console_observes_and_communicates_through_the_lead() {
        let (mut host, rec, mut other, orec, sid) = two_consoles(&[Right::Teacher]);
        // La salle dit la séance de l'autre console (MULTI-6).
        let j = other.view().joinable.unwrap();
        assert_eq!((j.teacher.as_str(), j.can_join, j.joining), ("M. Durand", true, false));
        assert_eq!(other.view().room.unwrap().stations[0].state, StationState::Elsewhere);
        other.join_session(T0).unwrap();
        assert!(other.view().joinable.unwrap().joining);

        // La responsable l'accueille : les postes la nomment (MULTI-9), et
        // elle reçoit l'état de la séance.
        let sent = deliver(&other, &orec, &mut host, T0);
        assert!(sent.is_empty());
        let to_stations = deliver(&host, &rec, &mut other, T0);
        assert!(to_stations.iter().any(|m| matches!(m, FromConsole::Send { cmd: Command::Session { session }, .. } if session.with == ["Mme Martin"])));
        assert_eq!(host.view().session.unwrap().guests.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Mme Martin"]);
        assert_eq!(host.take_notices().pop().unwrap().text, "La console de Mme Martin s'est jointe à la séance");
        let v = other.view();
        let s = v.session.unwrap();
        assert_eq!((s.id.as_str(), s.teacher.as_str(), s.lead.unwrap().online), (sid.as_str(), "M. Durand", true));
        assert!(v.joinable.is_none());
        assert!(v.room.unwrap().stations.iter().all(|s| s.state == StationState::InSession));

        // Une restriction posée par la responsable se lit sur la tuile.
        host.set_pause(&["a".into()], Some("Regardez le tableau".into()), T0).unwrap();
        host.tick(T0 + 1);
        deliver(&host, &rec, &mut other, T0 + 1);
        assert_eq!(other.view().room.unwrap().stations[0].pause.as_deref(), Some("Regardez le tableau"));

        // Elle écrit à un élève : la responsable l'envoie sous son nom.
        other.write_chat(Some("a"), "Je regarde ton écran.", T0 + 2).unwrap();
        deliver(&other, &orec, &mut host, T0 + 2);
        let sent = deliver(&host, &rec, &mut other, T0 + 2);
        let lines = chats_to(&sent, "a");
        assert_eq!((lines[0].text.as_str(), lines[0].author.as_deref()), ("Je regarde ton écran.", Some("Mme Martin")));
        host.tick(T0 + 3);
        deliver(&host, &rec, &mut other, T0 + 3);
        let chat = other.view().session.unwrap().chats.into_iter().find(|c| c.member.as_deref() == Some("a")).unwrap();
        assert_eq!(chat.lines[0].author.as_deref(), Some("Mme Martin"));

        // Un message de l'élève lui est signalé, comme à la responsable.
        host.handle(ToConsole::FromAgent { from: "b".into(), msg: AgentMsg::Say { session: sid.clone(), id: "l1".into(), text: "J'ai fini".into() } }, T0 + 4);
        host.tick(T0 + 4);
        deliver(&host, &rec, &mut other, T0 + 4);
        assert!(other.take_notices().iter().any(|n| n.text == "Nouveau message du poste 02"));
        assert_eq!(other.view().room.unwrap().stations[1].unread, 1);
        other.read_chat("b");
        assert_eq!(other.view().room.unwrap().stations[1].unread, 0);
        assert_eq!(host.view().room.unwrap().stations[1].unread, 1, "chacune lit pour elle");

        // Elle affiche les écrans pour elle seule : les postes en envoient,
        // la responsable ne les montre pas (MULTI-7).
        other.set_screens(true).unwrap();
        deliver(&other, &orec, &mut host, T0 + 5);
        let sent = deliver(&host, &rec, &mut other, T0 + 5);
        assert!(sent.iter().any(|m| matches!(m, FromConsole::Send { to: Target::Room(_), cmd: Command::Screens { on: true }, .. })));
        assert!(!host.view().session.unwrap().screens_on);
        assert!(other.view().session.unwrap().screens_on);

        // Sa vue en grand part vers le poste, sans toucher la responsable.
        other.open_focus("a", T0 + 6).unwrap();
        assert!(orec.take().iter().any(|(to, c)| to == &Target::Members(vec!["a".into()]) && matches!(c, Command::Focus { focus: Some(_), .. })));
        assert_eq!(other.view().session.unwrap().focus.as_deref(), Some("a"));
        assert!(host.view().session.unwrap().focus.is_none());

        // Ce qui relève de la responsable est refusé (MULTI-2, MULTI-8).
        assert!(other.open_session(T0 + DEFAULT_DURATION_MS, T0).is_err());
        assert!(other.set_pause(&[], Some(String::new()), T0).is_err());
        assert!(other.close_session(T0, false).is_err());

        // Elle quitte la séance : les postes ne la nomment plus.
        other.leave_session(T0 + 7).unwrap();
        assert!(other.view().session.is_none());
        deliver(&other, &orec, &mut host, T0 + 7);
        let sent = deliver(&host, &rec, &mut other, T0 + 7);
        assert!(sent.iter().any(|m| matches!(m, FromConsole::Send { cmd: Command::Session { session }, .. } if session.with.is_empty())));
        assert!(sent.iter().any(|m| matches!(m, FromConsole::Send { cmd: Command::Screens { on: false }, .. })), "plus personne n'affiche les écrans");
        let audit: Vec<(String, String)> = host.view().audit.unwrap().into_iter().map(|a| (a.who, a.action)).collect();
        assert!(audit.contains(&("Mme Martin".into(), "Console jointe à la séance".into())), "{audit:?}");
        assert!(audit.contains(&("Mme Martin".into(), "Console partie de la séance".into())), "{audit:?}");
    }

    #[test]
    fn a_joined_console_waits_for_the_lead_then_follows_its_end() {
        let (mut host, rec, mut other, orec, sid) = two_consoles(&[Right::Teacher]);
        other.join_session(T0).unwrap();
        deliver(&other, &orec, &mut host, T0);
        deliver(&host, &rec, &mut other, T0);

        // La responsable n'est plus connectée : la séance continue sur les
        // postes, la console jointe le dit (MULTI-11).
        let alone = vec![presence_of(&other)];
        connected(&mut other, alone);
        assert!(!other.view().session.unwrap().lead.unwrap().online);
        assert_eq!(other.view().room.unwrap().stations[0].state, StationState::InSession);
        // Elle affiche les écrans : la demande se perd, la responsable étant
        // absente.
        other.set_screens(true).unwrap();
        orec.raw();

        // Elle revient, relancée : elle annonce sa séance, la console jointe
        // s'y retrouve sans geste.
        let mut again = Engine::new(Store::new(host.store.dir.clone()), T0).unwrap();
        let rec2 = Recorder::default();
        again.attach(Box::new(rec2.clone()));
        let both = vec![presence_of(&again), presence_of(&other)];
        connected(&mut again, both.clone());
        connected(&mut other, both);
        deliver(&again, &rec2, &mut other, T0 + 1);
        deliver(&other, &orec, &mut again, T0 + 1);
        assert_eq!(again.view().session.unwrap().guests.len(), 1);
        // Elle affichait les écrans : les postes en renvoient (MULTI-7).
        let sent = deliver(&again, &rec2, &mut other, T0 + 1);
        assert!(sent.iter().any(|m| matches!(m, FromConsole::Send { cmd: Command::Screens { on: true }, .. })));
        assert!(other.view().session.unwrap().lead.unwrap().online);

        // Une console jointe qui perd la liaison s'y retrouve à son retour.
        other.relay_lost(None);
        let alone = vec![presence_of(&again)];
        connected(&mut again, alone);
        assert!(again.view().session.unwrap().guests.is_empty());
        rec2.raw();
        other.relay_joined("10.0.0.1:47824", Box::new(orec.clone()));
        deliver(&other, &orec, &mut again, T0 + 2);
        assert_eq!(again.view().session.unwrap().guests.len(), 1);

        // La clôture la fait sortir de la séance.
        rec2.raw();
        again.close_session(T0 + 3, false).unwrap();
        deliver(&again, &rec2, &mut other, T0 + 3);
        assert!(other.view().session.is_none() && other.view().joinable.is_none());
        assert!(other.take_notices().iter().any(|n| n.text == "La séance de M. Durand est terminée"));
        let _ = sid;
    }

    #[test]
    fn a_technician_observes_and_its_actions_are_journaled() {
        let (mut host, rec, mut other, orec, sid) = two_consoles(&[Right::Technician]);
        other.join_session(T0).unwrap();
        deliver(&other, &orec, &mut host, T0);
        deliver(&host, &rec, &mut other, T0);
        assert!(other.view().session.is_some());
        let err = other.write_chat(Some("a"), "Bonjour", T0).unwrap_err().to_string();
        assert_eq!(err, "Cette console n'a pas le rôle enseignant.");
        // La responsable vérifie elle-même les rôles.
        let tech = presence_of(&other);
        let act = PeerMsg::Act { session: sid.clone(), id: 9, action: SessionAction::Chat { member: Some("a".into()), text: "x".into() } };
        host.handle(ToConsole::Peer { from: tech.member.clone(), name: tech.name.clone(), rights: tech.rights.clone(), msg: act }, T0);
        assert!(rec.raw().iter().any(|m| matches!(m, FromConsole::Peer { msg: PeerMsg::Done { id: 9, error: Some(e) }, .. } if e.contains("rôle enseignant"))));

        // Afficher les écrans et voir un écran en grand sont consignés.
        other.set_screens(true).unwrap();
        deliver(&other, &orec, &mut host, T0 + 1);
        other.open_focus("a", T0 + 1).unwrap();
        let audit = host.view().audit.unwrap();
        assert!(audit.iter().any(|a| a.who == "Mme Martin" && a.action == "Écrans affichés"), "{audit:?}");
        let mine = other.store.journal();
        assert!(mine.iter().any(|j| j.action == "Écran vu en grand" && j.target == "poste 01"), "{mine:?}");
        assert!(mine.iter().any(|j| j.action == "Séance rejointe" && j.target == "B204 (M. Durand)"), "{mine:?}");
    }

    #[test]
    fn only_a_teacher_or_technician_console_joins() {
        let (mut host, rec, mut other, _, sid) = two_consoles(&[Right::Establishment]);
        assert!(!other.view().joinable.unwrap().can_join);
        assert!(other.join_session(T0).is_err());
        let me = presence_of(&other);
        host.handle(ToConsole::Peer { from: me.member, name: me.name, rights: me.rights, msg: PeerMsg::Join { session: sid, screens: false } }, T0);
        assert!(rec.raw().iter().any(|m| matches!(m, FromConsole::Peer { msg: PeerMsg::Refused { .. }, .. })));
        assert!(host.view().session.unwrap().guests.is_empty());
    }
}
