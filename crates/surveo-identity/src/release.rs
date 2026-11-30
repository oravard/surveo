//! Versions de Surveo signées par le projet (SPEC.md, MAJ-2 ; IMPL.md,
//! 7.5).
//!
//! Chaque programme livré (agent ou console, pour un système) est décrit
//! par un [`Release`] : produit, système, version, taille et empreinte
//! SHA-256. Cette description est signée par la **clé du projet**, qui ne
//! sert qu'à cela et que seul le projet détient ; sa partie publique
//! ([`PROJECT_KEY`]) est inscrite dans chaque programme. Un relais, même
//! compromis, ne peut donc pousser aucun code que le projet n'a pas
//! signé. La clé d'établissement n'y suffit pas : elle n'est pas faite
//! pour signer du code.
//!
//! La signature porte sur le texte JSON exact de la description, et non
//! sur sa relecture : un champ ajouté par une version future n'invalide
//! pas la signature aux yeux d'un poste plus ancien.

use anyhow::{anyhow, bail, Result};
use ed25519_dalek::{Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::path::Path;
use surveo_protocol::version_cmp;

/// Clé publique du projet Surveo, qui signe les versions livrées.
pub const PROJECT_KEY: &str = "a8ba307d6565049f7f481e208960abe2776dc1db36228add88c5d84e65526bd2";

const LABEL: &[u8] = b"surveo-release-v1\0";
const FORMAT: u8 = 1;

/// Extension du fichier qui accompagne un programme livré : sa
/// description signée ([`SignedRelease`]).
pub const RELEASE_EXT: &str = "maj";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Product {
    Agent,
    Console,
}

impl Product {
    /// Nom du programme, sans l'extension du système.
    pub fn program(self) -> &'static str {
        match self {
            Product::Agent => "surveo-agent",
            Product::Console => "surveo-console",
        }
    }
}

/// Description d'un programme livré.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub v: u8,
    pub product: Product,
    /// `windows-x86_64`, `linux-x86_64` (`surveo_protocol::this_platform`).
    pub platform: String,
    pub version: String,
    pub size: u64,
    pub sha256: String,
}

impl Release {
    pub fn new(product: Product, platform: &str, version: &str, size: u64, sha256: &str) -> Self {
        Self { v: FORMAT, product, platform: platform.into(), version: version.into(), size, sha256: sha256.into() }
    }

    /// Ce programme peut-il remplacer `product` en version `current` sur
    /// `platform` ? Rend le motif du refus, en français.
    pub fn fits(&self, product: Product, platform: &str, current: &str) -> Result<()> {
        if self.product != product {
            bail!("ce n'est pas une mise à jour de ce programme");
        }
        if self.platform != platform {
            bail!("mise à jour pour un autre système ({}, ce poste : {platform})", self.platform);
        }
        match version_cmp(&self.version, current) {
            Some(std::cmp::Ordering::Greater) => Ok(()),
            Some(_) => bail!("version {} pas plus récente que la version installée ({current})", self.version),
            None => bail!("version illisible ({})", self.version),
        }
    }
}

/// Description signée, telle qu'elle voyage et qu'elle est rangée à côté
/// du programme (`surveo-agent-0.5.0-linux-x86_64.maj`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SignedRelease {
    /// Texte JSON de la [`Release`].
    pub manifest: String,
    pub sig: String,
}

impl SignedRelease {
    /// Vérifie la signature avec la clé `key`, puis rend la description.
    pub fn verify(&self, key: &VerifyingKey) -> Result<Release> {
        let mut m = LABEL.to_vec();
        m.extend_from_slice(self.manifest.as_bytes());
        crate::verify_hex(key, &m, &self.sig).map_err(|_| anyhow!("signature du projet Surveo invalide"))?;
        let r: Release = serde_json::from_str(&self.manifest).map_err(|e| anyhow!("description illisible ({e})"))?;
        if r.v != FORMAT {
            bail!("description d'un format inconnu ({})", r.v);
        }
        Ok(r)
    }

    pub fn load(path: &Path) -> Result<Self> {
        crate::load_json(path)
    }
}

