//! Version proposée, vérifiée et tirée (SPEC.md, MAJ-1 à MAJ-4 ; IMPL.md,
//! 7.5). Écrit pour l'agent ; la console jointe s'en sert aussi pour la
//! sienne (MAJ-9 ; IMPL.md, 7.7), avec [`Product::Console`].
//!
//! La console propose une version ([`Command::Update`]). Avant de rien
//! tirer, l'agent vérifie qu'elle est signée par le projet Surveo, qu'elle
//! est faite pour son système et plus récente que la sienne (MAJ-2). Il
//! tire ensuite le programme morceau par morceau, comme un fichier
//! distribué, puis vérifie son empreinte. La version prête attend que le
//! poste ne soit dans aucune séance (MAJ-4) ; elle est rangée avec sa
//! description signée, et s'installe aussi au démarrage suivant. Tout
//! reste dans le dossier de l'agent, sans droits d'administration
//! (MAJ-3).
//!
//! | Fichier | Contenu |
//! |---|---|
//! | `maj/<version>.part` | version en cours de téléchargement |
//! | `maj/surveo-agent-<version>` | version prête, vérifiée (`surveo-console-<version>` pour une console) |
//! | `maj/prete.json` | sa description signée, revérifiée au démarrage |

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use surveo_identity::release::{Product, Release, SignedRelease};
use surveo_identity::{load_json, save_json, VerifyingKey};
use surveo_platform::files::{self, Hasher};
use surveo_protocol::*;
use tokio::sync::mpsc;

/// Sans morceau reçu pendant ce délai, le téléchargement est redemandé là
/// où il en était.
const FETCH_TIMEOUT_MS: u64 = 10_000;
const READY_FILE: &str = "prete.json";

/// Version prête à installer : le programme, vérifié.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ready {
    pub version: String,
    pub path: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct ReadyFile {
    manifest: String,
    sig: String,
    path: PathBuf,
}

struct Download {
    offer: UpdateOffer,
    release: Release,
    part: PathBuf,
    received: u64,
    hasher: Hasher,
    asked_ms: u64,
}

pub struct Updater {
    dir: PathBuf,
    key: VerifyingKey,
    /// Programme mis à jour : l'agent, ou la console.
    product: Product,
    /// Version et système de cet agent.
    version: String,
    platform: String,
    tx: mpsc::UnboundedSender<AgentMsg>,
    download: Option<Download>,
    ready: Option<(Ready, ReadyFile)>,
}

impl Updater {
    /// Reprend une version prête d'un démarrage précédent, si elle est
    /// toujours valable : signée, plus récente que celle-ci, intacte.
    pub fn new(dir: &Path, key: VerifyingKey, product: Product, version: &str, platform: &str, tx: mpsc::UnboundedSender<AgentMsg>) -> Self {
        let dir = dir.join("maj");
        let mut u = Self { dir, key, product, version: version.into(), platform: platform.into(), tx, download: None, ready: None };
        if let Ok(f) = load_json::<ReadyFile>(&u.dir.join(READY_FILE)) {
            match u.check_ready(&f) {
                Ok(r) => u.ready = Some((r, f)),
                Err(e) => log::info!("version gardée écartée : {e}"),
            }
        }
        if u.ready.is_none() {
            // Rien à garder : téléchargements interrompus, version installée.
            let _ = std::fs::remove_dir_all(&u.dir);
        }
        u
    }

    fn check_ready(&self, f: &ReadyFile) -> Result<Ready, String> {
        let release = self.check(&f.manifest, &f.sig)?;
        let data = std::fs::read(&f.path).map_err(|e| format!("{e}"))?;
        if data.len() as u64 != release.size || files::sha256_hex(&data) != release.sha256 {
            return Err("programme abîmé".into());
        }
        Ok(Ready { version: release.version, path: f.path.clone() })
    }

    /// Signature du projet, système et version (MAJ-2).
    fn check(&self, manifest: &str, sig: &str) -> Result<Release, String> {
        let release = SignedRelease { manifest: manifest.into(), sig: sig.into() }.verify(&self.key).map_err(|e| format!("{e:#}"))?;
        release.fits(self.product, &self.platform, &self.version).map_err(|e| format!("{e:#}"))?;
        Ok(release)
    }

    /// Version proposée par la console : refusée avec son motif, ou
    /// téléchargée.
    pub fn offer(&mut self, offer: UpdateOffer, now: u64) -> Result<(), String> {
        let release = self.check(&offer.manifest, &offer.sig).inspect_err(|e| log::warn!("mise à jour refusée : {e}"))?;
        if offer.file.size != release.size || offer.file.sha256 != release.sha256 {
            return Err("le fichier proposé ne correspond pas à la version signée".into());
        }
        if let Some((r, _)) = &self.ready {
            if r.version == release.version {
                self.send(AgentMsg::Updating { version: r.version.clone(), state: UpdateState::Ready });
                return Ok(());
            }
        }
        if self.download.as_ref().is_some_and(|d| d.offer.file.id == offer.file.id) {
            return Ok(());
        }
        std::fs::create_dir_all(&self.dir).map_err(|e| format!("{e}"))?;
        let part = self.dir.join(format!("{}.part", release.version));
        std::fs::File::create(&part).map_err(|e| format!("{e}"))?;
        log::info!("mise à jour {} : téléchargement", release.version);
        self.download = Some(Download { offer, release, part, received: 0, hasher: Hasher::default(), asked_ms: now });
        self.fetch(now);
        Ok(())
    }

