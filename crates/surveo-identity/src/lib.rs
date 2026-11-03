//! Identités et confiance (SPEC.md, chap. 6 ; IMPL.md, 6.1).
//!
//! - L'**établissement** a une paire de clés Ed25519 créée localement
//!   (CONF-1). Sa partie publique ([`EtabPublic`]) fonde la confiance de
//!   tous ses membres.
//! - Chaque **membre** (relais, console, agent) a sa paire de clés et un
//!   [`Cert`] {établissement, membre, rôle, salle, clé publique}.
//! - Un relais ou une console reçoit un certificat signé directement par
//!   l'établissement. Un **agent** signe lui-même le sien, au premier
//!   démarrage, avec la clé d'installation de son paquet de rattachement
//!   ([`Package`], INST-3), dont le certificat est signé par
//!   l'établissement et limité à une salle. Le poste rejoint ainsi son
//!   établissement et sa salle sans saisie et sans réseau.
//! - Le certificat d'une console porte ses **rôles** (ROLE-1) : le relais
//!   les joint à chaque commande, et le poste n'exécute que ce qu'ils
//!   permettent (CONF-3).
//! - Les **versions** de Surveo sont signées par la clé du projet
//!   ([`release`], MAJ-2).
//! - Une console rejoint l'établissement par un **code d'appairage**
//!   ([`pairing`], PAIR-1 à PAIR-4) ; son retrait est inscrit dans une
//!   liste signée par l'établissement ([`Revocations`], PAIR-5).
//! - La **configuration de l'établissement** (salles, plans, listes
//!   communes) est signée par la clé d'établissement ([`SignedConfig`],
//!   RECONF-6).

pub mod pairing;
pub mod release;

pub use ed25519_dalek::VerifyingKey;

use anyhow::{anyhow, bail, Context, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier};
use serde::{Deserialize, Serialize};
use std::path::Path;
use surveo_protocol::{MemberId, PosteKind, Right, RoomId};

/// Version du format des certificats et des paquets.
const FORMAT: u8 = 1;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Relay,
    Console,
    /// Clé d'un paquet d'installation : elle ne sert qu'à signer le
    /// certificat des agents de sa salle, jamais à se connecter.
    Installer,
    Agent,
}

/// Partie signée d'un certificat.
#[derive(Serialize)]
struct CertBody<'a> {
    v: u8,
    etab: &'a str,
    member: &'a str,
    role: Role,
    room: Option<&'a str>,
    /// Absent des certificats sans rôle, qui gardent ainsi leur signature
    /// d'avant la tranche 5.
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    rights: &'a [Right],
    /// Nom d'une console, celui de son enseignant ; absent des
    /// certificats d'avant la tranche 6, qui gardent leur signature.
    #[serde(skip_serializing_if = "str::is_empty")]
    name: &'a str,
    pubkey: &'a str,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Cert {
    pub v: u8,
    pub etab: String,
    pub member: MemberId,
    pub role: Role,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<RoomId>,
    /// Rôles d'une console (ROLE-1) ; aucun pour les autres membres.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rights: Vec<Right>,
    /// Nom d'une console (PAIR-11) ; vide pour les autres membres.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub pubkey: String,
    pub sig: String,
}

impl Cert {
    fn signed_bytes(&self) -> Vec<u8> {
        let body = CertBody {
            v: self.v,
            etab: &self.etab,
            member: &self.member,
            role: self.role,
            room: self.room.as_deref(),
            rights: &self.rights,
            name: &self.name,
            pubkey: &self.pubkey,
        };
        let mut m = b"surveo-cert-v1\0".to_vec();
        m.extend_from_slice(&serde_json::to_vec(&body).expect("sérialisation d'un certificat"));
        m
    }

    fn signed_by(&self, issuer: &VerifyingKey) -> Result<()> {
        issuer.verify(&self.signed_bytes(), &sig_from_hex(&self.sig)?).map_err(|_| anyhow!("signature du certificat invalide"))
    }

