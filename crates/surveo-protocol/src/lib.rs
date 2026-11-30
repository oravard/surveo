//! Messages échangés entre agents, consoles et relais (IMPL.md,
//! « Protocole »).
//!
//! Deux sortes de trames circulent sur une connexion authentifiée :
//! - des **messages de contrôle** en JSON (trames texte) ;
//! - des **trames binaires** pour le volumineux (miniatures, morceaux de
//!   fichier, images d'une diffusion), préfixées par leur nature et, entre
//!   consoles et relais, par le poste d'origine ou les postes de
//!   destination.
//!
//! Le relais connaît le rôle de chaque pair depuis l'authentification :
//! un agent envoie des [`AgentMsg`], une console des [`FromConsole`] ;
//! le relais remet aux agents des [`ToAgent`] et aux consoles des
//! [`ToConsole`].
//!
//! **Formes figées depuis le protocole 5** : un poste d'une version plus
//! ancienne se connecte encore pour recevoir sa mise à jour (SPEC.md,
//! MAJ-6 ; IMPL.md, 7.5). Ce qu'il échange alors ne doit jamais changer
//! de forme : l'authentification (`surveo-net`), [`ToAgent::Command`],
//! [`Command::Update`] et [`UpdateOffer`], [`AgentMsg::Ack`],
//! [`AgentMsg::Fetch`], [`AgentMsg::Updating`], les trames
//! [`BinKind::Chunk`]. On peut y ajouter des champs facultatifs, jamais
//! en retirer ni en renommer.
//!
//! **Formes figées depuis le protocole 10**, de même pour une console
//! jointe d'une version plus ancienne (SPEC.md, MAJ-10 ; IMPL.md, 7.7) :
//! [`ConsoleInfo`], [`FromConsole::Update`], [`ToConsole::Update`] et
//! [`ConsoleUpdate`], les trames [`BinKind::Chunk`] entre consoles.

use serde::{Deserialize, Serialize};

/// Version du protocole, échangée à l'authentification. Un poste d'une
/// version plus ancienne, à partir de [`MIN_UPDATABLE_PROTOCOL`], est
/// accepté pour sa seule mise à jour ; tout autre écart est refusé avec un
/// motif explicite.
pub const PROTOCOL_VERSION: u16 = 12;

/// Plus ancienne version du protocole qu'une console sait mettre à jour :
/// la première dont l'agent sait recevoir une mise à jour.
pub const MIN_UPDATABLE_PROTOCOL: u16 = 5;

/// Plus ancienne version du protocole d'une console jointe que la console
/// qui porte le relais sait mettre à jour : la première console qui sait
/// recevoir une mise à jour (MAJ-10).
pub const MIN_UPDATABLE_CONSOLE_PROTOCOL: u16 = 10;

/// Taille d'un morceau de fichier. Le destinataire tire les morceaux un
/// par un et redemande celui qui se perd (IMPL.md, 3.1).
pub const CHUNK_SIZE: u32 = 256 * 1024;

/// Taille maximale d'un rendu (SPEC.md, RENDU-7 ; proposition d'IMPL.md,
/// 3.1).
pub const MAX_RENDU_BYTES: u64 = 50_000_000;

/// Taille maximale d'un fichier distribué ou joint à un TP.
pub const MAX_FILE_BYTES: u64 = 200_000_000;

/// Longueur maximale d'une ligne de conversation, en caractères
/// (SPEC.md, CHAT-5 ; décision de l'utilisateur, 4.9).
pub const MAX_CHAT_CHARS: usize = 500;
/// L'élève écrit au plus [`CHAT_BURST`] messages par [`CHAT_WINDOW_MS`]
/// (CHAT-5).
pub const CHAT_BURST: usize = 5;
pub const CHAT_WINDOW_MS: u64 = 30_000;
/// Longueur maximale d'un message de l'enseignant (MSG-1).
pub const MAX_MESSAGE_CHARS: usize = 1000;

/// La console renouvelle la vue en grand ([`Command::Focus`]) à ce
/// rythme ; le poste l'abandonne sans nouvelle pendant [`FOCUS_LEASE_MS`].
pub const FOCUS_RENEW_MS: u64 = 3_000;
pub const FOCUS_LEASE_MS: u64 = 10_000;

/// Port UDP de la recherche du relais sur le réseau local (SPEC.md,
/// DECOUV-1, niveau 3).
pub const DISCOVERY_PORT: u16 = 47823;

/// Port TCP du relais, quand il est libre.
pub const RELAY_PORT: u16 = 47824;

/// Identifiant stable d'un membre (poste, console, relais), qui ne change
/// pas avec le nom ou l'adresse de l'ordinateur (SPEC.md, 1.1).
pub type MemberId = String;
pub type RoomId = String;
pub type SessionId = String;

/// Type de poste, fixé à l'installation (SPEC.md, INST-2).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum PosteKind {
    Salle,
    Personnel,
}

/// Mode de déploiement de l'agent (SPEC.md, MODE-1).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum DeployMode {
    SansAdmin,
    Etablissement,
}

/// Rôle d'une console (SPEC.md, ROLE-1), porté par son certificat : une
/// console en détient un ou plusieurs (ROLE-2).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum Right {
    /// Conduire les séances (chap. 1 à 4).
    Teacher,
    /// Référent de salle ou technicien : postes, déploiement, mises à
    /// jour (chap. 7).
    Technician,
    /// Établissement : journal d'audit, modules sensibles, conservation
    /// (chap. 8).
    Establishment,
}

impl Right {
    pub const ALL: [Right; 3] = [Right::Teacher, Right::Technician, Right::Establishment];

    /// Nom du rôle, tel que SPEC.md le donne.
    pub fn label(self) -> &'static str {
        match self {
            Right::Teacher => "enseignant",
            Right::Technician => "technicien",
            Right::Establishment => "établissement",
        }
    }
}

/// Ce qu'un agent dit de lui à l'authentification. Le nom d'ordinateur
/// n'est qu'un libellé (SPEC.md, 1.1).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AgentInfo {
    pub label: String,
    pub os: String,
    pub version: String,
    pub kind: PosteKind,
    pub mode: DeployMode,
    /// Système et processeur, `windows-x86_64`, `linux-x86_64` : ce qui
    /// choisit la mise à jour à lui envoyer (MAJ-1).
    #[serde(default)]
    pub platform: String,
}

/// Système et processeur de ce programme, au format de
/// [`AgentInfo::platform`].
pub fn this_platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Un agent connecté au relais. La salle vient de son certificat, signé
/// par l'établissement, et non de ce que l'agent déclare.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AgentPresence {
    pub member: MemberId,
    pub room: Option<RoomId>,
    pub info: AgentInfo,
    /// Version du protocole du poste. Plus ancienne que celle du relais :
    /// le poste n'est là que pour sa mise à jour (MAJ-6).
    #[serde(default)]
    pub protocol: u16,
}

