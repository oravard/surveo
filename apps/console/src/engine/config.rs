//! Configuration de l'établissement (SPEC.md, RECONF-6 à RECONF-8 ;
//! IMPL.md, 7.6) : les salles, leurs plans, les listes communes, le
//! repérage des jeux (CLASS-9) et la détection de harcèlement et de détresse
//! (SENS-12).
//!
//! La console qui porte le relais la tient : elle seule la modifie, la
//! signe avec la clé d'établissement sous un numéro qui croît, et la
//! publie au relais, qui la remet à chaque console. Une console jointe
//! garde la plus récente qu'elle a reçue, et demande chaque modification à
//! la console qui porte le relais ([`ConfigEdit`]), qui vérifie ses rôles.
//! Toutes voient ainsi les mêmes salles et les mêmes numéros de poste.

use super::*;
use serde::{Deserialize, Serialize};
use surveo_identity::SignedConfig;

/// Contenu signé de la configuration.
#[derive(Serialize, Deserialize, Default)]
pub(super) struct Configuration {
    #[serde(default)]
    pub rooms: Vec<Room>,
    /// Listes communes de l'établissement (RECONF-8).
    #[serde(default)]
    pub common: Lists,
    /// Repérage des jeux désactivé pour tout l'établissement (CLASS-9) ;
    /// il est actif par défaut.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub games_off: bool,
    /// Détection de harcèlement et de détresse, désactivée par défaut
    /// (SENS-2) : activée, avec ses consoles désignées (SENS-14).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vigil: Option<super::vigil::VigilConfig>,
}

impl Configuration {
    /// Contenu d'une configuration signée par l'établissement.
    pub fn read(c: &SignedConfig, trust: &Trust) -> Result<Self> {
        c.verify(trust)?;
        Ok(serde_json::from_str(&c.body)?)
    }
}

fn check_plan(cols: u8, rows: u8) -> Result<()> {
    ensure!((1..=12).contains(&cols) && (1..=10).contains(&rows), "Le plan compte de 1 à 12 colonnes et de 1 à 10 rangées.");
    Ok(())
}

fn room_mut<'a>(rooms: &'a mut [Room], id: &str) -> Result<&'a mut Room> {
    rooms.iter_mut().find(|r| r.id == id).ok_or_else(|| anyhow!("Salle inconnue."))
}

/// Applique une modification ; rend ce qu'en retient le journal d'audit
/// (RECONF-5) : action et objet. Placer un poste n'y entre pas.
/// Ce que la configuration contient, que les modifications changent.
struct Parts<'a> {
    rooms: &'a mut Vec<Room>,
    common: &'a mut Lists,
    games_off: &'a mut bool,
    vigil: &'a mut Option<super::vigil::VigilConfig>,
}