    fn issue(signer: &SigningKey, etab: &str, member: &str, role: Role, room: Option<&str>, key: &VerifyingKey) -> Self {
        let mut cert = Cert {
            v: FORMAT,
            etab: etab.into(),
            member: member.into(),
            role,
            room: room.map(Into::into),
            rights: vec![],
            name: String::new(),
            pubkey: hex::encode(key.to_bytes()),
            sig: String::new(),
        };
        cert.sig = hex::encode(signer.sign(&cert.signed_bytes()).to_bytes());
        cert
    }
}

/// Ce qu'un membre présente pour s'authentifier : son certificat et,
/// pour un agent, le certificat d'installation qui l'a signé.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Credential {
    pub cert: Cert,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<Cert>,
}

/// Un membre dont l'appartenance à l'établissement a été vérifiée.
#[derive(Clone, Debug)]
pub struct Verified {
    pub member: MemberId,
    pub role: Role,
    pub room: Option<RoomId>,
    /// Rôles d'une console (ROLE-1).
    pub rights: Vec<Right>,
    /// Nom d'une console (PAIR-11).
    pub name: String,
    pub key: VerifyingKey,
}

impl Credential {
    /// Vérifie que le membre appartient à l'établissement de confiance
    /// (CONF-3). Les motifs de refus sont en français : le relais les
    /// journalise et les transmet aux consoles.
    pub fn verify(&self, trust: &Trust) -> Result<Verified> {
        let cert = &self.cert;
        if cert.v != FORMAT {
            bail!("certificat d'un format inconnu ({})", cert.v);
        }
        if cert.etab != trust.public.id {
            bail!("membre d'un autre établissement ({})", cert.etab);
        }
        if cert.role != Role::Console && !(cert.rights.is_empty() && cert.name.is_empty()) {
            bail!("seule une console détient des rôles");
        }
        match &self.via {
            None => {
                cert.signed_by(&trust.key).map_err(|_| anyhow!("certificat non signé par l'établissement"))?;
                if cert.role == Role::Installer {
                    bail!("une clé d'installation ne peut pas se connecter");
                }
            }
            Some(installer) => {
                if installer.etab != trust.public.id || installer.role != Role::Installer {
                    bail!("certificat d'installation invalide");
                }
                installer
                    .signed_by(&trust.key)
                    .map_err(|_| anyhow!("paquet d'installation non signé par l'établissement"))?;
                if cert.role != Role::Agent {
                    bail!("un paquet d'installation ne peut certifier qu'un poste");
                }
                if cert.room != installer.room {
                    bail!("salle du poste différente de celle de son paquet");
                }
                cert.signed_by(&vk_from_hex(&installer.pubkey)?)
                    .map_err(|_| anyhow!("certificat du poste non signé par son paquet"))?;
            }
        }
        Ok(Verified {
            member: cert.member.clone(),
            role: cert.role,
            room: cert.room.clone(),
            rights: cert.rights.clone(),
            name: cert.name.clone(),
            key: vk_from_hex(&cert.pubkey)?,
        })
    }
}

/// Partie publique de l'établissement, livrée avec chaque paquet (INST-3).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct EtabPublic {
    pub id: String,
    pub name: String,
    pub pubkey: String,
}

/// Ce qu'un membre sait de son établissement.
#[derive(Clone, Debug)]
pub struct Trust {
    pub public: EtabPublic,
    key: VerifyingKey,
}

impl Trust {
    pub fn new(public: EtabPublic) -> Result<Self> {
        let key = vk_from_hex(&public.pubkey)?;
        Ok(Self { public, key })
    }

    pub fn etab_id(&self) -> &str {
        &self.public.id
    }

    /// Vérifie une signature de l'établissement.
    fn signed(&self, msg: &[u8], sig: &str) -> Result<()> {
        verify_hex(&self.key, msg, sig)
    }
}

/// Un membre : son certificat et sa clé privée.
#[derive(Clone)]
pub struct Identity {
    pub credential: Credential,
    key: SigningKey,
}

