//! Repérage des jeux dans la séance (SPEC.md, CLASS-5 à CLASS-10 ;
//! IMPL.md, 5.2).
//!
//! Les postes repèrent eux-mêmes les jeux et n'envoient qu'une indication
//! dans leur état ([`AgentMsg::Status`]), que toutes les consoles
//! reçoivent du relais : une console jointe la voit sans rien demander
//! (MULTI-7). La console responsable dit seulement aux postes s'il faut
//! repérer, dans [`SessionInfo::games`] : oui, sauf si l'établissement l'a
//! désactivé dans sa configuration ([`config`](super::config)) ou si
//! l'enseignant l'a coupé pour sa séance (CLASS-9).

use super::*;

impl Engine {
    /// Le repérage des jeux de la séance a changé, par l'établissement ou
    /// par l'enseignant (CLASS-9) : les postes de la séance l'apprennent.
    pub(super) fn games_changed(&mut self, now: u64) {
        if let Some(room) = self.session.as_ref().map(|s| s.room.clone()) {
            self.send_session(Target::Room(room), now);
        }
    }

    /// L'enseignant coupe ou rétablit le repérage des jeux pour sa séance
    /// (CLASS-9).
    pub fn set_session_games(&mut self, on: bool, now: u64) -> Result<()> {
        ensure!(self.joined.is_none(), "Seule la console responsable de la séance règle le repérage des jeux.");
        ensure!(!on || !self.games_off, "Le repérage des jeux est désactivé pour l'établissement.");
        let s = self.session.as_mut().ok_or_else(|| anyhow!("Aucune séance ouverte."))?;
        if s.games_off != on {
            return Ok(());
        }
        s.games_off = !on;
        self.save_session();
        self.games_changed(now);
        self.notice(if on { "Repérage des jeux rétabli pour la séance" } else { "Repérage des jeux coupé pour la séance" }, None, false);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use super::*;

    /// Ce que les commandes `Session` parties disent du repérage.
    fn games_sent(rec: &Recorder) -> Vec<bool> {
        rec.take()
            .into_iter()
            .filter_map(|(_, c)| match c {
                Command::Session { session } => Some(session.games),
                _ => None,
            })
            .collect()
    }

    fn status(e: &mut Engine, member: &str, session: Option<&str>, game: Option<GameHint>) {
        let msg = AgentMsg::Status { session: session.map(Into::into), screen: ScreenState::Off, web: WebState::Off, tp: None, files: vec![], help: None, share: ShareState::Off, game, vigil: None };
        e.handle(ToConsole::FromAgent { from: member.into(), msg }, T0);
    }

    fn tile(e: &Engine, member: &str) -> StationView {
        e.view().room.unwrap().stations.into_iter().find(|s| s.member == member).unwrap()
    }

    fn probable() -> GameHint {
        GameHint { level: GameLevel::Probable, basis: GameBasis::Foreground, app: Some("Firefox".into()) }
    }

    #[test]
    fn stations_spot_games_by_default_and_the_teacher_turns_it_off() {
        let (mut e, rec, dir) = engine();
        let sid = in_session(&mut e, &["a", "b"]);
        let sent = games_sent(&rec);
        assert!(!sent.is_empty() && sent.iter().all(|g| *g), "actif par défaut (CLASS-9) : {sent:?}");
        assert!(e.view().session.unwrap().games);

        // L'indication du poste paraît sur sa tuile, et seulement dans la séance.
        status(&mut e, "a", Some(&sid), Some(probable()));
        assert_eq!(tile(&e, "a").game, Some(probable()));
        assert_eq!(tile(&e, "b").game, None);
        status(&mut e, "b", None, Some(probable()));
        assert_eq!(tile(&e, "b").game, None);

        // Coupé pour la séance : les postes l'apprennent, une seule fois.
        e.set_session_games(false, T0).unwrap();
        assert_eq!(games_sent(&rec), [false]);
        assert!(!e.view().session.unwrap().games);
        assert_eq!(e.take_notices().pop().unwrap().text, "Repérage des jeux coupé pour la séance");
        e.set_session_games(false, T0).unwrap();
        assert!(games_sent(&rec).is_empty());

        // Le réglage suit la séance après un redémarrage de la console, et
        // un poste qui revient l'apprend.
        let mut again = Engine::new(Store::new(dir), T0).unwrap();
        again.attach(Box::new(rec.clone()));
        let p = presence(&again, "a");
        again.handle(ToConsole::Online { agent: p }, T0);
        assert_eq!(games_sent(&rec), [false]);

        e.set_session_games(true, T0).unwrap();
        assert_eq!(games_sent(&rec), [true]);
        assert!(e.set_session_games(true, T0 + 1).is_ok());
    }

    #[test]
    fn the_establishment_turns_it_off_for_every_session() {
        let (mut host, rec, _) = engine();
        let (mut other, orec) = joined(&mut host, &rec, &[Right::Teacher]);
        assert!(other.set_etab_games(false).unwrap_err().to_string().contains("rôle établissement"));
        assert!(host.view().config.games, "permis par défaut");
        in_session(&mut host, &["a"]);
        rec.take();

        // La séance ouverte cesse de repérer ; l'enseignant ne peut pas le
        // rétablir ; le changement entre au journal (RECONF-5).
        host.set_etab_games(false).unwrap();
        let published: Vec<FromConsole> = rec.raw();
        let sessions: Vec<bool> = published
            .iter()
            .filter_map(|m| match m {
                FromConsole::Send { cmd: Command::Session { session }, .. } => Some(session.games),
                _ => None,
            })
            .collect();
        assert_eq!(sessions, [false]);
        assert!(!host.view().config.games);
        assert_eq!(host.view().audit.unwrap()[0].action, "Repérage des jeux désactivé");
        assert!(host.set_session_games(true, T0).unwrap_err().to_string().contains("désactivé pour l'établissement"));
        assert!(host.view().session.unwrap().games, "le choix de l'enseignant reste le sien");

        // Les autres consoles le reçoivent avec la configuration signée.
        let config = published.into_iter().find_map(|m| match m {
            FromConsole::Config { config } => Some(config),
            _ => None,
        });
        other.handle(ToConsole::Config { config: config.unwrap() }, T0);
        assert!(!other.view().config.games);
        assert!(orec.take().is_empty());

        // Et la console qui la tient la retrouve à son lancement.
        let again = Engine::new(Store::new(host.store.dir.clone()), T0).unwrap();
        assert!(!again.view().config.games);

        host.set_etab_games(true).unwrap();
        assert_eq!(games_sent(&rec), [true]);
        assert_eq!(host.view().audit.unwrap()[0].action, "Repérage des jeux activé");
    }
}
