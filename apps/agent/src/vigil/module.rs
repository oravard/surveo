//! Module de détection de harcèlement et de détresse sur le poste (SPEC.md,
//! SENS-2, SENS-13 ; IMPL.md, 5.3) : vérifié, tiré par le relais, gardé
//! d'un démarrage à l'autre, effacé quand l'établissement le désactive.
//!
//! La console qui porte le relais propose le module ([`ModuleOffer`]).
//! Avant de rien tirer, le poste vérifie qu'il est signé par le projet
//! Surveo et que les fichiers proposés sont ceux de la description signée,
//! pour son système. Il les tire un par un, morceau par morceau, comme une
//! mise à jour, et vérifie l'empreinte de chacun. Un fichier déjà là, avec
//! la même empreinte, n'est pas retéléchargé.
//!
//! | Fichier | Contenu |
//! |---|---|
//! | `vigilance/module.json` | description signée du module prêt, et les consoles désignées |
//! | `vigilance/<version>/` | ses fichiers : modèle, découpage en mots, ONNX Runtime |
//! | `vigilance/<version>/<nom>.part` | fichier en cours de téléchargement |

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use surveo_identity::release::{Module, SignedModule};
use surveo_identity::{load_json, save_json, VerifyingKey};
use surveo_platform::files::Hasher;
use surveo_protocol::*;
use tokio::sync::mpsc;

/// Sans morceau reçu pendant ce délai, le morceau attendu est redemandé.
const FETCH_TIMEOUT_MS: u64 = 10_000;
const STATE_FILE: &str = "module.json";

#[derive(Serialize, Deserialize, Clone)]
struct StateFile {
    manifest: String,
    sig: String,
    #[serde(default)]
    recipients: Vec<MemberId>,
}

/// Module prêt sur le poste.
#[derive(Clone, Debug)]
pub struct Installed {
    pub module: Module,
    /// Dossier de ses fichiers.
    pub dir: PathBuf,
}

impl Installed {
    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }
}

struct Download {
    module: Module,
    state: StateFile,
    dir: PathBuf,
    /// Fichiers qui restent à tirer, le premier en cours.
    queue: Vec<FileOffer>,
    received: u64,
    hasher: Hasher,
    asked_ms: u64,
    /// Octets à tirer en tout, et déjà reçus des fichiers finis.
    total: u64,
    done: u64,
}

pub struct ModuleStore {
    dir: PathBuf,
    key: VerifyingKey,
    platform: String,
    tx: mpsc::UnboundedSender<AgentMsg>,
    installed: Option<(Installed, StateFile)>,
    download: Option<Download>,
    failed: Option<String>,
}

/// Dossier des fichiers d'une version du module.
fn version_dir(dir: &Path, version: &str) -> PathBuf {
    dir.join(surveo_platform::files::safe_file_name(version))
}

impl ModuleStore {
    /// Reprend le module prêt d'un démarrage précédent, s'il est toujours
    /// signé et complet ; sinon, rien ne reste.
    pub fn new(dir: PathBuf, key: VerifyingKey, platform: &str, tx: mpsc::UnboundedSender<AgentMsg>) -> Self {
        let mut s = Self { dir, key, platform: platform.into(), tx, installed: None, download: None, failed: None };
        if let Ok(f) = load_json::<StateFile>(&s.dir.join(STATE_FILE)) {
            match s.check_installed(&f) {
                Ok(i) => s.installed = Some((i, f)),
                Err(e) => log::info!("module de vigilance écarté : {e}"),
            }
        }
        match &s.installed {
            None => {
                let _ = std::fs::remove_dir_all(&s.dir);
            }
            // Une version précédente du module ne sert plus.
            Some((i, _)) => s.sweep(&i.dir.clone()),
        }
        s
    }

    fn verify(&self, manifest: &str, sig: &str) -> Result<Module, String> {
        let m = SignedModule { manifest: manifest.into(), sig: sig.into() }.verify(&self.key).map_err(|e| format!("{e:#}"))?;
        if m.module != "vigilance" {
            return Err(format!("module inconnu ({})", m.module));
        }
        if m.files_for(&self.platform).next().is_none() {
            return Err(format!("module sans fichier pour ce système ({})", self.platform));
        }
        Ok(m)
    }