/// Forme enregistrée d'une [`Identity`].
#[derive(Serialize, Deserialize, Clone)]
pub struct IdentityFile {
    pub credential: Credential,
    pub secret: String,
}

impl Identity {
    pub fn member(&self) -> &str {
        &self.credential.cert.member
    }

    pub fn role(&self) -> Role {
        self.credential.cert.role
    }

    /// Rôles d'une console (ROLE-1).
    pub fn rights(&self) -> &[Right] {
        &self.credential.cert.rights
    }

    pub fn sign(&self, msg: &[u8]) -> String {
        hex::encode(self.key.sign(msg).to_bytes())
    }

    pub fn to_file(&self) -> IdentityFile {
        IdentityFile { credential: self.credential.clone(), secret: hex::encode(self.key.to_bytes()) }
    }

    pub fn from_file(f: &IdentityFile) -> Result<Self> {
        let key = sk_from_hex(&f.secret)?;
        if hex::encode(key.verifying_key().to_bytes()) != f.credential.cert.pubkey {
            bail!("clé privée sans rapport avec le certificat");
        }
        Ok(Self { credential: f.credential.clone(), key })
    }

    /// Identité d'un poste, signée par la clé d'installation de son paquet.
    pub fn enroll_agent(package: &Package, member: &str) -> Result<Self> {
        let installer = Identity::from_file(&package.installer)?;
        if installer.role() != Role::Installer {
            bail!("le paquet ne contient pas de clé d'installation");
        }
        let key = SigningKey::generate(&mut rand::rngs::OsRng);
        let room = installer.credential.cert.room.as_deref();
        let cert = Cert::issue(&installer.key, &package.etab.id, member, Role::Agent, room, &key.verifying_key());
        Ok(Self { credential: Credential { cert, via: Some(installer.credential.cert.clone()) }, key })
    }
}

/// Établissement : détient la clé qui signe les certificats (CONF-1).
pub struct Establishment {
    pub public: EtabPublic,
    key: SigningKey,
}

/// Forme enregistrée d'un [`Establishment`]. Contient la clé privée : à ne
/// jamais livrer dans un paquet.
#[derive(Serialize, Deserialize, Clone)]
pub struct EstablishmentFile {
    pub public: EtabPublic,
    pub secret: String,
}

impl Establishment {
    /// Crée un établissement, localement et sans réseau (CONF-1).
    pub fn create(name: &str) -> Self {
        let key = SigningKey::generate(&mut rand::rngs::OsRng);
        let id = format!("{}-{}", slug(name), hex::encode(rand::random::<[u8; 3]>()));
        let public = EtabPublic { id, name: name.into(), pubkey: hex::encode(key.verifying_key().to_bytes()) };
        Self { public, key }
    }

    pub fn trust(&self) -> Trust {
        Trust { public: self.public.clone(), key: self.key.verifying_key() }
    }

    pub fn to_file(&self) -> EstablishmentFile {
        EstablishmentFile { public: self.public.clone(), secret: hex::encode(self.key.to_bytes()) }
    }

    pub fn from_file(f: &EstablishmentFile) -> Result<Self> {
        let key = sk_from_hex(&f.secret)?;
        if hex::encode(key.verifying_key().to_bytes()) != f.public.pubkey {
            bail!("clé d'établissement incohérente");
        }
        Ok(Self { public: f.public.clone(), key })
    }

    /// Certificat d'un relais.
    pub fn issue(&self, member: &str, role: Role) -> Identity {
        let key = SigningKey::generate(&mut rand::rngs::OsRng);
        let cert = Cert::issue(&self.key, &self.public.id, member, role, None, &key.verifying_key());
        Identity { credential: Credential { cert, via: None }, key }
    }

    /// Certificat d'une console, avec son nom et ses rôles (ROLE-1).
    pub fn issue_console(&self, member: &str, name: &str, rights: &[Right]) -> Identity {
        let key = SigningKey::generate(&mut rand::rngs::OsRng);
        Identity { credential: Credential { cert: self.console_cert(member, name, rights, &key.verifying_key()), via: None }, key }
    }

