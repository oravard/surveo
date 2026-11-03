//! Appairage d'une console par code (SPEC.md, 6.5 ; IMPL.md, 6.4).
//!
//! Le code engendré par une console qui détient la clé d'établissement
//! sert de mot de passe à un échange SPAKE2 : les deux côtés n'en tirent
//! la même clé que s'ils connaissent le même code. Ni celui qui écoute,
//! ni celui qui se fait passer pour l'un d'eux n'apprend de quoi deviner
//! le code hors ligne (PAIR-9) : chaque essai passe par la console qui
//! appaire, qui n'en admet que trois (PAIR-7).
//!
//! 1. la nouvelle console envoie son message SPAKE2 ;
//! 2. la console qui appaire répond par le sien ;
//! 3. la nouvelle console envoie, scellés par la clé commune, sa clé
//!    publique et son nom ([`PairRequest`]) ;
//! 4. la console qui appaire les ouvre — un échec veut dire un code
//!    erroné — et renvoie, scellés, le certificat de la nouvelle console
//!    et ce qu'il lui faut pour rejoindre l'établissement ([`PairGrant`]).
//!
//! La clé commune ne sert qu'à ces deux messages, un dans chaque sens.

use crate::{Credential, EstablishmentFile, EtabPublic};
use anyhow::{anyhow, bail, Result};
use base64::Engine as _;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use ed25519_dalek::SigningKey;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use spake2::{Ed25519Group, Spake2};

/// Huit caractères, sans 0, O, 1 ni I (PAIR-7) : 40 bits.
const ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
const CODE_LEN: usize = 8;

/// Durée de validité d'un code (PAIR-7).
pub const CODE_TTL_MS: u64 = 10 * 60_000;
/// Saisies erronées après lesquelles le code est annulé (PAIR-7).
pub const MAX_FAILURES: u32 = 3;

/// Nouveau code, écrit `K7QM-4TZP`.
pub fn new_code() -> String {
    let bytes: [u8; CODE_LEN] = rand::random();
    let chars: String = bytes.iter().map(|b| ALPHABET[(*b & 31) as usize] as char).collect();
    format!("{}-{}", &chars[..4], &chars[4..])
}

/// Code tel que l'enseignant le saisit (« k7qm 4tzp ») ramené à sa forme
/// écrite ; rien s'il ne peut pas en être un.
pub fn normalize_code(input: &str) -> Option<String> {
    let chars: String = input.chars().filter(|c| !c.is_whitespace() && *c != '-').flat_map(char::to_uppercase).collect();
    let ok = chars.len() == CODE_LEN && chars.bytes().all(|b| ALPHABET.contains(&b));
    ok.then(|| format!("{}-{}", &chars[..4], &chars[4..]))
}

/// Ce que la nouvelle console envoie, scellé : la clé publique qu'elle a
/// créée, et le nom de son enseignant.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PairRequest {
    pub pubkey: String,
    pub name: String,
    /// Version de la console, pour le journal.
    pub version: String,
}

/// Ce que la console qui appaire renvoie, scellé.
#[derive(Serialize, Deserialize, Clone)]
pub struct PairGrant {
    pub etab: EtabPublic,
    /// Certificat de la nouvelle console, pour la clé de sa demande.
    pub credential: Credential,
    /// Clé d'établissement, si le code accorde le rôle établissement
    /// (PAIR-10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub establishment: Option<EstablishmentFile>,
    /// Adresses du relais de l'établissement.
    pub relays: Vec<String>,
    /// Ce que la console transmet en plus : ses salles et ses plans.
    #[serde(default)]
    pub extra: serde_json::Value,
}

/// Sans la clé d'établissement, qui ne s'écrit jamais dans un journal.
impl std::fmt::Debug for PairGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairGrant")
            .field("etab", &self.etab.id)
            .field("member", &self.credential.cert.member)
            .field("rights", &self.credential.cert.rights)
            .field("establishment", &self.establishment.is_some())
            .field("relays", &self.relays)
            .finish()
    }
}

/// Échange SPAKE2 en cours, d'un côté ou de l'autre.
pub struct Exchange(Spake2<Ed25519Group>);

impl Exchange {
    /// Commence l'échange avec ce code ; rend le message à envoyer, en
    /// hexadécimal.
    pub fn start(code: &str) -> Result<(Exchange, String)> {
        let code = normalize_code(code).ok_or_else(|| anyhow!("code d'appairage mal formé"))?;
        let (state, msg) = Spake2::<Ed25519Group>::start_symmetric(&spake2::Password::new(code.as_bytes()), &spake2::Identity::new(b"surveo-pairing-v1"));
        Ok((Exchange(state), hex::encode(msg)))
    }

    /// Termine l'échange avec le message de l'autre côté.
    pub fn finish(self, peer: &str) -> Result<Sealer> {
        let peer = hex::decode(peer).map_err(|_| anyhow!("message d'appairage illisible"))?;
        let key = self.0.finish(&peer).map_err(|_| anyhow!("message d'appairage illisible"))?;
        let mut h = Sha256::new();
        h.update(b"surveo-pairing-seal-v1\0");
        h.update(&key);
        Ok(Sealer(ChaCha20Poly1305::new(Key::from_slice(&h.finalize()))))
    }
}