impl AgentPresence {
    /// Le poste parle une version plus ancienne du protocole : il ne
    /// rejoint aucune séance tant qu'il n'est pas à jour (MAJ-6).
    pub fn outdated(&self) -> bool {
        self.protocol < PROTOCOL_VERSION
    }
}

/// Mise à jour proposée à un poste (MAJ-1, MAJ-2) : la description de la
/// version, signée par le projet Surveo, et le fichier à tirer. Le poste
/// vérifie la signature avant de rien télécharger ; un relais ne peut ni
/// la fabriquer ni la modifier. Forme figée (voir l'en-tête).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UpdateOffer {
    /// Description de la version, en JSON, telle qu'elle a été signée
    /// (`surveo_identity::release`).
    pub manifest: String,
    /// Signature Ed25519 de `manifest`, en hexadécimal.
    pub sig: String,
    /// Le programme, tiré morceau par morceau comme un fichier distribué.
    pub file: FileOffer,
}

/// Où en est la mise à jour d'un poste, qu'il annonce (MAJ-4).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum UpdateState {
    /// Téléchargée et vérifiée : elle s'installera à la fin de la séance.
    Ready,
    /// Le poste l'installe et redémarre.
    Installing,
    /// Arrivée abîmée ou impossible à installer.
    Failed { reason: String },
}

/// Compare deux versions `0.5.1` ; rend `None` si l'une est illisible.
pub fn version_cmp(a: &str, b: &str) -> Option<std::cmp::Ordering> {
    let parse = |s: &str| -> Option<Vec<u32>> { s.trim().split('.').map(|p| p.parse().ok()).collect() };
    Some(parse(a)?.cmp(&parse(b)?))
}

/// Séance à laquelle un poste est relié (SPEC.md, 1.4).
///
/// Les échéances sont des durées restantes, et non des heures : le poste
/// calcule son échéance sur sa propre horloge, ce qui le rend
/// insensible à un décalage d'horloge avec la console.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    pub id: SessionId,
    pub room: Option<RoomId>,
    /// Nom de l'enseignant, affiché par l'indicateur (REJ-4).
    pub teacher: String,
    /// Temps restant jusqu'à l'heure de fin prévue.
    pub remaining_ms: u64,
    /// Marge après l'heure de fin, au-delà de laquelle la séance se
    /// termine d'elle-même (SEANCE-6).
    pub margin_ms: u64,
    /// Noms des autres consoles jointes à la séance, que l'indicateur
    /// nomme aussi (SPEC.md, MULTI-9).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub with: Vec<String>,
    /// Repérage des jeux actif dans la séance (SPEC.md, CLASS-5, CLASS-9).
    /// Le poste n'analyse rien pendant un examen (CLASS-10).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub games: bool,
}

/// Filtrage web d'un poste (SPEC.md, WEB-1).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum WebPolicy {
    /// Seuls ces sites sont accessibles (liste d'autorisation).
    Allow { sites: Vec<String> },
    /// Ces sites sont bloqués, le reste est accessible (liste de blocage).
    Block { sites: Vec<String> },
    /// Aucun site accessible.
    All,
}

impl WebPolicy {
    /// Le site `host` est-il accessible ? Un site de la liste couvre aussi
    /// ses sous-domaines : `wikipedia.org` couvre `fr.wikipedia.org`.
    pub fn allows(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        let listed = |l: &[String]| l.iter().any(|d| host == *d || host.strip_suffix(d.as_str()).is_some_and(|p| p.ends_with('.')));
        match self {
            WebPolicy::Allow { sites } => listed(sites),
            WebPolicy::Block { sites } => !listed(sites),
            WebPolicy::All => false,
        }
    }
}

/// Ramène ce que l'enseignant écrit (« https://www.Wikipedia.org/wiki »)
/// au nom du site (« wikipedia.org ») ; rien si ce n'est pas un nom de
/// site.
pub fn normalize_site(s: &str) -> Option<String> {
    let s = s.trim().to_ascii_lowercase();
    let s = s.split_once("://").map_or(s.as_str(), |(_, r)| r);
    let s = s.split(['/', '?', '#']).next().unwrap_or("");
    let s = s.rsplit_once('@').map_or(s, |(_, h)| h);
    let s = s.split(':').next().unwrap_or("");
    let s = s.trim_start_matches("*.").trim_start_matches("www.").trim_end_matches('.');
    let ok = !s.is_empty() && s.contains('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
    ok.then(|| s.to_string())
}

/// Mode examen (SPEC.md, EXAM-1 à EXAM-3) : il a sa propre liste
/// d'autorisation, qui remplace le filtrage web du poste, et sa propre
/// échéance, en durée restante comme la séance.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Exam {
    pub remaining_ms: u64,
    pub sites: Vec<String>,
}

/// État complet des restrictions demandées à un poste (SPEC.md, chap. 2).
/// La console le renvoie à chaque changement et à chaque reconnexion ;
/// le poste applique la différence (IMPL.md, 2.2).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct Restrictions {
    /// Écran en pause, avec le message affiché (ECRAN-1, ECRAN-2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web: Option<WebPolicy>,
    /// Applications interdites, nommées par l'enseignant (APP-2, APP-3).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub banned_apps: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exam: Option<Exam>,
}

/// Une application ouverte sur un poste (APP-1). `id` la désigne pour la
/// fermer ; `name` est ce que l'enseignant et l'élève lisent.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct OpenApp {
    pub id: String,
    pub name: String,
}

/// Un fichier proposé à un pair, qui le tire morceau par morceau
/// ([`Command::Fetch`], [`AgentMsg::Fetch`], [`BinKind::Chunk`]).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct FileOffer {
    /// Identifiant de cet envoi : un même contenu envoyé deux fois donne
    /// deux fichiers (DISTRIB-2).
    pub id: String,
    pub name: String,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub size: u64,
    /// Empreinte SHA-256 du contenu, en hexadécimal, vérifiée à l'arrivée.
    pub sha256: String,
}

/// Ce qui se passe quand une étape dépasse sa durée (SPEC.md, MODELE-2).
/// L'aide de l'IA viendra avec le chapitre 5.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum Overrun {
    #[default]
    Nothing,
    /// Le panneau élève s'ouvre sur les consignes de l'étape.
    ShowInstructions,
}

/// Étape d'un TP (MODELE-2).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct Step {
    pub objective: String,
    /// Consignes en Markdown (titres, gras, listes, code).
    pub instructions: String,
    /// Durée indicative, en minutes ; zéro : sans durée.
    pub minutes: u32,
    pub overrun: Overrun,
}

/// TP lancé sur un poste (TP-1) : une copie du modèle, avec ses fichiers
/// joints (DISTRIB-5).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct TpInfo {
    pub id: String,
    pub title: String,
    pub steps: Vec<Step>,
    /// Nombre de rendus attendus, un repère (RENDU-4).
    pub expected: u32,
    pub files: Vec<FileOffer>,
}

