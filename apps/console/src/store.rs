//! Fichiers de la console, dans [`surveo_platform::data_dir`] :
//!
//! | Fichier | Contenu |
//! |---|---|
//! | `etablissement.json` | clé d'établissement (secret, CONF-1), si la console la détient (PAIR-10) |
//! | `console.json` | enseignant, identités de la console et du relais intégré (secret) ; une console appairée n'a pas de relais intégré (RELAIS-7) |
//! | `consoles.json` | consoles appairées par celle-ci (PAIR-11) |
//! | `retraits.json` | consoles retirées, liste signée par l'établissement (PAIR-5) |
//! | `relais.json` | console jointe : adresses du relais de l'établissement, la dernière jointe d'abord (DECOUV-1) |
//! | `configuration.json` | configuration de l'établissement, signée par sa clé : salles, postes et plans (SALLE-2, SALLE-3), listes communes (RECONF-6, RECONF-8) ; la plus récente reçue, pour une console jointe |
//! | `salles.json` | salles d'une version d'avant la tranche 7, reprises une fois dans la configuration |
//! | `seance.json` | séance ouverte, ses restrictions, sa pédagogie et ses conversations, pour la reprendre si la console redémarre ; effacé à la clôture (CHAT-6) |
//! | `listes.json` | listes de sites et d'applications de l'enseignant (WEB-4, APP-4) |
//! | `journal.jsonl` | journal d'audit : restrictions appliquées (MAIT-4), séances, déploiement et mises à jour (AUDIT-1), une entrée par ligne |
//! | `mises-a-jour.json` | réglage des mises à jour des postes : automatiques ou figées (MAJ-5) |
//! | `bibliotheque.json` | modèles de TP, sondages et messages prédéfinis de l'enseignant (MODELE-3, SONDAGE-6, MSG-4) |
//! | `fichiers/` | fichiers joints et distribués, nommés par leur empreinte SHA-256 |
//! | `rendus.json` | rendus reçus par séance, et où ils sont rangés (RENDU-6) |
//! | `reception/` | rendus en cours de réception |
//!
//! Les rendus eux-mêmes sont rangés dans le dossier des rendus
//! ([`Store::rendus`]), que l'enseignant ouvre depuis la console.

use crate::library::Library;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use surveo_identity::{load_json, save_json, EstablishmentFile, EtabPublic, IdentityFile, Revocations, SignedConfig};
use surveo_protocol::{FileOffer, FileRef, MessageInfo, MemberId, Right, RoomId, SessionId, Step, WebPolicy};

/// Ce que la console sait d'elle-même.
#[derive(Serialize, Deserialize, Clone)]
pub struct Profile {
    /// Nom affiché aux élèves par l'indicateur de séance (REJ-4).
    pub teacher: String,
    pub console: IdentityFile,
    /// Identité du relais intégré ; aucune pour une console appairée, qui
    /// se joint au relais de l'établissement (RELAIS-7).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<IdentityFile>,
    /// Partie publique de l'établissement, pour une console qui n'en
    /// détient pas la clé ; sinon elle vient de `etablissement.json`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etab: Option<EtabPublic>,
}

/// Console appairée par celle-ci (PAIR-11).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PairedConsole {
    pub member: MemberId,
    pub name: String,
    pub rights: Vec<Right>,
    pub at_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, ts_rs::TS)]
#[ts(export)]
pub struct Pos {
    pub col: u8,
    pub row: u8,
}

/// Un poste connu d'une salle. Son numéro est celui de sa tuile, affiché
/// aussi sur le poste par « identifier » (SALLE-4).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Station {
    pub member: MemberId,
    pub number: u16,
    pub label: String,
    /// Place sur le plan ; aucune : « poste à placer » (SALLE-3).
    pub pos: Option<Pos>,
    /// Version de l'agent à sa dernière connexion (MAJ-8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// Une salle et son plan (SALLE-2) : une grille de `cols` × `rows` places.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Room {
    pub id: RoomId,
    pub name: String,
    pub cols: u8,
    pub rows: u8,
    pub stations: Vec<Station>,
}

/// Valeur d'une restriction pour toute la salle, et pour les postes d'une
/// sélection (IMPL.md, 2.2) : un poste qui rejoint la séance plus tard
/// reçoit la valeur de la salle.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Layer<T> {
    pub all: T,
    #[serde(default)]
    pub some: BTreeMap<MemberId, T>,
}

impl<T: Clone + PartialEq> Layer<T> {
    pub fn get(&self, member: &str) -> &T {
        self.some.get(member).unwrap_or(&self.all)
    }

    /// Sans poste désigné, toute la salle.
    pub fn set(&mut self, members: &[MemberId], v: T) {
        if members.is_empty() {
            self.all = v;
            self.some.clear();
            return;
        }
        for m in members {
            if v == self.all {
                self.some.remove(m);
            } else {
                self.some.insert(m.clone(), v.clone());
            }
        }
    }
}

