//! Consoles de l'établissement (SPEC.md, 6.5 ; IMPL.md, 6.4) : appairer
//! une console par code, la retirer, et rejoindre un établissement.
//!
//! Une console qui détient la clé d'établissement ouvre l'appairage :
//! le relais lui remet alors chaque étape de l'échange avec la nouvelle
//! console ([`Engine::pair_step`]). Le code ne passe jamais sur le réseau ;
//! il sert de mot de passe à l'échange (`surveo_identity::pairing`), et
//! trois saisies erronées l'annulent (PAIR-7).

use super::*;
use crate::store::PairedConsole;
use surveo_identity::pairing::{self, Exchange, PairGrant, Sealer};
use surveo_identity::{IdentityFile, Revocations};

/// Code d'appairage en attente (PAIR-1, PAIR-7).
pub(super) struct Pairing {
    code: String,
    rights: Vec<Right>,
    expires_ms: u64,
    failures: u32,
    /// Échanges en cours, par connexion d'appairage.
    exchanges: HashMap<u64, Sealer>,
}

/// Motif donné à la nouvelle console, sans rien révéler (PAIR-8).
const REFUSED: &str = "Code d'appairage incorrect ou expiré.";

/// Ce qu'une console transmet en plus à celle qu'elle appaire : la
/// configuration de l'établissement qu'elle connaît (RECONF-6), pour que
/// la nouvelle montre les salles avant même de joindre le relais.
#[derive(serde::Serialize, serde::Deserialize, Default)]
struct Extra {
    #[serde(default)]
    config: Option<surveo_identity::SignedConfig>,
}

fn rights_text(rights: &[Right]) -> String {
    rights.iter().map(|r| r.label()).collect::<Vec<_>>().join(", ")
}

impl Engine {
    /// La console détient la clé d'établissement (PAIR-10).
    pub fn holds_key(&self) -> bool {
        self.etab.is_some()
    }

    /// La console porte le relais de l'établissement ; sinon elle se joint
    /// à celui d'une autre (RELAIS-7).
    pub fn hosts_relay(&self) -> bool {
        self.profile.as_ref().is_some_and(|p| p.relay.is_some())
    }

    fn key_holder(&self) -> Result<&Establishment> {
        self.need(Right::Establishment)?;
        self.etab.as_ref().ok_or_else(|| anyhow!("Cette console ne détient pas la clé d'établissement."))
    }

    /// Engendre un code d'appairage qui accorde ces rôles (PAIR-1,
    /// PAIR-3) ; un nouveau code remplace le précédent.
    pub fn start_pairing(&mut self, rights: &[Right], now: u64) -> Result<String> {
        self.key_holder()?;
        ensure!(!rights.is_empty(), "Choisissez au moins un rôle.");
        ensure!(self.link.is_some(), "Cette console n'est pas reliée au relais de l'établissement.");
        let mut rights = rights.to_vec();
        rights.sort();
        rights.dedup();
        let code = pairing::new_code();
        self.pairing = Some(Pairing { code: code.clone(), rights: rights.clone(), expires_ms: now + pairing::CODE_TTL_MS, failures: 0, exchanges: HashMap::new() });
        self.send_raw(FromConsole::PairWindow { open: true });
        self.audit(&format!("Code d'appairage engendré ({})", rights_text(&rights)), "une nouvelle console", now);
        Ok(code)
    }

    pub fn cancel_pairing(&mut self) {
        if self.pairing.take().is_some() {
            self.send_raw(FromConsole::PairWindow { open: false });
        }
    }

    /// Code expiré (PAIR-7).
    pub(super) fn pairing_tick(&mut self, now: u64) -> bool {
        if self.pairing.as_ref().is_some_and(|p| now >= p.expires_ms) {
            self.cancel_pairing();
            self.notice("Le code d'appairage a expiré", Some("Aucune console ne l'a utilisé dans les dix minutes.".into()), false);
            return true;
        }
        false
    }

    /// Étape d'un appairage, reçue par le relais (IMPL.md, 6.4). La
    /// réponse part avant la fermeture de l'appairage : le relais ne
    /// remet plus rien ensuite.
    pub(super) fn pair_step(&mut self, conn: u64, step: PairStep, now: u64) {
        let open = self.pairing.is_some();
        let reply = self.pair_reply(conn, step, now);
        if let Some(step) = reply {
            self.send_raw(FromConsole::Pair { conn, step });
        }
        if open && self.pairing.is_none() {
            self.send_raw(FromConsole::PairWindow { open: false });
        }
    }