/// Sondage tel qu'un poste le reçoit (SONDAGE-1 à SONDAGE-5).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PollInfo {
    pub id: String,
    pub question: String,
    pub options: Vec<String>,
    pub multiple: bool,
    /// Ouvert : l'élève répond et peut changer sa réponse ; clos : seuls
    /// les résultats montrés restent.
    pub open: bool,
    /// Temps restant avant la clôture, si une durée a été fixée.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closes_in_ms: Option<u64>,
    /// Réponse de ce poste connue de la console, pour un poste redémarré.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Vec<u16>>,
    /// Résultats montrés aux élèves : un compte par réponse, jamais de
    /// nom (SONDAGE-5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub results: Option<Vec<u32>>,
}

/// Avancement d'un poste dans son TP (TP-6 à TP-8), annoncé par le poste.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct TpProgress {
    pub tp: String,
    /// Étapes cochées par l'élève.
    pub done: Vec<u16>,
    /// L'étape en cours dépasse sa durée (TP-7).
    pub late: bool,
}

/// Rendu déposé par l'élève, que la console tire du poste (RENDU-1).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct RenduOffer {
    pub session: SessionId,
    pub tp: String,
    pub file: FileOffer,
}

/// Fichier distribué auquel renvoie un message (MSG-3) : le poste le
/// retrouve parmi ses fichiers reçus.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct FileRef {
    pub id: String,
    pub name: String,
}

/// Message de l'enseignant, affiché au premier plan chez l'élève (MSG-2).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct MessageInfo {
    pub id: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileRef>,
    /// Écrit par une console jointe, sous ce nom ; sinon par l'enseignant
    /// de la séance (MULTI-9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
}

/// Ligne de la conversation d'un poste avec l'enseignant (CHAT-1).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ChatLine {
    pub id: String,
    /// Écrite par l'enseignant ; sinon par l'élève du poste.
    pub teacher: bool,
    /// Écrite à toute la séance : annonce (CHAT-3), ou message envoyé à
    /// toute la salle.
    #[serde(default)]
    pub all: bool,
    /// Message affiché au premier plan (MSG-2), gardé dans la conversation.
    #[serde(default)]
    pub message: bool,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileRef>,
    /// Ligne de l'enseignant écrite par une console jointe, sous ce nom
    /// (MULTI-9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Ancienneté de la ligne : le poste en tire l'heure affichée sur sa
    /// propre horloge, comme pour la séance.
    pub age_ms: u64,
}

/// Où en est la demande d'aide d'un poste (AIDE-4).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum HelpState {
    /// En attente, au rang donné dans la file (AIDE-2).
    Waiting { rank: u32 },
    /// Marquée comme traitée par l'enseignant (AIDE-3).
    Taken,
}

/// Diffusion d'écran telle qu'un poste la connaît (DIFF-1 à DIFF-3).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CastInfo {
    pub id: String,
    /// Qui partage son écran : « M. Durand », « Le poste 07 » (DIFF-2).
    pub source: String,
    /// Ce poste est la source de la diffusion (DIFF-3) ; sinon, il la
    /// reçoit.
    pub send: bool,
}

/// Partage de l'écran d'un poste diffusé à la classe (DIFF-3, DIFF-4).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ShareState {
    #[default]
    Off,
    /// Poste personnel : l'accord de l'élève est demandé (DIFF-4).
    Asking,
    On,
    /// L'élève a refusé : rien n'est diffusé.
    Refused,
    Unavailable { reason: String },
}

/// Module de détection de harcèlement et de détresse proposé à un poste
/// (SPEC.md, SENS-13) : sa description, signée par le projet Surveo
/// (`surveo_identity::release::Module`), et les fichiers à tirer pour le
/// système du poste. Le poste vérifie la signature avant de rien tirer.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ModuleOffer {
    pub manifest: String,
    pub sig: String,
    pub files: Vec<FileOffer>,
}

/// Réglage du module de détection de harcèlement et de détresse (SPEC.md,
/// SENS-12 à SENS-14), décidé par l'établissement.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct VigilSetting {
    /// Module à installer ; aucun : le module est désactivé, et le poste
    /// l'efface (SENS-2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module: Option<ModuleOffer>,
    /// Consoles désignées, qui reçoivent les alertes en plus de la console
    /// responsable de la séance (SENS-14).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recipients: Vec<MemberId>,
}

/// Demande d'une console à des postes.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Command {
    /// Le poste est relié à cette séance (REJ-1). Renvoyée à chaque
    /// changement de l'heure de fin (SEANCE-3) et à chaque reconnexion
    /// du poste (RESTR-2).
    Session { session: SessionInfo },
    /// Fin de la séance : le poste revient à son état d'origine
    /// (SEANCE-5).
    EndSession { session: SessionId },
    /// Envoyer ou non une miniature de l'écran (AFF-4).
    Screens { on: bool },
    /// Afficher un grand numéro pendant quelques secondes (SALLE-4).
    Identify { number: String, seconds: u32 },
    /// Restrictions du poste dans cette séance (chap. 2).
    Restrict { session: SessionId, restrictions: Restrictions },
    /// Dire quelles applications sont ouvertes (APP-1) : le poste répond
    /// par [`AgentMsg::Apps`].
    ListApps,
    /// Fermer une application ouverte (APP-1).
    CloseApp { app: String },
    /// TP du poste dans cette séance, ou aucun (TP-1, TP-4, TP-9).
    /// Renvoyé à chaque reconnexion, comme les restrictions (TP-2, TP-3).
    Tp { session: SessionId, tp: Option<TpInfo> },
    /// Fichiers distribués au poste dans cette séance, tous ceux reçus ou
    /// à recevoir (DISTRIB-1, DISTRIB-4) ; le poste tire ceux qui lui
    /// manquent.
    Files { session: SessionId, files: Vec<FileOffer> },
    /// Envoyer ce morceau d'un rendu : le poste répond par une trame
    /// [`BinKind::Chunk`].
    Fetch { file: String, offset: u64, len: u32 },
    /// Le rendu est rangé côté enseignant (RENDU-2), ou refusé avec le
    /// motif (RENDU-7).
    Receipt {
        rendu: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// Sondage du poste, ou aucun (SONDAGE-2, SONDAGE-4).
    Poll { session: SessionId, poll: Option<PollInfo> },
    /// Message à afficher au premier plan (MSG-1, MSG-2). Renvoyé au
    /// retour d'un poste qui ne l'a pas acquitté (MSG-5) ; le poste ne
    /// l'affiche qu'une fois.
    Message { session: SessionId, message: MessageInfo },
    /// Lignes à ajouter à la conversation du poste, ou toute la
    /// conversation à sa reconnexion ; le poste les reconnaît par leur
    /// identifiant (CHAT-1, CHAT-3).
    Chat { session: SessionId, lines: Vec<ChatLine> },
    /// Où en est la demande d'aide `request` du poste (AIDE-2 à AIDE-4).
    Help { session: SessionId, request: String, state: HelpState },
    /// Diffusion d'écran que le poste reçoit ou dont il est la source, ou
    /// aucune (DIFF-1 à DIFF-5).
    Cast { session: SessionId, cast: Option<CastInfo> },
    /// Vue en grand de l'écran du poste sur la console, ou aucune
    /// (FOCUS-1). Le poste capture son écran comme pour une diffusion et
    /// envoie des trames [`BinKind::Cast`] qui portent cet identifiant ;
    /// rien ne s'affiche chez l'élève (FOCUS-5). C'est un bail de la
    /// console émettrice : elle le renvoie toutes les [`FOCUS_RENEW_MS`],
    /// et le poste l'abandonne sans nouvelle pendant [`FOCUS_LEASE_MS`]
    /// (IMPL.md, 4.2). Chaque console a le sien (MULTI-7) : le poste
    /// capture tant qu'il en reste un.
    Focus { session: SessionId, focus: Option<String> },
    /// Mise à jour à installer hors séance (MAJ-1 à MAJ-4) : le poste
    /// vérifie la signature, tire le fichier, et l'installe quand il n'est
    /// dans aucune séance. Seule commande remise à un poste d'une version
    /// plus ancienne. Forme figée (voir l'en-tête).
    Update { update: UpdateOffer },
    /// Module de détection de harcèlement et de détresse (SENS-12, SENS-13),
    /// envoyé par la console qui porte le relais à chaque connexion du poste
    /// et à chaque changement du réglage.
    Vigil { vigil: VigilSetting },
}