fn apply(p: Parts, edit: &ConfigEdit, names: &dyn Fn(&str) -> String) -> Result<Option<(String, String)>> {
    let Parts { rooms, common, games_off, vigil } = p;
    Ok(match edit {
        ConfigEdit::CreateRoom { room, name, cols, rows } => {
            let name = name.trim();
            ensure!(!name.is_empty(), "Indiquez le nom de la salle.");
            ensure!(!rooms.iter().any(|r| r.name.eq_ignore_ascii_case(name)), "Une salle porte déjà ce nom.");
            ensure!(!room.is_empty() && !rooms.iter().any(|r| &r.id == room), "Identifiant de salle déjà pris.");
            check_plan(*cols, *rows)?;
            rooms.push(Room { id: room.clone(), name: name.into(), cols: *cols, rows: *rows, stations: vec![] });
            Some((format!("Salle créée ({cols} × {rows})"), name.into()))
        }
        ConfigEdit::ResizeRoom { room, cols, rows } => {
            check_plan(*cols, *rows)?;
            let room = room_mut(rooms, room)?;
            room.cols = *cols;
            room.rows = *rows;
            for s in &mut room.stations {
                if s.pos.is_some_and(|p| p.col >= *cols || p.row >= *rows) {
                    s.pos = None;
                }
            }
            Some((format!("Plan modifié ({cols} × {rows})"), room.name.clone()))
        }
        ConfigEdit::Place { room, member, col, row } => {
            let room = room_mut(rooms, room)?;
            let pos = Pos { col: *col, row: *row };
            ensure!(pos.col < room.cols && pos.row < room.rows, "Place hors du plan.");
            let old = room.stations.iter().find(|s| &s.member == member).ok_or_else(|| anyhow!("Poste inconnu dans cette salle."))?.pos;
            for s in &mut room.stations {
                if &s.member == member {
                    s.pos = Some(pos);
                } else if s.pos == Some(pos) {
                    s.pos = old;
                }
            }
            None
        }
        ConfigEdit::Unplace { room, member } => {
            let room = room_mut(rooms, room)?;
            let s = room.stations.iter_mut().find(|s| &s.member == member).ok_or_else(|| anyhow!("Poste inconnu dans cette salle."))?;
            s.pos = None;
            None
        }
        ConfigEdit::SaveSiteList { name, sites } => {
            let name = name.trim();
            ensure!(!name.is_empty(), "Donnez un nom à la liste.");
            let sites = sites_list(sites)?;
            common.sites.retain(|l| l.name.to_lowercase() != name.to_lowercase());
            common.sites.push(SiteList { name: name.into(), sites });
            common.sites.sort_by_key(|l| l.name.to_lowercase());
            Some(("Liste commune de sites enregistrée".into(), name.into()))
        }
        ConfigEdit::DeleteSiteList { name } => {
            ensure!(common.sites.iter().any(|l| &l.name == name), "Cette liste commune n'existe plus.");
            common.sites.retain(|l| &l.name != name);
            Some(("Liste commune de sites supprimée".into(), name.clone()))
        }
        ConfigEdit::SaveAppList { name, apps } => {
            let name = name.trim();
            ensure!(!name.is_empty(), "Donnez un nom à la liste.");
            let apps = names_list(apps);
            ensure!(!apps.is_empty(), "La liste ne nomme aucune application.");
            common.apps.retain(|l| l.name.to_lowercase() != name.to_lowercase());
            common.apps.push(AppList { name: name.into(), apps });
            common.apps.sort_by_key(|l| l.name.to_lowercase());
            Some(("Liste commune d'applications enregistrée".into(), name.into()))
        }
        ConfigEdit::DeleteAppList { name } => {
            ensure!(common.apps.iter().any(|l| &l.name == name), "Cette liste commune n'existe plus.");
            common.apps.retain(|l| &l.name != name);
            Some(("Liste commune d'applications supprimée".into(), name.clone()))
        }
        ConfigEdit::SetGames { on } => {
            *games_off = !on;
            Some((if *on { "Repérage des jeux activé" } else { "Repérage des jeux désactivé" }.into(), "Tout l'établissement".into()))
        }
        ConfigEdit::SetVigil { on, recipients } => Some(super::vigil::apply_vigil(vigil, *on, recipients, names)?),
    })
}

/// Ce que dit le retour d'une modification refusée.
fn refused_text(edit: &ConfigEdit) -> String {
    match edit {
        ConfigEdit::CreateRoom { name, .. } => format!("La salle {name} n'a pas été créée"),
        ConfigEdit::ResizeRoom { .. } => "Le plan n'a pas été modifié".into(),
        ConfigEdit::Place { .. } | ConfigEdit::Unplace { .. } => "Le poste n'a pas été déplacé".into(),
        ConfigEdit::SaveSiteList { name, .. } | ConfigEdit::SaveAppList { name, .. } => format!("La liste commune « {name} » n'a pas été enregistrée"),
        ConfigEdit::DeleteSiteList { name } | ConfigEdit::DeleteAppList { name } => format!("La liste commune « {name} » n'a pas été supprimée"),
        ConfigEdit::SetGames { .. } => "Le repérage des jeux n'a pas été modifié".into(),
        ConfigEdit::SetVigil { .. } => "La détection de harcèlement et de détresse n'a pas été modifiée".into(),
    }
}

impl Engine {
    /// Configuration enregistrée, si elle est signée par l'établissement ;
    /// sinon les salles d'avant la tranche 7 (`salles.json`).
    pub(super) fn load_config(store: &Store, trust: Option<&Trust>) -> (Configuration, Option<SignedConfig>) {
        if let (Some(c), Some(t)) = (store.config(), trust) {
            match Configuration::read(&c, t) {
                Ok(body) => return (body, Some(c)),
                Err(e) => log::warn!("configuration enregistrée écartée : {e:#}"),
            }
        }
        (Configuration { rooms: store.rooms(), ..Default::default() }, None)
    }