    fn pair_reply(&mut self, conn: u64, step: PairStep, now: u64) -> Option<PairStep> {
        let failed = Some(PairStep::Failed { reason: REFUSED.into() });
        let Some(p) = self.pairing.as_mut().filter(|p| now < p.expires_ms) else { return failed };
        match step {
            PairStep::Start { spake } => {
                let (exchange, mine) = Exchange::start(&p.code).ok()?;
                let Ok(sealer) = exchange.finish(&spake) else { return failed };
                p.exchanges.insert(conn, sealer);
                Some(PairStep::Reply { spake: mine })
            }
            PairStep::Request { sealed } => {
                let sealer = p.exchanges.remove(&conn)?;
                match sealer.open_request(&sealed) {
                    Ok(req) => self.grant(&sealer, req, now).or(failed),
                    Err(_) => {
                        // Code erroné : un essai de moins (PAIR-7, PAIR-9).
                        p.failures += 1;
                        let left = pairing::MAX_FAILURES.saturating_sub(p.failures);
                        if left == 0 {
                            self.pairing = None;
                            self.audit("Code d'appairage annulé après trois saisies erronées", "une nouvelle console", now);
                            self.notice("Code d'appairage annulé", Some("Trois saisies erronées : engendrez un nouveau code.".into()), true);
                        } else {
                            self.notice("Code d'appairage saisi avec une erreur", Some(format!("Encore {} essai{} avant qu'il soit annulé.", left, if left > 1 { "s" } else { "" })), true);
                        }
                        failed
                    }
                }
            }
            _ => None,
        }
    }

    /// Certificat de la nouvelle console, pour la clé de sa demande, avec
    /// les rôles du code ; le code ne sert qu'une fois (PAIR-2, PAIR-7).
    fn grant(&mut self, sealer: &Sealer, req: pairing::PairRequest, now: u64) -> Option<PairStep> {
        let name = req.name.trim().to_string();
        if name.is_empty() {
            return None;
        }
        let rights = self.pairing.as_ref()?.rights.clone();
        let etab = self.etab.as_ref()?;
        let member = new_member_id("console");
        let credential = etab.certify_console(&member, &name, &rights, &req.pubkey).ok()?;
        let grant = PairGrant {
            etab: etab.public.clone(),
            credential,
            establishment: rights.contains(&Right::Establishment).then(|| etab.to_file()),
            relays: self.relay_addresses(),
            extra: serde_json::to_value(Extra { config: self.config.clone() }).unwrap_or_default(),
        };
        let sealed = sealer.seal_grant(&grant);
        self.pairing = None;
        self.paired.push(PairedConsole { member, name: name.clone(), rights: rights.clone(), at_ms: now });
        if let Err(e) = self.store.save_paired(&self.paired) {
            log::error!("registre des consoles impossible à écrire : {e:#}");
        }
        self.audit(&format!("Console appairée ({})", rights_text(&rights)), &name, now);
        self.notice(format!("{name} a rejoint l'établissement"), Some(format!("Rôles : {}. Version {}.", rights_text(&rights), req.version)), false);
        Some(PairStep::Grant { sealed })
    }

    /// Adresses du relais de l'établissement : celles du relais intégré,
    /// ou celles qu'une console jointe connaît.
    pub(super) fn relay_addresses(&self) -> Vec<String> {
        if self.relay.running {
            self.relay.addresses.iter().map(|a| format!("{a}:{}", self.relay.port)).collect()
        } else {
            self.relays.clone()
        }
    }

    /// Retire une console de l'établissement (PAIR-5) : la liste signée
    /// part au relais, qui la déconnecte et la refuse ensuite.
    pub fn revoke_console(&mut self, member: &str, now: u64) -> Result<()> {
        let etab = self.key_holder()?;
        ensure!(Some(member) != self.profile.as_ref().map(|p| p.console.credential.cert.member.as_str()), "Cette console ne peut pas se retirer elle-même.");
        ensure!(!self.revocations.as_ref().is_some_and(|r| r.contains(member)), "Cette console est déjà retirée.");
        let r = etab.revoke(self.revocations.as_ref(), member);
        let name = self.console_name(member);
        self.keep_revocations(r.clone());
        self.send_raw(FromConsole::Revoke { revocations: serde_json::to_string(&r)? });
        self.audit("Console retirée de l'établissement", &name, now);
        Ok(())
    }