impl Command {
    /// Rôles dont la console doit détenir l'un pour que le poste exécute
    /// cette commande (CONF-3). Le technicien voit les écrans et identifie
    /// les postes (MULTI-8, SALLE-4).
    pub fn rights(&self) -> &'static [Right] {
        match self {
            Command::Update { .. } => &[Right::Technician],
            // Seul l'établissement active le module (SENS-2).
            Command::Vigil { .. } => &[Right::Establishment],
            Command::Focus { .. } | Command::Identify { .. } => &[Right::Teacher, Right::Technician],
            _ => &[Right::Teacher],
        }
    }
}

/// À qui une console adresse une commande.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    All,
    Room(RoomId),
    Members(Vec<MemberId>),
}

/// Étape d'un appairage (SPEC.md, 6.5 ; IMPL.md, 6.4), entre la
/// nouvelle console et la console qui appaire, par le relais. Le relais
/// n'en lit rien : le code ne passe jamais, et ce qui en dépend est
/// scellé (`surveo_identity::pairing`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum PairStep {
    /// Message SPAKE2 de la nouvelle console.
    Start { spake: String },
    /// Message SPAKE2 de la console qui appaire.
    Reply { spake: String },
    /// Clé publique et nom de la nouvelle console, scellés.
    Request { sealed: String },
    /// Certificat et rattachement de la nouvelle console, scellés.
    Grant { sealed: String },
    /// Code erroné, expiré ou épuisé (PAIR-7, PAIR-8).
    Failed { reason: String },
}

impl PairStep {
    /// Dernière étape : le relais ferme ensuite la connexion.
    pub fn last(&self) -> bool {
        matches!(self, PairStep::Grant { .. } | PairStep::Failed { .. })
    }
}

/// Modification de la configuration de l'établissement (SPEC.md,
/// RECONF-7), qu'une console jointe demande à celle qui porte le relais :
/// celle-ci vérifie les rôles de la demandeuse, l'applique et publie la
/// nouvelle configuration signée.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ConfigEdit {
    /// L'identifiant est tiré par la console qui demande la salle.
    CreateRoom { room: RoomId, name: String, cols: u8, rows: u8 },
    ResizeRoom { room: RoomId, cols: u8, rows: u8 },
    /// Placer un poste ; si la place est prise, les deux postes échangent
    /// leurs places (SALLE-3).
    Place { room: RoomId, member: MemberId, col: u8, row: u8 },
    Unplace { room: RoomId, member: MemberId },
    /// Listes communes de l'établissement (RECONF-8).
    SaveSiteList { name: String, sites: Vec<String> },
    DeleteSiteList { name: String },
    SaveAppList { name: String, apps: Vec<String> },
    DeleteAppList { name: String },
    /// Repérage des jeux pour tout l'établissement (SPEC.md, CLASS-9).
    SetGames { on: bool },
    /// Module de détection de harcèlement et de détresse, et consoles
    /// désignées qui reçoivent les alertes (SENS-12, SENS-14).
    SetVigil { on: bool, recipients: Vec<MemberId> },
}

impl ConfigEdit {
    /// Rôle que la console doit détenir (RECONF-7) : placer un poste relève
    /// de l'enseignant (SALLE-3), les salles et leurs plans du technicien,
    /// les listes communes et le repérage des jeux de l'établissement
    /// (ROLE-1, CLASS-9).
    pub fn right(&self) -> Right {
        match self {
            ConfigEdit::Place { .. } | ConfigEdit::Unplace { .. } => Right::Teacher,
            ConfigEdit::CreateRoom { .. } | ConfigEdit::ResizeRoom { .. } => Right::Technician,
            _ => Right::Establishment,
        }
    }
}

/// Action qu'une console jointe à une séance demande à la console
/// responsable (SPEC.md, MULTI-8), qui la fait en son nom.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum SessionAction {
    /// La console jointe affiche, ou masque, les écrans (MULTI-7) : les
    /// postes envoient leurs miniatures tant qu'une console les affiche.
    Screens { on: bool },
    /// Message aux postes visés, à toute la séance sans poste (MSG-1).
    Message { members: Vec<MemberId>, text: String },
    /// Ligne écrite à un poste, ou annonce à toute la séance (CHAT-1,
    /// CHAT-3).
    Chat { member: Option<MemberId>, text: String },
    /// Demande d'aide du poste traitée (AIDE-3).
    HelpDone { member: MemberId },
}

impl SessionAction {
    /// Rôles dont la console jointe doit détenir l'un (MULTI-8).
    pub fn rights(&self) -> &'static [Right] {
        match self {
            SessionAction::Screens { .. } => &[Right::Teacher, Right::Technician],
            _ => &[Right::Teacher],
        }
    }
}

/// Entre consoles, à propos d'une séance (SPEC.md, 6.6 ; IMPL.md, 6.5).
/// Le relais les remet sans les lire, en y joignant le nom et les rôles
/// de la console émettrice.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum PeerMsg {
    /// La console responsable annonce sa séance à toutes les consoles : à
    /// son ouverture, à l'arrivée d'une console, et à sa fin (`open`
    /// faux).
    Session { session: SessionId, room: RoomId, teacher: String, open: bool },
    /// Se joindre à la séance (MULTI-6), ou s'y retrouver après une
    /// déconnexion de l'une ou l'autre console, en disant si elle affiche
    /// les écrans (MULTI-7).
    Join {
        session: SessionId,
        #[serde(default)]
        screens: bool,
    },
    Leave { session: SessionId },
    /// La console responsable refuse la console qui se joint.
    Refused { session: SessionId, reason: String },
    /// État de la séance pour les consoles jointes, en JSON propre à la
    /// console, à chaque changement (MULTI-7).
    State { session: SessionId, state: String },
    /// Action demandée par une console jointe (MULTI-8).
    Act { session: SessionId, id: u64, action: SessionAction },
    /// Réponse de la console responsable à l'action `id` : faite, ou
    /// refusée avec le motif.
    Done {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// Retour poste par poste d'une action faite pour la console jointe
    /// (RETOUR-1) : « Message : envoyé à 23 postes ».
    Notice {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        warning: bool,
    },
}