/// Mode examen de la séance (SPEC.md, EXAM-1 à EXAM-3).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ExamState {
    pub end_ms: u64,
    /// Liste d'autorisation de l'examen, vide par défaut (EXAM-2).
    pub sites: Vec<String>,
}

/// Restrictions de la séance (SPEC.md, chap. 2).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionRestrictions {
    /// Message de l'écran en pause (ECRAN-2).
    pub pause: Layer<Option<String>>,
    pub web: Layer<Option<WebPolicy>>,
    /// Applications interdites (APP-2).
    pub apps: Layer<Vec<String>>,
    pub exam: Option<ExamState>,
}

/// Liste de sites réutilisable (WEB-4).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, ts_rs::TS)]
#[ts(export)]
pub struct SiteList {
    pub name: String,
    pub sites: Vec<String>,
}

/// Liste d'applications interdites réutilisable (APP-4).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, ts_rs::TS)]
#[ts(export)]
pub struct AppList {
    pub name: String,
    pub apps: Vec<String>,
}

/// Listes de l'enseignant, qui le suivent d'une salle à l'autre (WEB-4,
/// APP-4).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, ts_rs::TS)]
#[ts(export)]
pub struct Lists {
    pub sites: Vec<SiteList>,
    pub apps: Vec<AppList>,
}

/// Une entrée du journal d'audit (AUDIT-2, MAIT-4) : qui, quoi, quand,
/// où ; jamais le contenu des échanges (AUDITC-2).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct JournalEntry {
    pub at_ms: u64,
    /// Nom de l'enseignant ou du référent de la console.
    pub teacher: String,
    /// Salle de la séance, s'il y en a une.
    #[serde(default)]
    pub room: String,
    #[serde(default)]
    pub session: SessionId,
    /// Toute la salle, les postes visés, ou ce sur quoi porte l'action.
    pub target: String,
    pub action: String,
}

/// Réglage des mises à jour des postes (MAJ-5).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UpdatePolicy {
    /// Automatiques : chaque poste se met à jour hors séance. Sinon les
    /// versions sont figées, jusqu'à ce que le référent en décide.
    pub auto: bool,
    /// Version dont le référent a décidé l'installation, versions figées.
    #[serde(default)]
    pub approved: Option<String>,
}

impl Default for UpdatePolicy {
    fn default() -> Self {
        Self { auto: true, approved: None }
    }
}

/// TP lancé dans la séance : une copie du modèle (TP-1).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct TpRun {
    pub id: String,
    /// Modèle d'origine, pour dire lequel est en cours.
    pub model: String,
    pub title: String,
    pub steps: Vec<Step>,
    pub expected: u32,
    /// Fichiers joints, distribués avec le TP (DISTRIB-5).
    pub files: Vec<FileOffer>,
    pub launched_at_ms: u64,
}

/// Fichier distribué dans la séance (DISTRIB-1).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Distribution {
    pub file: FileOffer,
    /// Postes visés ; aucun : toute la séance, y compris les postes qui la
    /// rejoignent plus tard (DISTRIB-4).
    pub to: Option<BTreeSet<MemberId>>,
    pub at_ms: u64,
}

/// Sondage de la séance (SONDAGE-2 à SONDAGE-5) ; un seul à la fois.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PollRun {
    pub id: String,
    pub question: String,
    pub options: Vec<String>,
    pub multiple: bool,
    pub to: Option<BTreeSet<MemberId>>,
    pub open: bool,
    pub closes_at_ms: Option<u64>,
    /// Résultats montrés aux élèves, sans nom (SONDAGE-5).
    pub shown: bool,
    pub answers: BTreeMap<MemberId, Vec<u16>>,
}

/// Message envoyé dans la séance (MSG-1), avec les postes qui ne l'ont
/// pas encore reçu : il leur est renvoyé à leur retour (MSG-5).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SentMessage {
    pub info: MessageInfo,
    pub at_ms: u64,
    pub waiting: BTreeSet<MemberId>,
}

/// Ligne de conversation (CHAT-1, CHAT-3).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ChatEntry {
    pub id: String,
    /// Conversation du poste ; aucun : écrite à toute la séance.
    pub member: Option<MemberId>,
    pub teacher: bool,
    /// Message affiché au premier plan (MSG-2).
    #[serde(default)]
    pub message: bool,
    pub text: String,
    #[serde(default)]
    pub file: Option<FileRef>,
    /// Ligne de l'enseignant écrite par une console jointe, sous ce nom
    /// (MULTI-9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    pub at_ms: u64,
}

/// Demande d'aide en attente, dans l'ordre d'arrivée (AIDE-2).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct HelpRequest {
    pub id: String,
    pub member: MemberId,
    pub at_ms: u64,
}