    /// Nouveau certificat pour une console déjà membre, avec ces rôles :
    /// même membre, même nom, même clé (une console d'avant la tranche 5
    /// n'avait pas de rôles).
    pub fn recertify_console(&self, id: &Identity, rights: &[Right]) -> Identity {
        let cert = self.console_cert(id.member(), &id.credential.cert.name, rights, &id.key.verifying_key());
        Identity { credential: Credential { cert, via: None }, key: id.key.clone() }
    }

    /// Certificat d'une console appairée, pour la clé publique qu'elle a
    /// créée elle-même (PAIR-2) : sa clé privée ne quitte jamais son poste.
    pub fn certify_console(&self, member: &str, name: &str, rights: &[Right], pubkey: &str) -> Result<Credential> {
        let cert = self.console_cert(member, name, rights, &vk_from_hex(pubkey)?);
        Ok(Credential { cert, via: None })
    }

    fn console_cert(&self, member: &str, name: &str, rights: &[Right], key: &VerifyingKey) -> Cert {
        let mut rights = rights.to_vec();
        rights.sort();
        rights.dedup();
        let mut cert = Cert::issue(&self.key, &self.public.id, member, Role::Console, None, key);
        cert.rights = rights;
        cert.name = name.into();
        cert.sig = hex::encode(self.key.sign(&cert.signed_bytes()).to_bytes());
        cert
    }

    /// Liste des consoles retirées, avec `member` en plus (PAIR-5). Son
    /// numéro croît à chaque retrait : un relais garde la plus récente.
    pub fn revoke(&self, current: Option<&Revocations>, member: &str) -> Revocations {
        let mut members = current.map(|r| r.members.clone()).unwrap_or_default();
        if !members.iter().any(|m| m == member) {
            members.push(member.into());
        }
        let mut r = Revocations { v: FORMAT, etab: self.public.id.clone(), serial: current.map_or(1, |r| r.serial + 1), members, sig: String::new() };
        r.sig = hex::encode(self.key.sign(&r.signed_bytes()).to_bytes());
        r
    }

    /// Paquet de rattachement d'une salle (INST-3).
    pub fn package(&self, room: &RoomId, room_name: &str, kind: PosteKind, relays: Vec<String>) -> Package {
        let key = SigningKey::generate(&mut rand::rngs::OsRng);
        let member = new_member_id("paquet");
        let cert = Cert::issue(&self.key, &self.public.id, &member, Role::Installer, Some(room), &key.verifying_key());
        let installer = Identity { credential: Credential { cert, via: None }, key };
        Package {
            v: FORMAT,
            etab: self.public.clone(),
            room: room.clone(),
            room_name: room_name.into(),
            kind,
            relays,
            installer: installer.to_file(),
        }
    }
}

/// Paquet de rattachement : ce qu'il faut à un agent pour rejoindre son
/// établissement et sa salle sans saisie (INST-2, INST-3).
#[derive(Serialize, Deserialize, Clone)]
pub struct Package {
    pub v: u8,
    pub etab: EtabPublic,
    pub room: RoomId,
    pub room_name: String,
    pub kind: PosteKind,
    /// Adresses du relais connues à la préparation du paquet, essayées
    /// avant la recherche sur le réseau local (DECOUV-1).
    #[serde(default)]
    pub relays: Vec<String>,
    pub installer: IdentityFile,
}

/// Consoles retirées de l'établissement (PAIR-5), signées par la clé
/// d'établissement : un relais refuse ces membres, même s'il reçoit la
/// liste d'une autre console que celle qui les a retirés.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Revocations {
    pub v: u8,
    pub etab: String,
    /// Croît à chaque retrait.
    pub serial: u64,
    pub members: Vec<MemberId>,
    pub sig: String,
}