/// Ce qu'une console dit d'elle à l'authentification : ce qui choisit la
/// mise à jour à lui envoyer (MAJ-9). Forme figée (voir l'en-tête).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct ConsoleInfo {
    pub version: String,
    /// Au format de [`AgentInfo::platform`].
    pub platform: String,
}

/// Une console connectée au relais, d'après son certificat (PAIR-11), avec
/// sa version (MAJ-12).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ConsolePresence {
    pub member: MemberId,
    pub name: String,
    pub rights: Vec<Right>,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub platform: String,
    /// Version du protocole de la console. Plus ancienne que celle du
    /// relais : la console n'est là que pour sa mise à jour (MAJ-10).
    #[serde(default)]
    pub protocol: u16,
}

impl ConsolePresence {
    /// La console parle une version plus ancienne du protocole : elle ne
    /// reçoit que sa mise à jour (MAJ-10).
    pub fn outdated(&self) -> bool {
        self.protocol < PROTOCOL_VERSION
    }
}

/// Mise à jour d'une console jointe par la console qui porte le relais
/// (MAJ-9), à travers le relais. Forme figée (voir l'en-tête).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ConsoleUpdate {
    /// Console qui porte le relais → console jointe : la version proposée.
    Offer { update: UpdateOffer },
    /// Console jointe → console qui porte le relais : version refusée,
    /// avec le motif.
    Refused { version: String, reason: String },
    /// Envoyer ce morceau de la version : réponse en trame
    /// [`BinKind::Chunk`].
    Fetch { file: String, offset: u64, len: u32 },
    /// Où en est la mise à jour `version` de la console jointe (MAJ-11).
    Updating { version: String, state: UpdateState },
}

/// Console → relais.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum FromConsole {
    Send { id: u64, to: Target, cmd: Command },
    /// La console attend, ou n'attend plus, une console à appairer
    /// (PAIR-1) : le relais lui remet les connexions d'appairage et répond
    /// aux recherches d'une nouvelle console. Rôle établissement.
    PairWindow { open: bool },
    /// Réponse à une étape d'appairage reçue par [`ToConsole::Pair`].
    Pair { conn: u64, step: PairStep },
    /// Liste des consoles retirées, signée par l'établissement, en JSON
    /// (`surveo_identity::Revocations`, PAIR-5) : le relais la vérifie,
    /// déconnecte les consoles retirées et les refuse ensuite.
    Revoke { revocations: String },
    /// Configuration de l'établissement, signée par sa clé, en JSON
    /// (`surveo_identity::SignedConfig`, RECONF-6) : le relais la vérifie,
    /// garde la plus récente et la remet à chaque console.
    Config { config: String },
    /// Demande de modification de la configuration (RECONF-7), remise à
    /// la console qui porte le relais.
    Edit { id: u64, edit: ConfigEdit },
    /// Réponse de la console qui porte le relais à la demande `id` de la
    /// console `to` : faite, ou refusée avec le motif.
    Edited {
        to: MemberId,
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// Message à la console `to`, ou à toutes les autres (MULTI-1).
    Peer { to: Option<MemberId>, msg: PeerMsg },
    /// Mise à jour d'une console (MAJ-9) : de la console qui porte le
    /// relais à la console `to`, ou d'une console jointe (`to` vide) à
    /// celle qui porte le relais. Forme figée (voir l'en-tête).
    Update {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<MemberId>,
        msg: ConsoleUpdate,
    },
}

/// Relais → agent.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ToAgent {
    /// `from` est la console émettrice, authentifiée par le relais, et
    /// `rights` les rôles que son certificat lui accorde : le poste
    /// n'exécute que ce qu'ils permettent (CONF-3). Forme figée.
    Command {
        from: MemberId,
        #[serde(default)]
        rights: Vec<Right>,
        id: u64,
        cmd: Command,
    },
}

/// État de l'image d'écran d'un poste.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ScreenState {
    /// Aucune capture (hors séance, ou écrans non affichés).
    #[default]
    Off,
    /// Capture demandée, en attente de la première image (sous Wayland,
    /// le système peut demander l'accord de l'utilisateur).
    Starting,
    On,
    /// Capture impossible : accord refusé, système non pris en charge…
    Unavailable { reason: String },
}

/// État du filtrage web sur un poste.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum WebState {
    #[default]
    Off,
    On,
    /// Le réglage posé par l'agent a été changé sur le poste : l'élève
    /// est sorti de la restriction (MODE-3).
    Escaped,
    /// Filtrage impossible sur ce poste, avec le motif.
    Unavailable { reason: String },
}

/// Degré d'une indication de jeu (SPEC.md, CLASS-6).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum GameLevel {
    /// Le jeu est au premier plan.
    Probable,
    /// Un jeu est ouvert, ou repéré par un site, ou le premier plan n'est
    /// pas connu.
    Possible,
}

/// Sur quoi porte une indication de jeu (CLASS-7).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum GameBasis {
    /// La fenêtre au premier plan, dans l'application nommée.
    Foreground,
    /// Une application ouverte.
    App,
    /// Un site ouvert, vu par le filtrage web.
    Site,
}

/// Indication du repérage des jeux (SPEC.md, CLASS-5 à CLASS-7) : le
/// degré, la nature de l'indice et le nom de l'application, que
/// l'enseignant voit déjà (APP-1) ; jamais un titre de fenêtre ni une
/// adresse de site (CLASS-2).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct GameHint {
    pub level: GameLevel,
    pub basis: GameBasis,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub app: Option<String>,
}

/// Où en est le module de détection de harcèlement et de détresse sur un
/// poste (SENS-13).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum VigilState {
    Downloading {
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        received: u64,
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        size: u64,
    },
    /// Prêt : l'analyse a lieu pendant les séances (SENS-11).
    Ready,
    /// Arrivé abîmé, refusé, ou impossible à charger.
    Failed { reason: String },
}

/// Niveau d'une alerte (SPEC.md, SENS-10).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum AlertLevel {
    /// À surveiller : une phrase repérée.
    Watch,
    /// Préoccupant : une phrase de détresse, ou trois phrases repérées en
    /// dix minutes.
    Concerning,
}