/// Sceau des deux messages de l'appairage, tiré de la clé commune.
pub struct Sealer(ChaCha20Poly1305);

/// Sens d'un message : chaque nonce ne sert qu'une fois.
const TO_ISSUER: u8 = 1;
const TO_NEWCOMER: u8 = 2;

impl Sealer {
    fn seal<T: Serialize>(&self, dir: u8, v: &T) -> String {
        let plain = serde_json::to_vec(v).expect("sérialisation d'un message d'appairage");
        let sealed = self.0.encrypt(Nonce::from_slice(&[dir; 12]), plain.as_slice()).expect("scellement");
        base64::engine::general_purpose::STANDARD.encode(sealed)
    }

    fn open<T: DeserializeOwned>(&self, dir: u8, text: &str) -> Result<T> {
        let sealed = base64::engine::general_purpose::STANDARD.decode(text).map_err(|_| anyhow!("message d'appairage illisible"))?;
        let Ok(plain) = self.0.decrypt(Nonce::from_slice(&[dir; 12]), sealed.as_slice()) else {
            bail!("code d'appairage incorrect");
        };
        serde_json::from_slice(&plain).map_err(|_| anyhow!("message d'appairage illisible"))
    }

    pub fn seal_request(&self, r: &PairRequest) -> String {
        self.seal(TO_ISSUER, r)
    }

    /// Un échec veut dire que la nouvelle console n'a pas le même code.
    pub fn open_request(&self, text: &str) -> Result<PairRequest> {
        self.open(TO_ISSUER, text)
    }

    pub fn seal_grant(&self, g: &PairGrant) -> String {
        self.seal(TO_NEWCOMER, g)
    }

    pub fn open_grant(&self, text: &str) -> Result<PairGrant> {
        self.open(TO_NEWCOMER, text)
    }
}

/// Clé d'une nouvelle console : la partie privée, à garder, et la partie
/// publique, à faire certifier ; en hexadécimal.
pub fn new_key() -> (String, String) {
    let key = SigningKey::generate(&mut rand::rngs::OsRng);
    (hex::encode(key.to_bytes()), hex::encode(key.verifying_key().to_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Establishment, Identity, IdentityFile};
    use surveo_protocol::Right;

    #[test]
    fn codes_are_short_and_forgiving() {
        let c = new_code();
        assert_eq!(c.len(), 9);
        assert_eq!(normalize_code(&c).as_deref(), Some(c.as_str()));
        assert_eq!(normalize_code(" k7qm 4tzp ").as_deref(), Some("K7QM-4TZP"));
        assert_eq!(normalize_code("K7QM-4TZ"), None);
        assert_eq!(normalize_code("K7QM-4TZ0"), None, "pas de zéro");
    }

    fn exchange(code_a: &str, code_b: &str) -> (Sealer, Sealer) {
        let (a, ma) = Exchange::start(code_a).unwrap();
        let (b, mb) = Exchange::start(code_b).unwrap();
        (a.finish(&mb).unwrap(), b.finish(&ma).unwrap())
    }

    #[test]
    fn the_same_code_gives_a_console_its_certificate() {
        let etab = Establishment::create("Lycée");
        let (newcomer, issuer) = exchange("K7QM-4TZP", "k7qm4tzp");
        let (secret, pubkey) = new_key();
        let req = issuer.open_request(&newcomer.seal_request(&PairRequest { pubkey: pubkey.clone(), name: "Mme Martin".into(), version: "0.6.0".into() })).unwrap();
        assert_eq!(req.name, "Mme Martin");
        let credential = etab.certify_console("console-2", &req.name, &[Right::Teacher], &req.pubkey).unwrap();
        let grant = PairGrant { etab: etab.public.clone(), credential, establishment: None, relays: vec!["10.0.0.1:47824".into()], extra: serde_json::json!({"salles": []}) };
        let got = newcomer.open_grant(&issuer.seal_grant(&grant)).unwrap();

        // La nouvelle console assemble son identité avec sa clé privée.
        let id = Identity::from_file(&IdentityFile { credential: got.credential, secret }).unwrap();
        let v = id.credential.verify(&crate::Trust::new(got.etab).unwrap()).unwrap();
        assert_eq!((v.name.as_str(), v.rights), ("Mme Martin", vec![Right::Teacher]));
        assert_eq!(got.relays, vec!["10.0.0.1:47824"]);
    }

    #[test]
    fn a_wrong_code_opens_nothing() {
        let (newcomer, issuer) = exchange("K7QM-4TZP", "K7QM-4TZQ");
        let sealed = newcomer.seal_request(&PairRequest { pubkey: "00".into(), name: "x".into(), version: "0".into() });
        assert!(issuer.open_request(&sealed).unwrap_err().to_string().contains("code d'appairage incorrect"));
        // Un message renvoyé dans l'autre sens ne s'ouvre pas non plus.
        let (newcomer, _) = exchange("K7QM-4TZP", "K7QM-4TZP");
        let sealed = newcomer.seal_request(&PairRequest { pubkey: "00".into(), name: "x".into(), version: "0".into() });
        assert!(newcomer.open_grant(&sealed).is_err());
    }
}