/// Zone de l'écran diffusée, en fractions de sa largeur et de sa hauteur
/// (DIFF-1 ; SPEC.md, 4.9).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, ts_rs::TS)]
#[ts(export)]
pub struct Zone {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Diffusion d'écran en cours (DIFF-1, DIFF-3) ; une seule à la fois.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CastRun {
    pub id: String,
    /// Poste dont l'écran est diffusé ; aucun : l'écran de l'enseignant.
    pub source: Option<MemberId>,
    /// Postes visés ; aucun : toute la séance, y compris les postes qui la
    /// rejoignent plus tard.
    pub to: Option<BTreeSet<MemberId>>,
    /// Partie de l'écran de l'enseignant diffusée.
    #[serde(default)]
    pub zone: Option<Zone>,
    pub at_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Session {
    pub id: SessionId,
    pub room: RoomId,
    pub teacher: String,
    pub opened_at_ms: u64,
    /// Heure de fin prévue (SEANCE-1, SEANCE-3).
    pub end_ms: u64,
    /// L'enseignant affiche les écrans (AFF-4).
    pub screens: bool,
    /// L'enseignant a coupé le repérage des jeux pour la séance (CLASS-9).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub games_off: bool,
    /// Postes entrés dans la séance, pour le récapitulatif de clôture
    /// (RESTR-5).
    pub members: BTreeSet<MemberId>,
    #[serde(default)]
    pub restrictions: SessionRestrictions,
    /// TP lancés, et celui de chaque poste (TP-1, TP-4).
    #[serde(default)]
    pub tps: Vec<TpRun>,
    #[serde(default)]
    pub tp: Layer<Option<String>>,
    #[serde(default)]
    pub files: Vec<Distribution>,
    #[serde(default)]
    pub poll: Option<PollRun>,
    /// Messages qui attendent encore d'être remis (MSG-5).
    #[serde(default)]
    pub messages: Vec<SentMessage>,
    /// Conversations de la séance (CHAT-1, CHAT-6).
    #[serde(default)]
    pub chat: Vec<ChatEntry>,
    /// File des demandes d'aide (AIDE-2), et celles déjà traitées
    /// (AIDE-3).
    #[serde(default)]
    pub help: Vec<HelpRequest>,
    #[serde(default)]
    pub help_taken: BTreeSet<String>,
    #[serde(default)]
    pub cast: Option<CastRun>,
}

/// Rendus reçus, par séance : de quoi ranger un rendu qui arrive après
/// la séance (RENDU-3, RENDU-8), le reconnaître s'il est proposé de
/// nouveau, et compter ceux de chaque poste (TP-8).
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Archive {
    pub sessions: Vec<ArchivedSession>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ArchivedSession {
    pub id: SessionId,
    /// Dossier de la séance dans le dossier des rendus.
    pub folder: String,
    /// TP lancés : titre, et dossier une fois le premier rendu arrivé.
    pub tps: BTreeMap<String, ArchivedTp>,
    /// Dossier de chaque poste, fixé à son premier rendu.
    pub stations: BTreeMap<MemberId, String>,
    pub rendus: Vec<ReceivedRendu>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ArchivedTp {
    pub title: String,
    pub folder: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ReceivedRendu {
    pub id: String,
    pub member: MemberId,
    pub tp: String,
    pub name: String,
    pub at_ms: u64,
}

pub struct Store {
    pub dir: PathBuf,
    /// Dossier des rendus : par séance, puis par TP, puis par poste
    /// (RENDU-6).
    pub rendus: PathBuf,
}

impl Store {
    /// Les rendus sont rangés dans `dir/rendus` ; l'application les met
    /// dans les Documents de l'enseignant ([`Store::with_rendus`]).
    pub fn new(dir: PathBuf) -> Self {
        let rendus = dir.join("rendus");
        Self { dir, rendus }
    }

    pub fn with_rendus(dir: PathBuf, rendus: PathBuf) -> Self {
        Self { dir, rendus }
    }

    pub fn establishment(&self) -> Option<EstablishmentFile> {
        load_json(&self.dir.join("etablissement.json")).ok()
    }

    pub fn save_establishment(&self, e: &EstablishmentFile) -> Result<()> {
        save_json(&self.dir.join("etablissement.json"), e, true)
    }

    pub fn profile(&self) -> Option<Profile> {
        load_json(&self.dir.join("console.json")).ok()
    }

    pub fn save_profile(&self, p: &Profile) -> Result<()> {
        save_json(&self.dir.join("console.json"), p, true)
    }

    pub fn paired(&self) -> Vec<PairedConsole> {
        load_json(&self.dir.join("consoles.json")).unwrap_or_default()
    }

    pub fn save_paired(&self, c: &[PairedConsole]) -> Result<()> {
        save_json(&self.dir.join("consoles.json"), &c, false)
    }

    pub fn revocations(&self) -> Option<Revocations> {
        load_json(&self.dir.join("retraits.json")).ok()
    }

    pub fn save_revocations(&self, r: &Revocations) -> Result<()> {
        save_json(&self.dir.join("retraits.json"), r, false)
    }

    /// Adresses du relais de l'établissement, pour une console jointe.
    pub fn relays(&self) -> Vec<String> {
        load_json(&self.dir.join("relais.json")).unwrap_or_default()
    }

    pub fn save_relays(&self, r: &[String]) -> Result<()> {
        save_json(&self.dir.join("relais.json"), &r, false)
    }

    /// Salles d'une version précédente, reprises dans la configuration.
    pub fn rooms(&self) -> Vec<Room> {
        load_json(&self.dir.join("salles.json")).unwrap_or_default()
    }

    pub fn config(&self) -> Option<SignedConfig> {
        load_json(&self.dir.join("configuration.json")).ok()
    }

    pub fn save_config(&self, c: &SignedConfig) -> Result<()> {
        save_json(&self.dir.join("configuration.json"), c, false)
    }

    pub fn lists(&self) -> Lists {
        load_json(&self.dir.join("listes.json")).unwrap_or_default()
    }

    pub fn save_lists(&self, l: &Lists) -> Result<()> {
        save_json(&self.dir.join("listes.json"), l, false)
    }

    /// Ajoute une entrée au journal d'audit (AUDIT-1, MAIT-4).
    pub fn append_journal(&self, e: &JournalEntry) -> Result<()> {
        use std::io::Write;
        std::fs::create_dir_all(&self.dir)?;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join("journal.jsonl"))?;
        writeln!(f, "{}", serde_json::to_string(e)?)?;
        Ok(())
    }

    /// Tout le journal d'audit, dans l'ordre ; une ligne illisible est
    /// sautée.
    pub fn journal(&self) -> Vec<JournalEntry> {
        let text = std::fs::read_to_string(self.dir.join("journal.jsonl")).unwrap_or_default();
        text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
    }

    pub fn update_policy(&self) -> UpdatePolicy {
        load_json(&self.dir.join("mises-a-jour.json")).unwrap_or_default()
    }

    pub fn save_update_policy(&self, p: &UpdatePolicy) -> Result<()> {
        save_json(&self.dir.join("mises-a-jour.json"), p, false)
    }

    pub fn library(&self) -> Library {
        load_json(&self.dir.join("bibliotheque.json")).unwrap_or_default()
    }

    pub fn save_library(&self, l: &Library) -> Result<()> {
        save_json(&self.dir.join("bibliotheque.json"), l, false)
    }

    pub fn archive(&self) -> Archive {
        load_json(&self.dir.join("rendus.json")).unwrap_or_default()
    }

    pub fn save_archive(&self, a: &Archive) -> Result<()> {
        save_json(&self.dir.join("rendus.json"), a, false)
    }

    /// Fichier du magasin, nommé par son empreinte.
    pub fn blob(&self, sha256: &str) -> PathBuf {
        self.dir.join("fichiers").join(sha256)
    }

    /// Range une copie de `src` dans le magasin ; rend sa taille et son
    /// empreinte.
    pub fn put_blob(&self, src: &Path) -> Result<(u64, String)> {
        let tmp = self.dir.join("fichiers").join(format!("ajout-{}", surveo_identity::random_id()));
        let (size, sha) = surveo_platform::files::copy_hashed(src, &tmp)?;
        std::fs::rename(&tmp, self.blob(&sha)).context("rangement du fichier")?;
        Ok((size, sha))
    }

    pub fn put_blob_bytes(&self, data: &[u8]) -> Result<(u64, String)> {
        let sha = surveo_platform::files::sha256_hex(data);
        let path = self.blob(&sha);
        if !path.exists() {
            std::fs::create_dir_all(self.dir.join("fichiers"))?;
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, data)?;
            std::fs::rename(&tmp, &path)?;
        }
        Ok((data.len() as u64, sha))
    }

    /// Retire du magasin les fichiers que plus rien ne désigne.
    pub fn sweep_blobs(&self, keep: &BTreeSet<String>) {
        let Ok(entries) = std::fs::read_dir(self.dir.join("fichiers")) else { return };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !keep.contains(&name) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    pub fn session(&self) -> Option<Session> {
        load_json(&self.dir.join("seance.json")).ok()
    }

    pub fn save_session(&self, s: Option<&Session>) -> Result<()> {
        let path = self.dir.join("seance.json");
        match s {
            Some(s) => save_json(&path, s, false),
            None => {
                let _ = std::fs::remove_file(path);
                Ok(())
            }
        }
    }
}