/// Module de détection de harcèlement et de détresse (SPEC.md, SENS-13 ;
/// IMPL.md, 5.3) : le modèle, le moteur d'analyse de chaque système et ce
/// dont il dépend, livrés avec la console et signés par la clé du projet,
/// comme un programme. Un relais ne peut donc pas faire analyser les textes
/// d'un poste par un autre modèle.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Module {
    pub v: u8,
    /// `vigilance`.
    pub module: String,
    /// Version du modèle : un poste qui l'a déjà ne retélécharge rien.
    pub version: String,
    /// Classes du modèle, dans l'ordre de ses sorties (`neutre`,
    /// `toxique`, `détresse`, `harcèlement`).
    pub labels: Vec<String>,
    pub files: Vec<ModuleFile>,
}

/// Fichier d'un module. Sans système, il sert à tous (le modèle) ; sinon
/// au seul système nommé (ONNX Runtime et ses bibliothèques).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ModuleFile {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    pub size: u64,
    pub sha256: String,
}

impl Module {
    /// Fichiers dont un poste de ce système a besoin.
    pub fn files_for<'a>(&'a self, platform: &'a str) -> impl Iterator<Item = &'a ModuleFile> + 'a {
        self.files.iter().filter(move |f| f.platform.as_deref().is_none_or(|p| p == platform))
    }

    /// Un nom de fichier sans chemin : il ne peut pas sortir du dossier du
    /// module, sur le poste comme sur la console.
    fn check(&self) -> Result<()> {
        for f in &self.files {
            let ok = !f.name.is_empty() && f.name != "." && f.name != ".." && !f.name.contains(['/', '\\', ':', '\0']);
            if !ok {
                bail!("nom de fichier refusé dans le module : {}", f.name);
            }
        }
        Ok(())
    }
}

const MODULE_LABEL: &[u8] = b"surveo-module-v1\0";

/// Nom du fichier qui porte la description signée d'un module, dans son
/// dossier.
pub const MODULE_FILE: &str = "module.maj";

/// Description signée d'un module ([`Module`]), comme [`SignedRelease`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SignedModule {
    pub manifest: String,
    pub sig: String,
}

impl SignedModule {
    pub fn verify(&self, key: &VerifyingKey) -> Result<Module> {
        let mut m = MODULE_LABEL.to_vec();
        m.extend_from_slice(self.manifest.as_bytes());
        crate::verify_hex(key, &m, &self.sig).map_err(|_| anyhow!("signature du projet Surveo invalide"))?;
        let module: Module = serde_json::from_str(&self.manifest).map_err(|e| anyhow!("description illisible ({e})"))?;
        if module.v != FORMAT {
            bail!("description d'un format inconnu ({})", module.v);
        }
        module.check()?;
        Ok(module)
    }

    pub fn load(path: &Path) -> Result<Self> {
        crate::load_json(path)
    }
}

/// Clé publique du projet, inscrite dans les programmes.
pub fn project_key() -> VerifyingKey {
    crate::verifying_key(PROJECT_KEY).expect("clé du projet")
}

/// Clé privée du projet : elle ne quitte pas le poste qui construit les
/// versions.
pub struct ProjectKey(SigningKey);

#[derive(Serialize, Deserialize)]
struct ProjectKeyFile {
    public: String,
    secret: String,
}

impl ProjectKey {
    pub fn generate() -> Self {
        Self(SigningKey::generate(&mut rand::rngs::OsRng))
    }

    pub fn public_hex(&self) -> String {
        hex::encode(self.0.verifying_key().to_bytes())
    }

    pub fn verifying_key(&self) -> VerifyingKey {
        self.0.verifying_key()
    }

    pub fn load(path: &Path) -> Result<Self> {
        let f: ProjectKeyFile = crate::load_json(path)?;
        let key = crate::sk_from_hex(&f.secret)?;
        if hex::encode(key.verifying_key().to_bytes()) != f.public {
            bail!("clé du projet incohérente");
        }
        Ok(Self(key))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        crate::save_json(path, &ProjectKeyFile { public: self.public_hex(), secret: hex::encode(self.0.to_bytes()) }, true)
    }

    pub fn sign(&self, release: &Release) -> SignedRelease {
        let manifest = serde_json::to_string(release).expect("description d'une version");
        let mut m = LABEL.to_vec();
        m.extend_from_slice(manifest.as_bytes());
        SignedRelease { manifest, sig: hex::encode(self.0.sign(&m).to_bytes()) }
    }