    fn send(&self, m: AgentMsg) {
        let _ = self.tx.send(m);
    }

    fn fetch(&mut self, now: u64) {
        let Some(d) = self.download.as_mut() else { return };
        d.asked_ms = now;
        let len = (d.release.size - d.received).min(CHUNK_SIZE as u64) as u32;
        let m = AgentMsg::Fetch { file: d.offer.file.id.clone(), offset: d.received, len };
        self.send(m);
    }

    /// Morceau reçu : rend `true` s'il appartient à la mise à jour.
    pub fn chunk(&mut self, file: &str, offset: u64, data: &[u8], now: u64) -> bool {
        let Some(d) = self.download.as_mut().filter(|d| d.offer.file.id == file) else { return false };
        if offset != d.received || data.is_empty() || d.received + data.len() as u64 > d.release.size {
            return true;
        }
        let written = std::fs::OpenOptions::new().append(true).open(&d.part).and_then(|mut f| std::io::Write::write_all(&mut f, data));
        if let Err(e) = written {
            self.fail(format!("écriture impossible ({e})"));
            return true;
        }
        d.hasher.update(data);
        d.received += data.len() as u64;
        if d.received < d.release.size {
            self.fetch(now);
        } else {
            self.finish();
        }
        true
    }

    fn fail(&mut self, reason: String) {
        if let Some(d) = self.download.take() {
            log::warn!("mise à jour {} : {reason}", d.release.version);
            let _ = std::fs::remove_file(&d.part);
            self.send(AgentMsg::Updating { version: d.release.version, state: UpdateState::Failed { reason } });
        }
    }

    fn finish(&mut self) {
        let Some(d) = self.download.as_ref() else { return };
        if d.hasher.clone().finish() != d.release.sha256 {
            self.fail("arrivée abîmée".into());
            return;
        }
        let d = self.download.take().expect("téléchargement en cours");
        let program = self.product.program();
        let name = if cfg!(windows) { format!("{program}-{}.exe", d.release.version) } else { format!("{program}-{}", d.release.version) };
        let path = self.dir.join(name);
        let f = ReadyFile { manifest: d.offer.manifest.clone(), sig: d.offer.sig.clone(), path: path.clone() };
        let kept = std::fs::rename(&d.part, &path).map_err(anyhow::Error::from).and_then(|_| save_json(&self.dir.join(READY_FILE), &f, false));
        if let Err(e) = kept {
            let _ = std::fs::remove_file(&d.part);
            self.send(AgentMsg::Updating { version: d.release.version, state: UpdateState::Failed { reason: format!("{e:#}") } });
            return;
        }
        log::info!("mise à jour {} prête", d.release.version);
        self.send(AgentMsg::Updating { version: d.release.version.clone(), state: UpdateState::Ready });
        self.ready = Some((Ready { version: d.release.version, path }, f));
    }

    pub fn ready(&self) -> Option<&Ready> {
        self.ready.as_ref().map(|(r, _)| r)
    }

    /// Téléchargement en cours : version, octets reçus et taille.
    pub fn progress(&self) -> Option<(&str, u64, u64)> {
        self.download.as_ref().map(|d| (d.release.version.as_str(), d.received, d.release.size))
    }

    /// La version est installée (sans relance, en essai).
    pub fn installed(&mut self) {
        self.ready = None;
    }

    /// L'installation a échoué : la version est oubliée, la console la
    /// reproposera.
    pub fn failed(&mut self, reason: String) {
        if let Some((r, _)) = self.ready.take() {
            let _ = std::fs::remove_dir_all(&self.dir);
            self.send(AgentMsg::Updating { version: r.version, state: UpdateState::Failed { reason } });
        }
    }

    /// Reprise après une coupure : le morceau attendu est redemandé, et la
    /// console apprend qu'une version attend la fin de la séance.
    pub fn set_connected(&mut self, now: u64) {
        if self.download.is_some() {
            self.fetch(now);
        }
        if let Some((r, _)) = &self.ready {
            self.send(AgentMsg::Updating { version: r.version.clone(), state: UpdateState::Ready });
        }
    }