    /// Liste des consoles retirées reçue du relais : gardée si elle est
    /// signée par l'établissement et plus récente (PAIR-5).
    pub(super) fn revoked(&mut self, text: &str) {
        let Some(trust) = &self.trust else { return };
        match serde_json::from_str::<Revocations>(text).map_err(anyhow::Error::from).and_then(|r| r.verify(trust).map(|_| r)) {
            Ok(r) if self.revocations.as_ref().is_none_or(|c| c.serial < r.serial) => self.keep_revocations(r),
            Ok(_) => {}
            Err(e) => log::warn!("liste de retraits écartée : {e:#}"),
        }
    }

    fn keep_revocations(&mut self, r: Revocations) {
        if let Err(e) = self.store.save_revocations(&r) {
            log::error!("liste des retraits impossible à écrire : {e:#}");
        }
        self.revocations = Some(r);
    }

    pub(super) fn console_name(&self, member: &str) -> String {
        self.consoles
            .iter()
            .find(|c| c.member == member)
            .map(|c| c.name.clone())
            .or_else(|| self.paired.iter().find(|c| c.member == member).map(|c| c.name.clone()))
            .unwrap_or_else(|| member.to_string())
    }

    /// Nouvelle console : rejoint l'établissement avec ce que la console
    /// qui l'a appairée a accordé (PAIR-2, PAIR-10), et le relais par
    /// lequel l'appairage est passé (RELAIS-7).
    pub fn join_establishment(&mut self, grant: PairGrant, secret: String, teacher: &str, relay: &str, now: u64) -> Result<()> {
        ensure!(!self.is_set_up(), "Cette console fait déjà partie d'un établissement.");
        let trust = Trust::new(grant.etab.clone())?;
        let console = Identity::from_file(&IdentityFile { credential: grant.credential, secret })?;
        console.credential.verify(&trust)?;
        let etab = match grant.establishment {
            Some(f) => {
                ensure!(f.public == grant.etab, "Clé d'établissement sans rapport avec l'établissement.");
                Some(Establishment::from_file(&f)?)
            }
            None => None,
        };
        let extra: Extra = serde_json::from_value(grant.extra).unwrap_or_default();
        let mut relays = vec![relay.to_string()];
        relays.extend(grant.relays.into_iter().filter(|r| r != relay));
        if let Some(e) = &etab {
            self.store.save_establishment(&e.to_file())?;
        }
        let profile = Profile { teacher: teacher.trim().into(), console: console.to_file(), relay: None, etab: Some(grant.etab.clone()) };
        self.store.save_profile(&profile)?;
        self.store.save_relays(&relays)?;
        self.relays = relays;
        self.etab = etab;
        self.profile = Some(profile);
        if let Some(c) = extra.config {
            match config::Configuration::read(&c, &trust) {
                Ok(body) => self.adopt(c, body),
                Err(e) => log::warn!("configuration reçue à l'appairage écartée : {e:#}"),
            }
        }
        self.trust = Some(trust);
        self.audit(&format!("Établissement rejoint ({})", rights_text(self.rights())), &grant.etab.name, now);
        Ok(())
    }

    /// Identité de cette console jointe, la confiance de l'établissement et
    /// les adresses connues de son relais.
    pub fn client_identity(&self) -> Option<(Identity, Trust, Vec<String>)> {
        if self.hosts_relay() {
            return None;
        }
        let me = Identity::from_file(&self.profile.as_ref()?.console).ok()?;
        Some((me, self.trust.clone()?, self.relays.clone()))
    }

    /// Console jointe : reliée au relais `addr`, qui passe en tête des
    /// adresses essayées (DECOUV-1).
    pub fn relay_joined(&mut self, addr: &str, link: Box<dyn Link>) {
        self.relays.retain(|a| a != addr);
        self.relays.insert(0, addr.to_string());
        if let Err(e) = self.store.save_relays(&self.relays) {
            log::warn!("adresse du relais impossible à enregistrer : {e:#}");
        }
        self.relay.joined = Some(addr.to_string());
        self.relay.error = None;
        self.relay_newer = false;
        self.attach(link);
    }

    /// Console jointe : version du protocole du relais qui l'a admise. Plus
    /// récente, la console n'est là que pour sa mise à jour (MAJ-10) ; dans
    /// tous les cas, une mise à jour en cours reprend.
    pub fn relay_protocol(&mut self, protocol: u16, now: u64) {
        self.relay_newer = protocol > PROTOCOL_VERSION;
        self.self_update_connected(now);
    }