    /// La configuration a changé sur la console qui la tient : nouveau
    /// numéro, signature, enregistrement, publication (RECONF-6).
    pub(super) fn config_changed(&mut self) {
        if !self.hosts_relay() {
            return;
        }
        let Some(etab) = &self.etab else {
            log::error!("configuration impossible à signer : la console ne détient pas la clé d'établissement");
            return;
        };
        let body = Configuration { rooms: self.rooms.clone(), common: self.common.clone(), games_off: self.games_off, vigil: self.vigil.clone() };
        let body = serde_json::to_string(&body).expect("sérialisation de la configuration");
        let c = etab.sign_config(self.config.as_ref().map_or(1, |c| c.serial + 1), body);
        if let Err(e) = self.store.save_config(&c) {
            log::error!("enregistrement de la configuration impossible : {e:#}");
            self.notice("Le plan n'a pas pu être enregistré", Some(format!("{e:#}")), true);
        }
        self.config = Some(c);
        self.send_config();
    }

    /// Donne la configuration au relais : à son démarrage, puis à chaque
    /// modification.
    pub(super) fn send_config(&self) {
        if let (true, Some(c)) = (self.hosts_relay(), &self.config) {
            self.send_raw(FromConsole::Config { config: serde_json::to_string(c).expect("sérialisation de la configuration") });
        }
    }

    /// Configuration reçue du relais : gardée si elle est signée par
    /// l'établissement et plus récente que la nôtre.
    pub(super) fn config_received(&mut self, text: &str) {
        let Some(trust) = &self.trust else { return };
        let c = match serde_json::from_str::<SignedConfig>(text) {
            Ok(c) => c,
            Err(e) => return log::warn!("configuration illisible : {e}"),
        };
        if self.config.as_ref().is_some_and(|x| x.serial >= c.serial) {
            return;
        }
        match Configuration::read(&c, trust) {
            Ok(body) => self.adopt(c, body),
            Err(e) => log::warn!("configuration écartée : {e:#}"),
        }
    }

    pub(super) fn adopt(&mut self, c: SignedConfig, body: Configuration) {
        if let Err(e) = self.store.save_config(&c) {
            log::warn!("configuration impossible à enregistrer : {e:#}");
        }
        self.rooms = body.rooms;
        self.common = body.common;
        let games_changed = self.games_off != body.games_off;
        self.games_off = body.games_off;
        self.vigil = body.vigil;
        self.config = Some(c);
        if games_changed {
            self.games_changed(now_ms());
        }
        if let Some(id) = self.awaited_room.take() {
            if self.rooms.iter().any(|r| r.id == id) {
                self.room = Some(id);
            } else {
                self.awaited_room = Some(id);
            }
        }
        if !self.room.as_ref().is_some_and(|id| self.rooms.iter().any(|r| &r.id == id)) {
            self.room = self.session.as_ref().map(|s| s.room.clone()).filter(|id| self.rooms.iter().any(|r| &r.id == id)).or_else(|| self.rooms.first().map(|r| r.id.clone()));
        }
    }

    /// Geste de cette console sur la configuration : appliqué ici si elle
    /// la tient, sinon demandé à la console qui porte le relais (RECONF-7),
    /// après l'avoir vérifié sur une copie pour répondre aussitôt.
    pub(super) fn edit(&mut self, edit: ConfigEdit) -> Result<()> {
        self.need(edit.right())?;
        if self.hosts_relay() {
            let who = self.profile.as_ref().map(|p| p.teacher.clone()).unwrap_or_default();
            return self.apply_edit(&edit, &who, now_ms());
        }
        let (mut rooms, mut common, mut games_off, mut vigil) = (self.rooms.clone(), self.common.clone(), self.games_off, self.vigil.clone());
        let names = self.console_names();
        apply(Parts { rooms: &mut rooms, common: &mut common, games_off: &mut games_off, vigil: &mut vigil }, &edit, &|m| names(m))?;
        ensure!(self.link.is_some(), "Cette console n'est pas reliée au relais de l'établissement.");
        let id = self.next_id;
        self.next_id += 1;
        self.edits.insert(id, edit.clone());
        self.send_raw(FromConsole::Edit { id, edit });
        Ok(())
    }