    /// Signature, et fichiers présents à la bonne taille. Les empreintes
    /// ont été vérifiées à l'arrivée.
    fn check_installed(&self, f: &StateFile) -> Result<Installed, String> {
        let module = self.verify(&f.manifest, &f.sig)?;
        let dir = version_dir(&self.dir, &module.version);
        for file in module.files_for(&self.platform) {
            let len = std::fs::metadata(dir.join(&file.name)).map(|m| m.len()).map_err(|_| format!("{} manque", file.name))?;
            if len != file.size {
                return Err(format!("{} abîmé", file.name));
            }
        }
        Ok(Installed { module, dir })
    }

    /// Efface ce qui n'est pas le dossier `keep` ni la description.
    fn sweep(&self, keep: &Path) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            if p != keep && p.file_name().is_some_and(|n| n != STATE_FILE) {
                let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
            }
        }
    }

    pub fn ready(&self) -> Option<&Installed> {
        self.installed.as_ref().map(|(i, _)| i)
    }

    /// Consoles désignées qui reçoivent les alertes (SENS-14).
    pub fn recipients(&self) -> &[MemberId] {
        self.installed.as_ref().map(|(_, f)| f.recipients.as_slice()).unwrap_or(&[])
    }

    /// Le module est installé, en cours de téléchargement, ou refusé.
    pub fn enabled(&self) -> bool {
        self.installed.is_some() || self.download.is_some()
    }

    pub fn state(&self) -> Option<VigilState> {
        if let Some(d) = &self.download {
            return Some(VigilState::Downloading { received: d.done + d.received, size: d.total });
        }
        if self.installed.is_some() {
            return Some(VigilState::Ready);
        }
        self.failed.as_ref().map(|reason| VigilState::Failed { reason: reason.clone() })
    }

    /// Le module ne se charge pas sur ce poste : il reste là, et la console
    /// le sait.
    pub fn load_failed(&mut self, reason: String) {
        self.failed = Some(reason);
    }

    pub fn clear_load_error(&mut self) {
        if self.installed.is_some() {
            self.failed = None;
        }
    }

    pub fn load_error(&self) -> Option<&str> {
        self.installed.as_ref().and(self.failed.as_deref())
    }

    /// Réglage de l'établissement (SENS-12) : module à installer, ou à
    /// effacer. Rend le refus, avec son motif.
    pub fn set(&mut self, setting: VigilSetting, now: u64) -> Result<(), String> {
        let Some(offer) = setting.module else {
            if self.enabled() || self.failed.is_some() {
                log::info!("module de vigilance désactivé : effacé");
            }
            self.installed = None;
            self.download = None;
            self.failed = None;
            let _ = std::fs::remove_dir_all(&self.dir);
            return Ok(());
        };
        let module = match self.verify(&offer.manifest, &offer.sig) {
            Ok(m) => m,
            Err(e) => {
                log::warn!("module de vigilance refusé : {e}");
                self.failed = Some(e.clone());
                return Err(e);
            }
        };
        let state = StateFile { manifest: offer.manifest.clone(), sig: offer.sig.clone(), recipients: setting.recipients };
        // Même module : seules les consoles désignées changent.
        if let Some((i, f)) = &mut self.installed {
            if i.module == module {
                if f.recipients != state.recipients {
                    *f = state;
                    save_json(&self.dir.join(STATE_FILE), f, false).map_err(|e| format!("{e:#}"))?;
                }
                return Ok(());
            }
        }
        if let Some(d) = &mut self.download {
            if d.module == module {
                d.state = state;
                return Ok(());
            }
        }
        // Chaque fichier de ce système doit être proposé tel que signé.
        let mut queue = vec![];
        let dir = version_dir(&self.dir, &module.version);
        for f in module.files_for(&self.platform) {
            let o = offer.files.iter().find(|o| o.name == f.name && o.size == f.size && o.sha256 == f.sha256);
            let Some(o) = o else {
                let e = format!("{} : le fichier proposé ne correspond pas au module signé", f.name);
                self.failed = Some(e.clone());
                return Err(e);
            };
            let same = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.len() == f.size) && surveo_platform::files::sha256_file(p).is_ok_and(|h| h == f.sha256);
            if same(&dir.join(&f.name)) {
                continue;
            }
            // Le même fichier dans la version installée (le moteur, souvent)
            // est recopié plutôt que retéléchargé.
            let old = self.installed.as_ref().map(|(i, _)| i.path(&f.name)).filter(|p| same(p));
            let copied = old.is_some_and(|p| std::fs::create_dir_all(&dir).and_then(|_| std::fs::copy(&p, dir.join(&f.name))).is_ok());
            if !copied {
                queue.push(o.clone());
            }
        }
        std::fs::create_dir_all(&dir).map_err(|e| format!("{e}"))?;
        self.failed = None;
        let total = queue.iter().map(|f| f.size).sum();
        log::info!("module de vigilance {} : {} fichier(s) à tirer, {} octets", module.version, queue.len(), total);
        self.download = Some(Download { module, state, dir, queue, received: 0, hasher: Hasher::default(), asked_ms: now, total, done: 0 });
        self.next(now);
        Ok(())
    }

    fn send(&self, m: AgentMsg) {
        let _ = self.tx.send(m);
    }

    /// Demande le morceau attendu, ou passe au fichier suivant, ou termine.
    fn next(&mut self, now: u64) {
        let Some(d) = self.download.as_mut() else { return };
        let Some(f) = d.queue.first() else {
            self.finish();
            return;
        };
        if d.received == 0 {
            if let Err(e) = std::fs::File::create(d.dir.join(format!("{}.part", f.name))) {
                return self.fail(format!("écriture impossible ({e})"));
            }
        }
        d.asked_ms = now;
        let len = (f.size - d.received).min(CHUNK_SIZE as u64) as u32;
        let m = AgentMsg::Fetch { file: f.id.clone(), offset: d.received, len };
        self.send(m);
    }

    /// Morceau reçu : rend `true` s'il appartient au module.
    pub fn chunk(&mut self, file: &str, offset: u64, data: &[u8], now: u64) -> bool {
        let Some(d) = self.download.as_mut() else { return false };
        let Some(f) = d.queue.first().filter(|f| f.id == file).cloned() else { return false };
        if offset != d.received || d.received + data.len() as u64 > f.size || (data.is_empty() && f.size > 0) {
            return true;
        }
        let part = d.dir.join(format!("{}.part", f.name));
        let written = std::fs::OpenOptions::new().append(true).open(&part).and_then(|mut w| std::io::Write::write_all(&mut w, data));
        if let Err(e) = written {
            self.fail(format!("écriture impossible ({e})"));
            return true;
        }
        d.hasher.update(data);
        d.received += data.len() as u64;
        if d.received == f.size {
            let hash = std::mem::take(&mut d.hasher).finish();
            if hash != f.sha256 {
                let _ = std::fs::remove_file(&part);
                self.fail(format!("{} arrivé abîmé", f.name));
                return true;
            }
            if let Err(e) = std::fs::rename(&part, d.dir.join(&f.name)) {
                self.fail(format!("{e}"));
                return true;
            }
            d.done += f.size;
            d.received = 0;
            d.queue.remove(0);
        }
        self.next(now);
        true
    }

    fn fail(&mut self, reason: String) {
        if let Some(d) = self.download.take() {
            log::warn!("module de vigilance {} : {reason}", d.module.version);
            self.failed = Some(reason);
        }
    }

    fn finish(&mut self) {
        let Some(d) = self.download.take() else { return };
        if let Err(e) = std::fs::create_dir_all(&self.dir).map_err(anyhow::Error::from).and_then(|_| save_json(&self.dir.join(STATE_FILE), &d.state, false)) {
            self.failed = Some(format!("{e:#}"));
            return;
        }
        log::info!("module de vigilance {} prêt", d.module.version);
        self.installed = Some((Installed { module: d.module, dir: d.dir.clone() }, d.state));
        self.sweep(&d.dir);
    }

    /// Fraction reçue, en pour cent, pour ne signaler l'avancement qu'à
    /// chaque dizaine.
    pub fn percent(&self) -> Option<u64> {
        self.download.as_ref().map(|d| (d.done + d.received) * 100 / d.total.max(1))
    }

    /// Reprise après une coupure : le morceau attendu est redemandé.
    pub fn set_connected(&mut self, now: u64) {
        self.next(now);
    }

    /// Redemande un morceau qui ne vient pas.
    pub fn tick(&mut self, now: u64) {
        if self.download.as_ref().is_some_and(|d| now >= d.asked_ms + FETCH_TIMEOUT_MS) {
            self.next(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use surveo_identity::random_id;
    use surveo_identity::release::{ModuleFile, ProjectKey};
    use surveo_platform::files::sha256_hex;

    const T0: u64 = 1_000_000;
    const LINUX: &str = "linux-x86_64";

    pub(crate) struct Rig {
        pub key: ProjectKey,
        pub dir: PathBuf,
        pub rx: mpsc::UnboundedReceiver<AgentMsg>,
        pub s: ModuleStore,
    }

    fn rig() -> Rig {
        let key = ProjectKey::generate();
        let dir = std::env::temp_dir().join(format!("surveo-vigil-{}", random_id())).join("vigilance");
        let (tx, rx) = mpsc::unbounded_channel();
        let s = ModuleStore::new(dir.clone(), key.verifying_key(), LINUX, tx);
        Rig { key, dir, rx, s }
    }

    /// Fichiers du module : nom, système, contenu.
    type Files<'a> = &'a [(&'a str, Option<&'a str>, Vec<u8>)];

    fn offer(key: &ProjectKey, version: &str, files: Files, recipients: &[&str]) -> VigilSetting {
        let module = Module {
            v: 1,
            module: "vigilance".into(),
            version: version.into(),
            labels: vec!["neutre".into(), "détresse".into()],
            files: files.iter().map(|(n, p, d)| ModuleFile { name: (*n).into(), platform: p.map(Into::into), size: d.len() as u64, sha256: sha256_hex(d) }).collect(),
        };
        let s = key.sign_module(&module);
        let files = module.files_for(LINUX).map(|f| FileOffer { id: format!("vigil-{}", &f.sha256[..12]), name: f.name.clone(), size: f.size, sha256: f.sha256.clone() }).collect();
        VigilSetting { module: Some(ModuleOffer { manifest: s.manifest, sig: s.sig, files }), recipients: recipients.iter().map(|r| r.to_string()).collect() }
    }

    /// Sert les morceaux demandés, comme la console ; rend les fichiers
    /// tirés.
    fn serve(r: &mut Rig, files: Files) -> Vec<String> {
        let mut asked = vec![];
        while let Ok(m) = r.rx.try_recv() {
            let AgentMsg::Fetch { file, offset, len } = m else { panic!("{m:?}") };
            let (name, _, data) = files.iter().find(|(_, _, d)| file == format!("vigil-{}", &sha256_hex(d)[..12])).unwrap();
            if offset == 0 {
                asked.push(name.to_string());
            }
            let end = (offset as usize + len as usize).min(data.len());
            assert!(r.s.chunk(&file, offset, &data[offset as usize..end], T0));
        }
        asked
    }

    fn files() -> Vec<(&'static str, Option<&'static str>, Vec<u8>)> {
        vec![
            ("modele.onnx", None, vec![1u8; 2 * CHUNK_SIZE as usize + 7]),
            ("libonnxruntime.so", Some(LINUX), b"moteur".to_vec()),
            ("onnxruntime.dll", Some("windows-x86_64"), b"pour windows".to_vec()),
        ]
    }

    #[test]
    fn the_files_of_this_system_are_fetched_checked_and_kept() {
        let mut r = rig();
        let f = files();
        r.s.set(offer(&r.key, "1", &f, &["console-vs"]), T0).unwrap();
        assert!(matches!(r.s.state(), Some(VigilState::Downloading { received: 0, .. })));
        assert_eq!(serve(&mut r, &f), ["modele.onnx", "libonnxruntime.so"], "pas le moteur de Windows");
        assert_eq!(r.s.state(), Some(VigilState::Ready));
        let i = r.s.ready().unwrap().clone();
        assert_eq!(std::fs::read(i.path("libonnxruntime.so")).unwrap(), b"moteur");
        assert_eq!(r.s.recipients(), ["console-vs"]);

        // Gardé après un redémarrage ; les mêmes destinataires.
        let (tx, _rx) = mpsc::unbounded_channel();
        let again = ModuleStore::new(r.dir.clone(), r.key.verifying_key(), LINUX, tx);
        assert_eq!((again.ready().unwrap().dir.clone(), again.recipients().to_vec()), (i.dir.clone(), vec!["console-vs".to_string()]));

        // Proposé de nouveau à la connexion suivante : rien n'est retiré, les
        // destinataires changent.
        r.s.set(offer(&r.key, "1", &f, &[]), T0).unwrap();
        assert!(r.rx.try_recv().is_err());
        assert!(r.s.recipients().is_empty());

        // Une nouvelle version : seul le fichier changé est tiré, l'ancienne
        // version est effacée.
        let mut g = f.clone();
        g[0].2 = vec![2u8; 9];
        r.s.set(offer(&r.key, "2", &g, &[]), T0).unwrap();
        assert_eq!(serve(&mut r, &g), ["modele.onnx"]);
        assert_eq!(std::fs::read(r.s.ready().unwrap().path("libonnxruntime.so")).unwrap(), b"moteur");
        assert!(!i.dir.exists());
        assert_eq!(std::fs::read(r.s.ready().unwrap().path("modele.onnx")).unwrap(), vec![2u8; 9]);

        // Désactivé : tout est effacé (SENS-2).
        r.s.set(VigilSetting::default(), T0).unwrap();
        assert!(r.s.ready().is_none() && r.s.state().is_none());
        assert!(!r.dir.exists());
    }

    #[test]
    fn an_unsigned_or_swapped_module_is_refused_and_a_damaged_file_reported() {
        let mut r = rig();
        let f = files();
        let other = ProjectKey::generate();
        assert!(r.s.set(offer(&other, "1", &f, &[]), T0).unwrap_err().contains("signature"));
        assert!(matches!(r.s.state(), Some(VigilState::Failed { .. })));
        // Un relais qui changerait un fichier sous la description signée.
        let mut swapped = offer(&r.key, "1", &f, &[]);
        swapped.module.as_mut().unwrap().files[0].sha256 = sha256_hex(b"autre");
        assert!(r.s.set(swapped, T0).unwrap_err().contains("ne correspond pas"));
        assert!(r.rx.try_recv().is_err(), "rien n'est tiré");

        // Arrivé abîmé : signalé, rien n'est gardé.
        r.s.set(offer(&r.key, "1", &f, &[]), T0).unwrap();
        let mut bad = f.clone();
        bad[1].2 = b"moteuX".to_vec();
        while let Ok(AgentMsg::Fetch { file, offset, len }) = r.rx.try_recv() {
            let data = if file.ends_with(&sha256_hex(&f[1].2)[..12]) { &bad[1].2 } else { &f[0].2 };
            let end = (offset as usize + len as usize).min(data.len());
            r.s.chunk(&file, offset, &data[offset as usize..end], T0);
        }
        assert_eq!(r.s.state(), Some(VigilState::Failed { reason: "libonnxruntime.so arrivé abîmé".into() }));
        assert!(r.s.ready().is_none());

        // Un morceau perdu est redemandé.
        r.s.set(offer(&r.key, "1", &f, &[]), T0).unwrap();
        while r.rx.try_recv().is_ok() {}
        r.s.tick(T0 + FETCH_TIMEOUT_MS);
        assert!(matches!(r.rx.try_recv(), Ok(AgentMsg::Fetch { .. })));
    }
}