    /// Console jointe : liaison au relais perdue, ou refusée avec ce motif.
    /// Les postes ne sont plus connus jusqu'au retour.
    pub fn relay_lost(&mut self, error: Option<String>) {
        self.link = None;
        self.relay.joined = None;
        self.relay.error = error;
        self.relay_newer = false;
        self.online.clear();
        self.consoles.clear();
        self.pairing = None;
        // Les demandes en route n'auront pas de réponse (RECONF-7).
        self.edits.clear();
        self.awaited_room = None;
    }

    pub(super) fn consoles_view(&self) -> ConsolesView {
        let me = self.profile.as_ref().map(|p| p.console.credential.cert.clone());
        let mut rows: Vec<ConsoleRow> = Vec::new();
        let mut add = |member: &str, name: &str, rights: &[Right], at: Option<u64>| {
            if let Some(r) = rows.iter_mut().find(|r| r.member == member) {
                r.paired_at_ms = r.paired_at_ms.or(at);
                return;
            }
            rows.push(ConsoleRow {
                member: member.into(),
                name: name.into(),
                rights: rights.to_vec(),
                me: me.as_ref().is_some_and(|c| c.member == member),
                connected: false,
                paired_at_ms: at,
                revoked: false,
                version: None,
                update: None,
                update_warning: false,
            });
        };
        if let Some(c) = &me {
            add(&c.member, &self.profile.as_ref().map(|p| p.teacher.clone()).unwrap_or_default(), &c.rights, None);
        }
        for c in &self.consoles {
            add(&c.member, &c.name, &c.rights, None);
        }
        for c in &self.paired {
            add(&c.member, &c.name, &c.rights, Some(c.at_ms));
        }
        for m in self.revocations.iter().flat_map(|r| &r.members) {
            add(m, m, &[], None);
        }
        for r in &mut rows {
            r.connected = r.me || self.consoles.iter().any(|c| c.member == r.member);
            r.revoked = self.revocations.as_ref().is_some_and(|x| x.contains(&r.member));
            r.version = if r.me { Some(CONSOLE_VERSION.into()) } else { self.consoles.iter().find(|c| c.member == r.member && !c.version.is_empty()).map(|c| c.version.clone()) };
            if let Some((text, warning)) = self.console_update_text(&r.member).filter(|_| !r.me) {
                r.update = Some(text);
                r.update_warning = warning;
            }
        }
        ConsolesView {
            holds_key: self.holds_key(),
            pairing: self.pairing.as_ref().map(|p| PairingView { code: p.code.clone(), rights: p.rights.clone(), expires_ms: p.expires_ms, addresses: self.relay_addresses(), failures: p.failures }),
            consoles: rows,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use super::*;

    #[test]
    fn a_code_grants_its_roles_once() {
        let (mut e, rec, _) = engine();
        let code = e.start_pairing(&[Right::Teacher], T0).unwrap();
        assert!(matches!(rec.raw().pop(), Some(FromConsole::PairWindow { open: true })));
        assert_eq!(e.view().consoles.unwrap().pairing.unwrap().code, code);

        let (grant, secret) = pair(&mut e, &rec, &code, 1).unwrap();
        assert!(grant.establishment.is_none(), "le rôle enseignant ne donne pas la clé");
        let v = e.view().consoles.unwrap();
        assert!(v.pairing.is_none(), "un code ne sert qu'une fois");
        let row = v.consoles.iter().find(|c| c.name == "Mme Martin").unwrap();
        assert_eq!((row.rights.clone(), row.paired_at_ms), (vec![Right::Teacher], Some(T0 + 1000)));
        assert_eq!(e.take_notices().pop().unwrap().text, "Mme Martin a rejoint l'établissement");
        assert_eq!(e.view().audit.unwrap()[0].action, "Console appairée (enseignant)");
        assert!(pair(&mut e, &rec, &code, 2).unwrap_err().contains("incorrect ou expiré"));

        // La nouvelle console rejoint l'établissement, avec les salles, sans
        // relais intégré ni clé (RELAIS-7, PAIR-10).
        let (mut joined, _, _) = blank_engine();
        joined.join_establishment(grant, secret, "Mme Martin", "192.168.1.20:47824", T0).unwrap();
        assert!(joined.is_set_up() && !joined.hosts_relay() && !joined.holds_key());
        assert_eq!(joined.rights(), &[Right::Teacher]);
        assert_eq!(joined.view().room.unwrap().name, "B204");
        let (_, trust, relays) = joined.client_identity().unwrap();
        assert_eq!((trust.etab_id(), relays[0].as_str()), (e.trust.as_ref().unwrap().etab_id(), "192.168.1.20:47824"));
        assert!(joined.view().consoles.is_none(), "rôle enseignant : pas de liste des consoles");
        assert!(joined.package(&joined.room.clone().unwrap()).is_err(), "sans la clé, pas de paquet");
        // Elle se retrouve après un redémarrage.
        let again = Engine::new(Store::new(joined.store.dir.clone()), T0).unwrap();
        assert!(again.is_set_up() && again.client_identity().is_some());
    }

    #[test]
    fn three_wrong_codes_cancel_the_pairing() {
        let (mut e, rec, _) = engine();
        let code = e.start_pairing(&[Right::Teacher, Right::Establishment], T0).unwrap();
        let wrong = if code.starts_with('A') { "BBBB-BBBB" } else { "AAAA-AAAA" };
        for i in 0..2 {
            assert!(pair(&mut e, &rec, wrong, i).unwrap_err().contains("incorrect"));
            assert!(e.view().consoles.unwrap().pairing.is_some());
        }
        assert!(pair(&mut e, &rec, wrong, 3).is_err());
        assert!(e.view().consoles.unwrap().pairing.is_none());
        assert!(pair(&mut e, &rec, &code, 4).is_err(), "le bon code ne sert plus");
    }

    #[test]
    fn the_establishment_role_hands_over_the_key_and_codes_expire() {
        let (mut e, rec, _) = engine();
        let code = e.start_pairing(&[Right::Teacher, Right::Establishment], T0).unwrap();
        let (grant, secret) = pair(&mut e, &rec, &code, 1).unwrap();
        let (mut joined, jrec, _) = blank_engine();
        joined.join_establishment(grant, secret, "Mme Martin", "10.0.0.1:47824", T0).unwrap();
        assert!(joined.holds_key() && !joined.hosts_relay());
        joined.attach(Box::new(jrec.clone()));
        assert!(joined.start_pairing(&[Right::Teacher], T0).is_ok(), "elle appaire à son tour");

        // Un code non utilisé expire au bout de dix minutes (PAIR-7).
        e.start_pairing(&[Right::Teacher], T0).unwrap();
        e.tick(T0 + pairing::CODE_TTL_MS - 1);
        assert!(e.view().consoles.unwrap().pairing.is_some());
        e.tick(T0 + pairing::CODE_TTL_MS);
        assert!(e.view().consoles.unwrap().pairing.is_none());
        assert!(pair(&mut e, &rec, &code, 9).is_err());
    }

    #[test]
    fn only_a_key_holder_with_the_establishment_role_pairs_and_revokes() {
        let (mut e, rec, _) = engine();
        let code = e.start_pairing(&[Right::Teacher, Right::Technician], T0).unwrap();
        let (grant, secret) = pair(&mut e, &rec, &code, 1).unwrap();
        let member = grant.credential.cert.member.clone();
        let (mut tech, trec, _) = blank_engine();
        tech.join_establishment(grant, secret, "M. Petit", "10.0.0.1:47824", T0).unwrap();
        tech.attach(Box::new(trec.clone()));
        assert!(tech.start_pairing(&[Right::Teacher], T0).unwrap_err().to_string().contains("rôle établissement"));
        assert!(tech.revoke_console(&member, T0).is_err());

        // Retrait : la liste signée part au relais, et la console apparaît
        // retirée ; le relais la renvoie aux autres consoles.
        rec.raw();
        e.revoke_console(&member, T0).unwrap();
        let Some(FromConsole::Revoke { revocations }) = rec.raw().pop() else { panic!("liste attendue") };
        let row = e.view().consoles.unwrap().consoles.into_iter().find(|c| c.member == member).unwrap();
        assert!(row.revoked && row.name == "Mme Martin", "nom donné à l'appairage");
        assert!(e.revoke_console(&member, T0).is_err(), "déjà retirée");
        assert!(e.revoke_console(&e.profile.clone().unwrap().console.credential.cert.member, T0).is_err());
        tech.handle(ToConsole::Revoked { revocations: revocations.clone() }, T0);
        assert!(tech.revocations.as_ref().unwrap().contains(&member));
        let again = Engine::new(Store::new(e.store.dir.clone()), T0).unwrap();
        assert_eq!(again.relay_setup().unwrap().revocations.unwrap().serial, 1);
        assert!(e.view().audit.unwrap()[0].action.contains("Console retirée"));
    }
}