    /// Redemande un morceau qui ne vient pas.
    pub fn tick(&mut self, now: u64) {
        if self.download.as_ref().is_some_and(|d| now >= d.asked_ms + FETCH_TIMEOUT_MS) {
            self.fetch(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use surveo_identity::random_id;
    use surveo_identity::release::ProjectKey;

    const T0: u64 = 1_000_000;

    struct Rig {
        key: ProjectKey,
        dir: PathBuf,
        rx: mpsc::UnboundedReceiver<AgentMsg>,
        u: Updater,
    }

    fn rig() -> Rig {
        let key = ProjectKey::generate();
        let dir = std::env::temp_dir().join(format!("surveo-maj-{}", random_id()));
        let (tx, rx) = mpsc::unbounded_channel();
        let u = Updater::new(&dir, key.verifying_key(), Product::Agent, "0.5.0", "linux-x86_64", tx);
        Rig { key, dir, rx, u }
    }

    fn offer(key: &ProjectKey, version: &str, platform: &str, data: &[u8]) -> UpdateOffer {
        let sha = files::sha256_hex(data);
        let s = key.sign(&Release::new(Product::Agent, platform, version, data.len() as u64, &sha));
        UpdateOffer { manifest: s.manifest, sig: s.sig, file: FileOffer { id: format!("maj-{version}"), name: "surveo-agent".into(), size: data.len() as u64, sha256: sha } }
    }

    /// Sert les morceaux demandés, comme la console.
    fn serve(r: &mut Rig, data: &[u8]) -> Vec<AgentMsg> {
        let mut other = vec![];
        while let Ok(m) = r.rx.try_recv() {
            match m {
                AgentMsg::Fetch { file, offset, len } => {
                    let end = (offset as usize + len as usize).min(data.len());
                    assert!(r.u.chunk(&file, offset, &data[offset as usize..end], T0));
                }
                m => other.push(m),
            }
        }
        other
    }

    #[test]
    fn a_signed_newer_version_is_downloaded_and_kept() {
        let mut r = rig();
        let data = vec![7u8; 3 * CHUNK_SIZE as usize + 10];
        r.u.offer(offer(&r.key, "0.5.1", "linux-x86_64", &data), T0).unwrap();
        let msgs = serve(&mut r, &data);
        assert_eq!(msgs, vec![AgentMsg::Updating { version: "0.5.1".into(), state: UpdateState::Ready }]);
        let ready = r.u.ready().unwrap().clone();
        assert_eq!(std::fs::read(&ready.path).unwrap(), data);

        // Gardée après un redémarrage, et revérifiée.
        let (tx, _rx) = mpsc::unbounded_channel();
        let again = Updater::new(&r.dir, r.key.verifying_key(), Product::Agent, "0.5.0", "linux-x86_64", tx);
        assert_eq!(again.ready(), Some(&ready));
        // Une fois installée, elle n'a plus lieu d'être.
        let (tx, _rx) = mpsc::unbounded_channel();
        let installed = Updater::new(&r.dir, r.key.verifying_key(), Product::Agent, "0.5.1", "linux-x86_64", tx);
        assert!(installed.ready().is_none());
        assert!(!r.dir.join("maj").exists());
    }

    #[test]
    fn unsigned_foreign_or_older_versions_are_refused() {
        let mut r = rig();
        let data = b"programme";
        let other = ProjectKey::generate();
        assert!(r.u.offer(offer(&other, "0.5.1", "linux-x86_64", data), T0).unwrap_err().contains("signature"));
        assert!(r.u.offer(offer(&r.key, "0.5.1", "windows-x86_64", data), T0).unwrap_err().contains("autre système"));
        assert!(r.u.offer(offer(&r.key, "0.5.0", "linux-x86_64", data), T0).unwrap_err().contains("pas plus récente"));
        // Une version de la console n'est pas une mise à jour de l'agent.
        let sha = files::sha256_hex(data);
        let s = r.key.sign(&Release::new(Product::Console, "linux-x86_64", "0.5.1", data.len() as u64, &sha));
        let console = UpdateOffer { manifest: s.manifest, sig: s.sig, file: FileOffer { id: "c".into(), name: "surveo-console".into(), size: data.len() as u64, sha256: sha } };
        assert!(r.u.offer(console, T0).unwrap_err().contains("pas une mise à jour de ce programme"));
        // Un relais qui changerait le fichier sous une description signée.
        let mut swapped = offer(&r.key, "0.5.1", "linux-x86_64", data);
        swapped.file.sha256 = files::sha256_hex(b"autre");
        assert!(r.u.offer(swapped, T0).is_err());
        assert!(r.rx.try_recv().is_err(), "rien n'est tiré");
    }

    #[test]
    fn a_damaged_download_is_reported_and_dropped() {
        let mut r = rig();
        let data = b"programme".to_vec();
        r.u.offer(offer(&r.key, "0.5.1", "linux-x86_64", &data), T0).unwrap();
        let msgs = serve(&mut r, b"programmX");
        assert!(matches!(&msgs[..], [AgentMsg::Updating { state: UpdateState::Failed { .. }, .. }]), "{msgs:?}");
        assert!(r.u.ready().is_none());
        // Un morceau perdu est redemandé.
        r.u.offer(offer(&r.key, "0.5.1", "linux-x86_64", &data), T0).unwrap();
        while r.rx.try_recv().is_ok() {}
        r.u.tick(T0 + FETCH_TIMEOUT_MS);
        assert!(matches!(r.rx.try_recv(), Ok(AgentMsg::Fetch { offset: 0, .. })));
    }
}