    fn apply_edit(&mut self, edit: &ConfigEdit, who: &str, now: u64) -> Result<()> {
        let (games_off, vigil) = (self.games_off, self.vigil.clone());
        let names = self.console_names();
        let parts = Parts { rooms: &mut self.rooms, common: &mut self.common, games_off: &mut self.games_off, vigil: &mut self.vigil };
        let audit = apply(parts, edit, &|m| names(m))?;
        self.config_changed();
        if games_off != self.games_off {
            self.games_changed(now);
        }
        // Les postes connectés apprennent le nouveau réglage (SENS-12).
        if vigil != self.vigil {
            self.send_vigil(None);
        }
        if let Some((action, target)) = audit {
            self.audit_by(who, &action, &target, now);
        }
        Ok(())
    }

    /// Demande d'une autre console, remise par le relais : appliquée si son
    /// certificat lui donne le rôle voulu, puis la réponse lui revient.
    pub(super) fn remote_edit(&mut self, from: MemberId, name: &str, rights: &[Right], id: u64, edit: ConfigEdit, now: u64) {
        let error = if !self.hosts_relay() {
            Some("Cette console ne tient pas la configuration de l'établissement.".to_string())
        } else if !rights.contains(&edit.right()) {
            Some(format!("La console de {name} n'a pas le rôle {}.", edit.right().label()))
        } else {
            self.apply_edit(&edit, name, now).err().map(|e| format!("{e:#}"))
        };
        self.send_raw(FromConsole::Edited { to: from, id, error });
    }

    /// Réponse à une demande de cette console : un refus est dit à
    /// l'enseignant ; sinon la nouvelle configuration suit.
    pub(super) fn edited(&mut self, id: u64, error: Option<String>) {
        let Some(edit) = self.edits.remove(&id) else { return };
        if let Some(e) = error {
            if matches!(&edit, ConfigEdit::CreateRoom { room, .. } if self.awaited_room.as_ref() == Some(room)) {
                self.awaited_room = None;
            }
            self.notice(refused_text(&edit), Some(e), true);
        }
    }

    // --- Listes communes (RECONF-8) : rôle établissement --------------------

    pub fn save_common_site_list(&mut self, name: &str, sites: &[String]) -> Result<()> {
        self.edit(ConfigEdit::SaveSiteList { name: name.into(), sites: sites.to_vec() })
    }

    pub fn delete_common_site_list(&mut self, name: &str) -> Result<()> {
        self.edit(ConfigEdit::DeleteSiteList { name: name.into() })
    }

    pub fn save_common_app_list(&mut self, name: &str, apps: &[String]) -> Result<()> {
        self.edit(ConfigEdit::SaveAppList { name: name.into(), apps: apps.to_vec() })
    }

    pub fn delete_common_app_list(&mut self, name: &str) -> Result<()> {
        self.edit(ConfigEdit::DeleteAppList { name: name.into() })
    }

    /// Noms des consoles connues, pour le journal.
    fn console_names(&self) -> impl Fn(&str) -> String {
        let known: Vec<(MemberId, String)> = self.consoles.iter().map(|c| (c.member.clone(), c.name.clone())).chain(self.paired.iter().map(|c| (c.member.clone(), c.name.clone()))).collect();
        move |m: &str| known.iter().find(|(k, _)| k == m).map_or_else(|| m.to_string(), |(_, n)| n.clone())
    }

    /// Repérage des jeux pour tout l'établissement (CLASS-9) : rôle
    /// établissement.
    pub fn set_etab_games(&mut self, on: bool) -> Result<()> {
        self.edit(ConfigEdit::SetGames { on })
    }