impl Revocations {
    fn signed_bytes(&self) -> Vec<u8> {
        #[derive(Serialize)]
        struct Body<'a> {
            v: u8,
            etab: &'a str,
            serial: u64,
            members: &'a [MemberId],
        }
        let mut m = b"surveo-revocations-v1\0".to_vec();
        let body = Body { v: self.v, etab: &self.etab, serial: self.serial, members: &self.members };
        m.extend_from_slice(&serde_json::to_vec(&body).expect("sérialisation des retraits"));
        m
    }

    /// La liste vient-elle de l'établissement ?
    pub fn verify(&self, trust: &Trust) -> Result<()> {
        if self.etab != trust.public.id {
            bail!("liste de retraits d'un autre établissement");
        }
        trust.signed(&self.signed_bytes(), &self.sig).map_err(|_| anyhow!("liste de retraits non signée par l'établissement"))
    }

    pub fn contains(&self, member: &str) -> bool {
        self.members.iter().any(|m| m == member)
    }
}

/// Configuration de l'établissement (SPEC.md, RECONF-6), signée par la clé
/// d'établissement. Son contenu (`body`, en JSON) est celui des consoles ;
/// la signature porte sur ce texte exact, comme pour une version
/// ([`release`]) : un champ ajouté plus tard ne l'invalide pas. Son numéro
/// croît à chaque modification : on garde la plus récente.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SignedConfig {
    pub v: u8,
    pub etab: String,
    pub serial: u64,
    pub body: String,
    pub sig: String,
}

impl SignedConfig {
    fn signed_bytes(&self) -> Vec<u8> {
        #[derive(Serialize)]
        struct Body<'a> {
            v: u8,
            etab: &'a str,
            serial: u64,
            body: &'a str,
        }
        let mut m = b"surveo-config-v1\0".to_vec();
        let body = Body { v: self.v, etab: &self.etab, serial: self.serial, body: &self.body };
        m.extend_from_slice(&serde_json::to_vec(&body).expect("sérialisation de la configuration"));
        m
    }

    /// La configuration vient-elle de l'établissement ?
    pub fn verify(&self, trust: &Trust) -> Result<()> {
        if self.etab != trust.public.id {
            bail!("configuration d'un autre établissement");
        }
        trust.signed(&self.signed_bytes(), &self.sig).map_err(|_| anyhow!("configuration non signée par l'établissement"))
    }
}

impl Establishment {
    /// Signe ce contenu de la configuration sous ce numéro (RECONF-6).
    pub fn sign_config(&self, serial: u64, body: String) -> SignedConfig {
        let mut c = SignedConfig { v: FORMAT, etab: self.public.id.clone(), serial, body, sig: String::new() };
        c.sig = hex::encode(self.key.sign(&c.signed_bytes()).to_bytes());
        c
    }
}

/// Identifiant aléatoire d'un membre, par exemple `poste-3f9a0c12d4e5`.
pub fn new_member_id(prefix: &str) -> MemberId {
    format!("{prefix}-{}", hex::encode(rand::random::<[u8; 6]>()))
}

/// Identifiant aléatoire court (salle, séance, commande…).
pub fn random_id() -> String {
    hex::encode(rand::random::<[u8; 8]>())
}

/// Nonce d'authentification.
pub fn new_nonce() -> String {
    hex::encode(rand::random::<[u8; 16]>())
}

/// Clé publique Ed25519 écrite en hexadécimal.
pub fn verifying_key(hex_key: &str) -> Result<VerifyingKey> {
    vk_from_hex(hex_key)
}

pub fn verify_hex(key: &VerifyingKey, msg: &[u8], sig: &str) -> Result<()> {
    key.verify(msg, &sig_from_hex(sig)?).map_err(|_| anyhow!("signature invalide"))
}

fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
        if s.len() >= 24 {
            break;
        }
    }
    let s = s.trim_end_matches('-').to_string();
    if s.is_empty() { "etab".into() } else { s }
}

fn vk_from_hex(s: &str) -> Result<VerifyingKey> {
    let bytes: [u8; 32] = hex::decode(s)?.try_into().map_err(|_| anyhow!("clé publique invalide"))?;
    Ok(VerifyingKey::from_bytes(&bytes)?)
}