/// Motif d'une alerte (SENS-10).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum AlertMotive {
    /// Propos insultants ou violents.
    Insult,
    /// Harcèlement possible.
    Harassment,
    /// Détresse possible.
    Distress,
}

/// Alerte du module de détection de harcèlement et de détresse (SENS-3,
/// SENS-10) : un niveau et un motif, jamais le texte.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct VigilAlert {
    pub session: SessionId,
    /// Enseignant de la séance, que lit une console désignée (SENS-15).
    pub teacher: String,
    pub level: AlertLevel,
    pub motive: AlertMotive,
}

/// Agent → relais → consoles.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum AgentMsg {
    /// Réponse à une commande, pour le retour poste par poste (RETOUR-1).
    Ack {
        id: u64,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    /// État du poste, envoyé à la connexion et à chaque changement.
    Status {
        session: Option<SessionId>,
        screen: ScreenState,
        #[serde(default)]
        web: WebState,
        /// Avancement dans le TP en cours (TP-8).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tp: Option<TpProgress>,
        /// Fichiers distribués entièrement reçus (DISTRIB-4).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        files: Vec<String>,
        /// Demande d'aide en cours de l'élève (AIDE-1).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        help: Option<String>,
        /// Partage de l'écran du poste, s'il est diffusé (DIFF-3, DIFF-4).
        #[serde(default)]
        share: ShareState,
        /// Jeu repéré sur le poste (CLASS-5).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        game: Option<GameHint>,
        /// Module de détection de harcèlement et de détresse (SENS-13).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vigil: Option<VigilState>,
    },
    /// Applications ouvertes, en réponse à [`Command::ListApps`] `id`.
    Apps { id: u64, apps: Vec<OpenApp> },
    /// Envoyer ce morceau d'un fichier distribué : la console répond par
    /// une trame [`BinKind::Chunk`].
    Fetch { file: String, offset: u64, len: u32 },
    /// Un rendu attend d'être tiré par la console (RENDU-1, RENDU-3).
    Submit { rendu: RenduOffer },
    /// Réponse de l'élève à un sondage, qu'il peut changer tant que le
    /// sondage est ouvert (SONDAGE-2).
    Answer { poll: String, choices: Vec<u16> },
    /// L'élève écrit à l'enseignant (CHAT-1) ; la console confirme en
    /// renvoyant la ligne au poste ([`Command::Chat`]).
    Say { session: SessionId, id: String, text: String },
    /// Où en est la mise à jour `version` du poste (MAJ-4). Forme figée.
    Updating { version: String, state: UpdateState },
    /// Alerte du module de détection de harcèlement et de détresse : le
    /// relais ne la remet qu'aux consoles `to`, la console responsable de la
    /// séance et les consoles désignées (SENS-14).
    Alert { to: Vec<MemberId>, alert: VigilAlert },
}

/// Relais → console.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ToConsole {
    /// Postes connectés, à l'arrivée de la console.
    Roster { agents: Vec<AgentPresence> },
    Online { agent: AgentPresence },
    Offline { member: MemberId },
    FromAgent { from: MemberId, msg: AgentMsg },
    /// Connexion refusée par le relais (CONF-3), pour que l'enseignant
    /// comprenne pourquoi un poste n'apparaît pas.
    Refused { peer: String, reason: String },
    /// Étape d'un appairage, sur la connexion d'appairage `conn`, remise à
    /// la console qui l'attend.
    Pair { conn: u64, step: PairStep },
    /// Consoles connectées au relais, à chaque arrivée ou départ.
    Consoles { consoles: Vec<ConsolePresence> },
    /// Nouvelle liste des consoles retirées, appliquée par le relais.
    Revoked { revocations: String },
    /// Configuration de l'établissement la plus récente (RECONF-6), à
    /// l'arrivée de la console et à chaque modification.
    Config { config: String },
    /// Pour la console qui porte le relais : demande de modification de la
    /// console `from`, avec son nom et ses rôles lus dans son certificat.
    Edit { from: MemberId, name: String, rights: Vec<Right>, id: u64, edit: ConfigEdit },
    /// Réponse à la demande `id` de cette console.
    Edited {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// Message de la console `from`, avec son nom et ses rôles lus dans
    /// son certificat.
    Peer { from: MemberId, name: String, rights: Vec<Right>, msg: PeerMsg },
    /// Mise à jour d'une console, venue de la console `from` (MAJ-9). Une
    /// console jointe ne la reçoit que de celle qui porte le relais. Forme
    /// figée (voir l'en-tête).
    Update { from: MemberId, msg: ConsoleUpdate },
}

/// Nature d'une trame binaire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum BinKind {
    /// Miniature JPEG de l'écran (chap. 1, AFF). Le relais n'en garde que
    /// la plus récente de chaque poste.
    Thumbnail = 1,
    /// Morceau de fichier ([`encode_chunk`]), remis dans l'ordre et sans
    /// perte tant que les files du relais ne débordent pas.
    Chunk = 2,
    /// Image JPEG d'une diffusion d'écran ([`encode_cast`]). Comme pour
    /// les miniatures, le relais ne garde que la plus récente pour chaque
    /// destinataire.
    Cast = 3,
}

impl BinKind {
    fn from_byte(b: u8) -> Option<Self> {
        match b {
            1 => Some(Self::Thumbnail),
            2 => Some(Self::Chunk),
            3 => Some(Self::Cast),
            _ => None,
        }
    }
}

/// Contenu d'une trame [`BinKind::Cast`] :
/// `[longueur de l'identifiant][identifiant de la diffusion][JPEG]`.
pub fn encode_cast(cast: &str, jpeg: &[u8]) -> Vec<u8> {
    let id = cast.as_bytes();
    let len = u8::try_from(id.len()).expect("identifiant de diffusion trop long");
    let mut out = Vec::with_capacity(1 + id.len() + jpeg.len());
    out.push(len);
    out.extend_from_slice(id);
    out.extend_from_slice(jpeg);
    out
}

pub fn decode_cast(payload: &[u8]) -> Option<(&str, &[u8])> {
    let (&len, rest) = payload.split_first()?;
    let len = len as usize;
    if rest.len() < len {
        return None;
    }
    Some((std::str::from_utf8(&rest[..len]).ok()?, &rest[len..]))
}

/// Trame binaire d'une console vers plusieurs postes, que le relais
/// remet à chacun : `[nature][nombre de postes, 2 octets]` puis, pour
/// chaque poste, `[longueur][identifiant]`, enfin `[contenu]`. Une seule
/// trame monte ainsi vers le relais, quel que soit le nombre de postes.
pub fn encode_fanout_frame(kind: BinKind, members: &[&str], payload: &[u8]) -> Vec<u8> {
    let n = u16::try_from(members.len()).expect("trop de postes");
    let mut out = Vec::with_capacity(3 + members.iter().map(|m| 1 + m.len()).sum::<usize>() + payload.len());
    out.push(kind as u8);
    out.extend_from_slice(&n.to_be_bytes());
    for m in members {
        out.push(u8::try_from(m.len()).expect("identifiant de membre trop long"));
        out.extend_from_slice(m.as_bytes());
    }
    out.extend_from_slice(payload);
    out
}