    /// Ce que l'interface dit de la configuration : son numéro, et qui la
    /// tient.
    pub(super) fn config_view(&self) -> ConfigView {
        ConfigView { serial: self.config.as_ref().map_or(0, |c| c.serial), held_here: self.hosts_relay(), games: !self.games_off }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use super::*;

    /// Configurations publiées au relais depuis la dernière fois.
    fn published(rec: &Recorder) -> Vec<SignedConfig> {
        rec.raw()
            .into_iter()
            .filter_map(|m| match m {
                FromConsole::Config { config } => Some(serde_json::from_str(&config).unwrap()),
                _ => None,
            })
            .collect()
    }

    fn give(e: &mut Engine, c: &SignedConfig) {
        e.handle(ToConsole::Config { config: serde_json::to_string(c).unwrap() }, T0);
    }

    #[test]
    fn the_holder_signs_each_change_and_joined_consoles_follow() {
        let (mut host, rec, _) = engine();
        let (mut other, _) = joined(&mut host, &rec, &[Right::Teacher]);
        assert_eq!(other.view().room.unwrap().name, "B204", "configuration remise à l'appairage");

        // Un poste arrive : seule la console qui tient la configuration le
        // numérote, puis le place ; chaque changement est signé et publié.
        for m in ["a", "b"] {
            let p = presence(&host, m);
            other.handle(ToConsole::Online { agent: p.clone() }, T0);
            host.handle(ToConsole::Online { agent: p }, T0);
        }
        assert!(other.view().room.unwrap().stations.is_empty(), "pas de numéro attribué par une console jointe");
        host.place("b", Pos { col: 1, row: 0 }).unwrap();
        let sent = published(&rec);
        assert_eq!(sent.len(), 3);
        assert!(sent.windows(2).all(|w| w[1].serial == w[0].serial + 1));
        let trust = host.trust.clone().unwrap();
        assert!(sent.iter().all(|c| c.verify(&trust).is_ok()));

        // La console jointe adopte la plus récente : mêmes salles, mêmes
        // numéros ; une plus ancienne ou d'un autre établissement est écartée.
        let last = sent.last().unwrap();
        give(&mut other, last);
        let tiles = |e: &Engine| e.view().room.unwrap().stations.iter().map(|s| (s.member.clone(), s.number.clone(), s.pos)).collect::<Vec<_>>();
        assert_eq!(tiles(&other), tiles(&host));
        assert_eq!(other.view().config.serial, last.serial);
        give(&mut other, &sent[0]);
        assert_eq!(other.view().config.serial, last.serial);
        let forged = Establishment::create("B").sign_config(last.serial + 1, "{}".into());
        give(&mut other, &forged);
        assert_eq!(tiles(&other), tiles(&host));

        // Elle la retrouve après un redémarrage.
        let again = Engine::new(Store::new(other.store.dir.clone()), T0).unwrap();
        assert_eq!((tiles(&again), again.view().config.held_here), (tiles(&host), false));
    }

    #[test]
    fn a_joined_console_asks_the_holder_which_checks_its_roles() {
        let (mut host, rec, _) = engine();
        let p = presence(&host, "a");
        host.handle(ToConsole::Online { agent: p }, T0);
        let (mut other, orec) = joined(&mut host, &rec, &[Right::Teacher]);
        give(&mut other, &host.config.clone().unwrap());

        // Placer : demandé à la console qui porte le relais, rien ne change ici.
        other.place("a", Pos { col: 2, row: 1 }).unwrap();
        let (id, edit) = match orec.raw().pop() {
            Some(FromConsole::Edit { id, edit }) => (id, edit),
            other => panic!("{other:?}"),
        };
        assert!(other.view().room.unwrap().stations[0].pos.is_none());
        // Une erreur se voit sans attendre, et le rôle manque pour une salle.
        assert!(other.place("a", Pos { col: 40, row: 0 }).unwrap_err().to_string().contains("hors du plan"));
        assert!(other.create_room("C102", 4, 4).unwrap_err().to_string().contains("rôle technicien"));
        assert!(other.save_common_site_list("Réseau", &["cisco.com".into()]).unwrap_err().to_string().contains("rôle établissement"));

        // La console qui porte le relais l'applique et répond.
        let member = other.profile.clone().unwrap().console.credential.cert.member;
        host.handle(ToConsole::Edit { from: member.clone(), name: "Mme Martin".into(), rights: vec![Right::Teacher], id, edit }, T0);
        let sent = rec.raw();
        assert!(sent.iter().any(|m| matches!(m, FromConsole::Edited { to, id: i, error: None } if *to == member && *i == id)), "{sent:?}");
        assert_eq!(host.view().room.unwrap().stations[0].pos, Some(Pos { col: 2, row: 1 }));

        // Un certificat sans le rôle voulu est refusé, même si la demande
        // passe la vérification de la console jointe.
        let create = ConfigEdit::CreateRoom { room: "c102".into(), name: "C102".into(), cols: 4, rows: 4 };
        host.handle(ToConsole::Edit { from: member.clone(), name: "Mme Martin".into(), rights: vec![Right::Teacher], id: 7, edit: create }, T0);
        let refusal = rec.raw().into_iter().find_map(|m| match m {
            FromConsole::Edited { error, .. } => error,
            _ => None,
        });
        assert_eq!(refusal.as_deref(), Some("La console de Mme Martin n'a pas le rôle technicien."));
        assert_eq!(host.view().rooms.len(), 1);

        // Le refus revient à la console jointe, qui le dit à l'enseignante.
        other.place("a", Pos { col: 0, row: 0 }).unwrap();
        let Some(FromConsole::Edit { id, .. }) = orec.raw().pop() else { panic!("demande attendue") };
        other.handle(ToConsole::Edited { id, error: Some("Poste inconnu dans cette salle.".into()) }, T0);
        let n = other.take_notices().pop().unwrap();
        assert_eq!((n.text.as_str(), n.detail.as_deref(), n.warning), ("Le poste n'a pas été déplacé", Some("Poste inconnu dans cette salle."), true));

        // Sans liaison au relais, rien ne se demande.
        other.relay_lost(None);
        assert!(other.place("a", Pos { col: 0, row: 0 }).unwrap_err().to_string().contains("pas reliée au relais"));
    }

    #[test]
    fn a_technician_creates_a_room_through_the_holder() {
        let (mut host, rec, _) = engine();
        let (mut tech, trec) = joined(&mut host, &rec, &[Right::Teacher, Right::Technician]);
        let id = tech.create_room("C102", 4, 3).unwrap();
        assert!(tech.create_room("b204", 4, 3).unwrap_err().to_string().contains("déjà ce nom"));
        let Some(FromConsole::Edit { id: req, edit }) = trec.raw().pop() else { panic!("demande attendue") };
        let member = tech.profile.clone().unwrap().console.credential.cert.member;
        host.handle(ToConsole::Edit { from: member, name: "M. Petit".into(), rights: vec![Right::Teacher, Right::Technician], id: req, edit }, T0 + 5);
        assert_eq!(host.view().room.unwrap().name, "B204", "la salle choisie ne change pas pour l'autre console");
        let audit = host.view().audit.unwrap();
        assert_eq!((audit[0].action.as_str(), audit[0].target.as_str(), audit[0].who.as_str()), ("Salle créée (4 × 3)", "C102", "M. Petit"));

        // La salle demandée est choisie dès que la configuration arrive.
        give(&mut tech, published(&rec).last().unwrap());
        assert_eq!(tech.view().room.unwrap().id, id);
        assert_eq!(tech.view().rooms.len(), 2);
    }

    #[test]
    fn common_lists_are_shared_by_the_establishment() {
        let (mut host, rec, _) = engine();
        host.save_common_site_list(" Réseau ", &["https://www.cisco.com/".into()]).unwrap();
        host.save_common_app_list("Jeux", &["Steam".into()]).unwrap();
        host.save_site_list("Mes sites", &["wikipedia.org".into()]).unwrap();
        let v = host.view();
        assert_eq!(v.common_lists.sites, vec![SiteList { name: "Réseau".into(), sites: vec!["cisco.com".into()] }]);
        assert_eq!((v.common_lists.apps.len(), v.lists.sites.len()), (1, 1), "les listes de l'enseignant restent les siennes");
        assert_eq!(v.audit.unwrap()[0].action, "Liste commune d'applications enregistrée");

        let (mut other, _) = joined(&mut host, &rec, &[Right::Teacher]);
        assert_eq!(other.view().common_lists, host.view().common_lists);
        assert!(other.view().lists.sites.is_empty());
        host.delete_common_app_list("Jeux").unwrap();
        assert!(host.delete_common_app_list("Jeux").is_err());
        give(&mut other, published(&rec).last().unwrap());
        assert!(other.view().common_lists.apps.is_empty());
    }

    #[test]
    fn the_rooms_of_an_earlier_version_become_the_configuration() {
        let (host, _, dir) = engine();
        let rooms = host.rooms.clone();
        std::fs::remove_file(dir.join("configuration.json")).unwrap();
        host.store.save_profile(host.profile.as_ref().unwrap()).unwrap();
        std::fs::write(dir.join("salles.json"), serde_json::to_vec(&rooms).unwrap()).unwrap();
        let again = Engine::new(Store::new(dir.clone()), T0).unwrap();
        assert_eq!((again.view().config.serial, again.view().rooms.len()), (1, 1));
        let saved = again.store.config().unwrap();
        assert!(Configuration::read(&saved, again.trust.as_ref().unwrap()).unwrap().rooms[0].name == "B204");
    }
}