    pub fn sign_module(&self, module: &Module) -> SignedModule {
        let manifest = serde_json::to_string(module).expect("description d'un module");
        let mut m = MODULE_LABEL.to_vec();
        m.extend_from_slice(manifest.as_bytes());
        SignedModule { manifest, sig: hex::encode(self.0.sign(&m).to_bytes()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(version: &str) -> Release {
        Release::new(Product::Agent, "linux-x86_64", version, 3, "ab")
    }

    #[test]
    fn signed_releases_are_checked() {
        let key = ProjectKey::generate();
        let signed = key.sign(&release("0.5.1"));
        assert_eq!(signed.verify(&key.verifying_key()).unwrap(), release("0.5.1"));

        // Une autre clé, ou une description retouchée, sont refusées.
        let other = ProjectKey::generate();
        assert!(signed.verify(&other.verifying_key()).unwrap_err().to_string().contains("signature"));
        let mut tampered = signed.clone();
        tampered.manifest = tampered.manifest.replace("0.5.1", "0.9.0");
        assert!(tampered.verify(&key.verifying_key()).is_err());

        // Un champ ajouté par une version future garde la signature valable.
        let mut later = signed.manifest.clone();
        later.insert_str(later.len() - 1, r#","notes":"x""#);
        let m = [LABEL, later.as_bytes()].concat();
        let sig = hex::encode(key.0.sign(&m).to_bytes());
        assert_eq!(SignedRelease { manifest: later, sig }.verify(&key.verifying_key()).unwrap(), release("0.5.1"));
    }

    #[test]
    fn only_newer_versions_for_the_same_system_fit() {
        let r = release("0.5.1");
        assert!(r.fits(Product::Agent, "linux-x86_64", "0.5.0").is_ok());
        assert!(r.fits(Product::Agent, "linux-x86_64", "0.5.1").unwrap_err().to_string().contains("pas plus récente"));
        assert!(r.fits(Product::Agent, "windows-x86_64", "0.5.0").unwrap_err().to_string().contains("autre système"));
        assert!(r.fits(Product::Console, "linux-x86_64", "0.5.0").is_err());
    }

    fn module() -> Module {
        let file = |name: &str, platform: Option<&str>| ModuleFile { name: name.into(), platform: platform.map(Into::into), size: 3, sha256: "ab".into() };
        Module {
            v: FORMAT,
            module: "vigilance".into(),
            version: "1".into(),
            labels: vec!["neutre".into(), "détresse".into()],
            files: vec![file("modele.onnx", None), file("libonnxruntime.so", Some("linux-x86_64")), file("onnxruntime.dll", Some("windows-x86_64"))],
        }
    }

    #[test]
    fn signed_modules_are_checked_and_split_by_system() {
        let key = ProjectKey::generate();
        let signed = key.sign_module(&module());
        let m = signed.verify(&key.verifying_key()).unwrap();
        let names = |p| m.files_for(p).map(|f| f.name.clone()).collect::<Vec<_>>();
        assert_eq!(names("linux-x86_64"), ["modele.onnx", "libonnxruntime.so"]);
        assert_eq!(names("windows-x86_64"), ["modele.onnx", "onnxruntime.dll"]);

        // Une autre clé, une description retouchée, ou une version signée
        // présentée comme un module sont refusées.
        assert!(signed.verify(&ProjectKey::generate().verifying_key()).is_err());
        let tampered = SignedModule { manifest: signed.manifest.replace("\"1\"", "\"2\""), sig: signed.sig.clone() };
        assert!(tampered.verify(&key.verifying_key()).is_err());
        let release = key.sign(&release("0.12.0"));
        assert!(SignedModule { manifest: release.manifest, sig: release.sig }.verify(&key.verifying_key()).is_err());

        // Un nom de fichier qui sortirait du dossier du module est refusé.
        let mut evil = module();
        evil.files[0].name = "../surveo-agent".into();
        assert!(key.sign_module(&evil).verify(&key.verifying_key()).unwrap_err().to_string().contains("refusé"));
    }

    #[test]
    fn the_project_key_is_readable() {
        let _ = project_key();
    }
}