pub fn decode_fanout_frame(frame: &[u8]) -> Option<(BinKind, Vec<&str>, &[u8])> {
    let (&k, rest) = frame.split_first()?;
    if rest.len() < 2 {
        return None;
    }
    let n = u16::from_be_bytes([rest[0], rest[1]]) as usize;
    let mut rest = &rest[2..];
    let mut members = Vec::with_capacity(n);
    for _ in 0..n {
        let (&len, r) = rest.split_first()?;
        let len = len as usize;
        if r.len() < len {
            return None;
        }
        members.push(std::str::from_utf8(&r[..len]).ok()?);
        rest = &r[len..];
    }
    Some((BinKind::from_byte(k)?, members, rest))
}

/// Contenu d'une trame [`BinKind::Chunk`] :
/// `[longueur de l'identifiant][identifiant du fichier][position, 8 octets][données]`.
pub fn encode_chunk(file: &str, offset: u64, data: &[u8]) -> Vec<u8> {
    let id = file.as_bytes();
    let len = u8::try_from(id.len()).expect("identifiant de fichier trop long");
    let mut out = Vec::with_capacity(9 + id.len() + data.len());
    out.push(len);
    out.extend_from_slice(id);
    out.extend_from_slice(&offset.to_be_bytes());
    out.extend_from_slice(data);
    out
}

pub fn decode_chunk(payload: &[u8]) -> Option<(&str, u64, &[u8])> {
    let (&len, rest) = payload.split_first()?;
    let len = len as usize;
    if rest.len() < len + 8 {
        return None;
    }
    let file = std::str::from_utf8(&rest[..len]).ok()?;
    let offset = u64::from_be_bytes(rest[len..len + 8].try_into().ok()?);
    Some((file, offset, &rest[len + 8..]))
}

/// Trame binaire d'un agent : `[nature][contenu]`.
pub fn encode_agent_frame(kind: BinKind, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + payload.len());
    out.push(kind as u8);
    out.extend_from_slice(payload);
    out
}

pub fn decode_agent_frame(frame: &[u8]) -> Option<(BinKind, &[u8])> {
    let (&k, rest) = frame.split_first()?;
    Some((BinKind::from_byte(k)?, rest))
}

/// Trame binaire remise à une console :
/// `[nature][longueur de l'identifiant][identifiant du poste][contenu]`.
pub fn encode_console_frame(kind: BinKind, member: &str, payload: &[u8]) -> Vec<u8> {
    let id = member.as_bytes();
    let len = u8::try_from(id.len()).expect("identifiant de membre trop long");
    let mut out = Vec::with_capacity(2 + id.len() + payload.len());
    out.push(kind as u8);
    out.push(len);
    out.extend_from_slice(id);
    out.extend_from_slice(payload);
    out
}