fn sk_from_hex(s: &str) -> Result<SigningKey> {
    let bytes: [u8; 32] = hex::decode(s)?.try_into().map_err(|_| anyhow!("clé privée invalide"))?;
    Ok(SigningKey::from_bytes(&bytes))
}

fn sig_from_hex(s: &str) -> Result<Signature> {
    let bytes: [u8; 64] = hex::decode(s)?.try_into().map_err(|_| anyhow!("signature invalide"))?;
    Ok(Signature::from_bytes(&bytes))
}

/// Lecture d'un fichier JSON.
pub fn load_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    let text = std::fs::read_to_string(path).with_context(|| format!("lecture de {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("contenu de {}", path.display()))
}

/// Écriture d'un fichier JSON, par remplacement atomique. Un fichier
/// secret n'est lisible que par son propriétaire (Unix).
pub fn save_json<T: Serialize>(path: &Path, value: &T, secret: bool) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    #[cfg(unix)]
    if secret {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = secret;
    std::fs::rename(&tmp, path).with_context(|| format!("écriture de {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn members_of_the_establishment_are_accepted() {
        let etab = Establishment::create("Lycée Jean Moulin");
        assert!(etab.public.id.starts_with("lycee-jean-moulin-"));
        let trust = etab.trust();
        let relay = etab.issue("relais-1", Role::Relay);
        let v = relay.credential.verify(&trust).unwrap();
        assert_eq!((v.role, v.room), (Role::Relay, None));

        let package = etab.package(&"b204".into(), "B204", PosteKind::Salle, vec![]);
        let agent = Identity::enroll_agent(&package, "poste-1").unwrap();
        let v = agent.credential.verify(&trust).unwrap();
        assert_eq!((v.member.as_str(), v.role, v.room.as_deref()), ("poste-1", Role::Agent, Some("b204")));

        let reloaded = Identity::from_file(&agent.to_file()).unwrap();
        assert_eq!(reloaded.member(), "poste-1");
    }

    #[test]
    fn foreign_or_forged_members_are_refused() {
        let etab = Establishment::create("A");
        let other = Establishment::create("B");
        let trust = etab.trust();

        let foreign = other.issue("console-x", Role::Console);
        let e = foreign.credential.verify(&trust).unwrap_err().to_string();
        assert!(e.contains("autre établissement"), "{e}");

        // Certificat recopié sous le nom de l'établissement, mais signé par un autre.
        let mut forged = foreign.credential.clone();
        forged.cert.etab = etab.public.id.clone();
        assert!(forged.verify(&trust).is_err());

        // Un poste qui change de salle invalide sa signature.
        let package = etab.package(&"b204".into(), "B204", PosteKind::Salle, vec![]);
        let mut agent = Identity::enroll_agent(&package, "poste-1").unwrap().credential;
        agent.cert.room = Some("c102".into());
        assert!(agent.verify(&trust).is_err());

        // La clé d'installation ne se connecte pas, et ne certifie pas une console.
        let installer = Identity::from_file(&package.installer).unwrap();
        assert!(installer.credential.verify(&trust).is_err());
        let console_key = SigningKey::generate(&mut rand::rngs::OsRng);
        let cert = Cert::issue(&installer.key, &etab.public.id, "console-y", Role::Console, Some("b204"), &console_key.verifying_key());
        let fake = Credential { cert, via: Some(installer.credential.cert.clone()) };
        assert!(fake.verify(&trust).unwrap_err().to_string().contains("ne peut certifier qu'un poste"));
    }

    #[test]
    fn console_rights_are_signed() {
        let etab = Establishment::create("A");
        let trust = etab.trust();
        let console = etab.issue_console("console-1", "M. Durand", &[Right::Technician, Right::Teacher, Right::Teacher]);
        let v = console.credential.verify(&trust).unwrap();
        assert_eq!(v.rights, vec![Right::Teacher, Right::Technician]);

        // S'attribuer un rôle invalide la signature.
        let mut forged = console.credential.clone();
        forged.cert.rights.push(Right::Establishment);
        assert!(forged.verify(&trust).is_err());

        // Un poste ne détient aucun rôle.
        let package = etab.package(&"b204".into(), "B204", PosteKind::Salle, vec![]);
        let mut agent = Identity::enroll_agent(&package, "poste-1").unwrap().credential;
        agent.cert.rights = vec![Right::Teacher];
        assert!(agent.verify(&trust).unwrap_err().to_string().contains("seule une console"));
    }

    #[test]
    fn an_older_console_keeps_its_signature_and_gains_rights() {
        let etab = Establishment::create("A");
        let trust = etab.trust();
        // Certificat d'avant les rôles : sa forme enregistrée n'a pas de
        // champ `rights`, et sa signature reste valable.
        let old = etab.issue("console-1", Role::Console);
        let text = serde_json::to_string(&old.to_file()).unwrap();
        assert!(!text.contains("rights"));
        let reloaded = Identity::from_file(&serde_json::from_str(&text).unwrap()).unwrap();
        assert!(reloaded.credential.verify(&trust).unwrap().rights.is_empty());

        let renewed = etab.recertify_console(&reloaded, &Right::ALL);
        assert_eq!(renewed.member(), "console-1");
        assert!(!serde_json::to_string(&renewed.credential).unwrap().contains("name"), "sans nom, la forme d'avant");
        assert_eq!(renewed.credential.cert.pubkey, old.credential.cert.pubkey);
        assert_eq!(renewed.credential.verify(&trust).unwrap().rights, Right::ALL.to_vec());
    }

    #[test]
    fn a_console_name_is_signed() {
        let etab = Establishment::create("A");
        let trust = etab.trust();
        let c = etab.issue_console("console-1", "Mme Martin", &[Right::Teacher]);
        assert_eq!(c.credential.verify(&trust).unwrap().name, "Mme Martin");
        let mut forged = c.credential.clone();
        forged.cert.name = "M. Durand".into();
        assert!(forged.verify(&trust).is_err());
        // Un poste ne porte pas de nom signé.
        let relay = etab.issue("relais", Role::Relay);
        let mut named = relay.credential.clone();
        named.cert.name = "relais".into();
        assert!(named.verify(&trust).is_err());
    }

    #[test]
    fn revocations_are_signed_and_grow() {
        let etab = Establishment::create("A");
        let trust = etab.trust();
        let r1 = etab.revoke(None, "console-2");
        r1.verify(&trust).unwrap();
        let r2 = etab.revoke(Some(&r1), "console-3");
        assert_eq!((r2.serial, r2.members.clone()), (2, vec!["console-2".to_string(), "console-3".to_string()]));
        assert!(r2.contains("console-3") && !r2.contains("console-1"));
        assert_eq!(etab.revoke(Some(&r2), "console-2").members.len(), 2);

        // Une console ne se retire pas de la liste, et un autre
        // établissement n'y ajoute rien.
        let mut forged = r2.clone();
        forged.members.retain(|m| m != "console-2");
        assert!(forged.verify(&trust).is_err());
        let other = Establishment::create("B").revoke(None, "console-1");
        assert!(other.verify(&trust).is_err());
    }

    #[test]
    fn the_configuration_is_signed_by_the_establishment() {
        let etab = Establishment::create("A");
        let trust = etab.trust();
        let c = etab.sign_config(3, r#"{"rooms":[]}"#.into());
        c.verify(&trust).unwrap();
        let reloaded: SignedConfig = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        reloaded.verify(&trust).unwrap();

        // Contenu ou numéro retouchés, autre établissement : refusés.
        let mut forged = c.clone();
        forged.body = r#"{"rooms":[{"name":"X"}]}"#.into();
        assert!(forged.verify(&trust).is_err());
        let mut bumped = c.clone();
        bumped.serial = 4;
        assert!(bumped.verify(&trust).is_err());
        let other = Establishment::create("B").sign_config(3, c.body.clone());
        assert!(other.verify(&trust).unwrap_err().to_string().contains("autre établissement"));
    }
}