pub fn decode_console_frame(frame: &[u8]) -> Option<(BinKind, &str, &[u8])> {
    let (&k, rest) = frame.split_first()?;
    let (&len, rest) = rest.split_first()?;
    let len = len as usize;
    if rest.len() < len {
        return None;
    }
    let member = std::str::from_utf8(&rest[..len]).ok()?;
    Some((BinKind::from_byte(k)?, member, &rest[len..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_frames_round_trip() {
        let a = encode_agent_frame(BinKind::Thumbnail, b"jpeg");
        assert_eq!(decode_agent_frame(&a), Some((BinKind::Thumbnail, &b"jpeg"[..])));
        let c = encode_console_frame(BinKind::Thumbnail, "poste-1", b"jpeg");
        assert_eq!(decode_console_frame(&c), Some((BinKind::Thumbnail, "poste-1", &b"jpeg"[..])));
        assert_eq!(decode_console_frame(&[1, 9, b'x']), None);
        assert_eq!(decode_agent_frame(&[7, 1]), None);
    }

    #[test]
    fn file_chunks_round_trip() {
        let c = encode_chunk("f1", 3 * CHUNK_SIZE as u64, b"data");
        assert_eq!(decode_chunk(&c), Some(("f1", 3 * CHUNK_SIZE as u64, &b"data"[..])));
        let empty = encode_chunk("f1", 0, b"");
        assert_eq!(decode_chunk(&empty), Some(("f1", 0, &b""[..])));
        assert_eq!(decode_chunk(&[2, b'f', b'1', 0, 0]), None);
        let framed = encode_console_frame(BinKind::Chunk, "poste-1", &c);
        assert_eq!(decode_console_frame(&framed), Some((BinKind::Chunk, "poste-1", &c[..])));
    }

    #[test]
    fn cast_frames_reach_several_stations() {
        let payload = encode_cast("c1", b"jpeg");
        assert_eq!(decode_cast(&payload), Some(("c1", &b"jpeg"[..])));
        assert_eq!(decode_cast(&[5, b'c']), None);
        let f = encode_fanout_frame(BinKind::Cast, &["poste-1", "poste-22"], &payload);
        let (kind, members, p) = decode_fanout_frame(&f).unwrap();
        assert_eq!((kind, members, p), (BinKind::Cast, vec!["poste-1", "poste-22"], &payload[..]));
        assert_eq!(decode_fanout_frame(&[3, 0, 2, 7, b'p']), None);
        let none = encode_fanout_frame(BinKind::Cast, &[], b"x");
        assert_eq!(decode_fanout_frame(&none), Some((BinKind::Cast, vec![], &b"x"[..])));
    }

    #[test]
    fn control_messages_are_tagged_json() {
        let m = FromConsole::Send { id: 3, to: Target::Members(vec!["p".into()]), cmd: Command::Screens { on: true } };
        let s = serde_json::to_string(&m).unwrap();
        assert_eq!(s, r#"{"t":"send","id":3,"to":{"members":["p"]},"cmd":{"t":"screens","on":true}}"#);
        assert_eq!(serde_json::from_str::<FromConsole>(&s).unwrap(), m);
        let all = serde_json::to_string(&Target::All).unwrap();
        assert_eq!(all, r#""all""#);
        // Un poste de la tranche 1 n'envoie pas l'état du filtrage.
        let old: AgentMsg = serde_json::from_str(r#"{"t":"status","session":null,"screen":{"t":"off"}}"#).unwrap();
        assert_eq!(old, AgentMsg::Status { session: None, screen: ScreenState::Off, web: WebState::Off, tp: None, files: vec![], help: None, share: ShareState::Off, game: None, vigil: None });
        let none = serde_json::to_string(&Restrictions::default()).unwrap();
        assert_eq!(none, "{}");
    }

    /// Ce qu'un poste d'une version plus ancienne reçoit et envoie pour sa
    /// mise à jour ne change jamais de forme (en-tête du module).
    #[test]
    fn update_messages_keep_their_shape() {
        let file = FileOffer { id: "maj-1".into(), name: "surveo-agent".into(), size: 3, sha256: "ab".into() };
        let cmd = ToAgent::Command {
            from: "console-1".into(),
            rights: vec![Right::Technician],
            id: 4,
            cmd: Command::Update { update: UpdateOffer { manifest: "{}".into(), sig: "00".into(), file } },
        };
        let s = serde_json::to_string(&cmd).unwrap();
        assert_eq!(
            s,
            r#"{"t":"command","from":"console-1","rights":["technician"],"id":4,"cmd":{"t":"update","update":{"manifest":"{}","sig":"00","file":{"id":"maj-1","name":"surveo-agent","size":3,"sha256":"ab"}}}}"#
        );
        // Un champ ajouté plus tard ne gêne pas un poste plus ancien.
        let later = s.replacen(r#""id":4"#, r#""id":4,"seal":"x""#, 1);
        assert_eq!(serde_json::from_str::<ToAgent>(&later).unwrap(), cmd);
        let up = AgentMsg::Updating { version: "0.5.1".into(), state: UpdateState::Failed { reason: "abîmée".into() } };
        assert_eq!(serde_json::to_string(&up).unwrap(), r#"{"t":"updating","version":"0.5.1","state":{"t":"failed","reason":"abîmée"}}"#);
        let fetch = AgentMsg::Fetch { file: "maj-1".into(), offset: 0, len: 9 };
        assert_eq!(serde_json::to_string(&fetch).unwrap(), r#"{"t":"fetch","file":"maj-1","offset":0,"len":9}"#);
        assert_eq!(cmd_rights(&cmd), &[Right::Technician]);
    }

    /// Ce qu'une console jointe d'une version plus ancienne reçoit et
    /// envoie pour sa mise à jour ne change jamais de forme non plus.
    #[test]
    fn console_update_messages_keep_their_shape() {
        let file = FileOffer { id: "maj-c".into(), name: "surveo-console".into(), size: 3, sha256: "ab".into() };
        let offer = ToConsole::Update { from: "console-1".into(), msg: ConsoleUpdate::Offer { update: UpdateOffer { manifest: "{}".into(), sig: "00".into(), file } } };
        let s = serde_json::to_string(&offer).unwrap();
        assert_eq!(
            s,
            r#"{"t":"update","from":"console-1","msg":{"t":"offer","update":{"manifest":"{}","sig":"00","file":{"id":"maj-c","name":"surveo-console","size":3,"sha256":"ab"}}}}"#
        );
        let later = s.replacen(r#""from":"console-1""#, r#""from":"console-1","seal":"x""#, 1);
        assert_eq!(serde_json::from_str::<ToConsole>(&later).unwrap(), offer);
        let to_host = |msg| serde_json::to_string(&FromConsole::Update { to: None, msg }).unwrap();
        assert_eq!(to_host(ConsoleUpdate::Fetch { file: "maj-c".into(), offset: 0, len: 9 }), r#"{"t":"update","msg":{"t":"fetch","file":"maj-c","offset":0,"len":9}}"#);
        assert_eq!(
            to_host(ConsoleUpdate::Updating { version: "0.10.1".into(), state: UpdateState::Ready }),
            r#"{"t":"update","msg":{"t":"updating","version":"0.10.1","state":{"t":"ready"}}}"#
        );
        assert_eq!(
            to_host(ConsoleUpdate::Refused { version: "0.10.1".into(), reason: "non".into() }),
            r#"{"t":"update","msg":{"t":"refused","version":"0.10.1","reason":"non"}}"#
        );
        let to = serde_json::to_string(&FromConsole::Update { to: Some("c".into()), msg: ConsoleUpdate::Fetch { file: "f".into(), offset: 1, len: 2 } }).unwrap();
        assert_eq!(to, r#"{"t":"update","to":"c","msg":{"t":"fetch","file":"f","offset":1,"len":2}}"#);
        assert_eq!(serde_json::to_string(&ConsoleInfo { version: "0.10.0".into(), platform: "linux-x86_64".into() }).unwrap(), r#"{"version":"0.10.0","platform":"linux-x86_64"}"#);
        // Une console d'avant ne disait pas sa version.
        let old: ConsolePresence = serde_json::from_str(r#"{"member":"c","name":"M. Petit","rights":[]}"#).unwrap();
        assert!(old.outdated() && old.version.is_empty());
    }

    fn cmd_rights(m: &ToAgent) -> &'static [Right] {
        let ToAgent::Command { cmd, .. } = m;
        cmd.rights()
    }

    #[test]
    fn vigil_messages() {
        let alert = AgentMsg::Alert {
            to: vec!["console-1".into()],
            alert: VigilAlert { session: "s".into(), teacher: "M. Durand".into(), level: AlertLevel::Concerning, motive: AlertMotive::Distress },
        };
        assert_eq!(
            serde_json::to_string(&alert).unwrap(),
            r#"{"t":"alert","to":["console-1"],"alert":{"session":"s","teacher":"M. Durand","level":"concerning","motive":"distress"}}"#
        );
        assert!(AlertLevel::Concerning > AlertLevel::Watch);
        let off = Command::Vigil { vigil: VigilSetting::default() };
        assert_eq!(serde_json::to_string(&off).unwrap(), r#"{"t":"vigil","vigil":{}}"#);
        assert_eq!(off.rights(), &[Right::Establishment]);
    }

    #[test]
    fn versions_compare_numerically() {
        use std::cmp::Ordering::*;
        assert_eq!(version_cmp("0.5.0", "0.10.0"), Some(Less));
        assert_eq!(version_cmp("0.5.1", "0.5.1"), Some(Equal));
        assert_eq!(version_cmp("1.0.0", "0.9.9"), Some(Greater));
        assert_eq!(version_cmp("0.5", "0.5.0"), Some(Less));
        assert_eq!(version_cmp("0.5.x", "0.5.0"), None);
    }

    #[test]
    fn web_policy_covers_subdomains_only() {
        let allow = WebPolicy::Allow { sites: vec!["wikipedia.org".into()] };
        assert!(allow.allows("wikipedia.org") && allow.allows("FR.Wikipedia.org."));
        assert!(!allow.allows("notwikipedia.org") && !allow.allows("wikipedia.org.evil.fr"));
        let block = WebPolicy::Block { sites: vec!["youtube.com".into()] };
        assert!(!block.allows("www.youtube.com") && block.allows("education.gouv.fr"));
        assert!(!WebPolicy::All.allows("education.gouv.fr"));
    }

    #[test]
    fn sites_are_normalized() {
        assert_eq!(normalize_site(" https://www.Wikipedia.org/wiki/Réseau ").as_deref(), Some("wikipedia.org"));
        assert_eq!(normalize_site("*.netacad.com:443").as_deref(), Some("netacad.com"));
        assert_eq!(normalize_site("http://user@cisco.com").as_deref(), Some("cisco.com"));
        assert_eq!(normalize_site("localhost"), None);
        assert_eq!(normalize_site("pas un site"), None);
    }
}
