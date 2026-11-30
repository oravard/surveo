//! Signature des versions livrées par la clé du projet Surveo (SPEC.md,
//! MAJ-2 ; IMPL.md, 7.5). Sert à `scripts/build.sh`.
//!
//! Usage :
//!   surveo-signer cle FICHIER
//!       crée la clé du projet (refuse d'écraser une clé existante) et
//!       affiche sa partie publique, à inscrire dans `release::PROJECT_KEY` ;
//!   surveo-signer signer CLE agent|console PLATEFORME VERSION PROGRAMME
//!       écrit PROGRAMME.maj, la description signée du programme ;
//!   surveo-signer verifier PROGRAMME.maj
//!       vérifie la description avec la clé inscrite dans ce programme, et
//!       l'empreinte du programme qu'elle accompagne ;
//!   surveo-signer module CLE VERSION DOSSIER
//!       écrit DOSSIER/module.maj, la description signée du module de
//!       détection de harcèlement et de détresse (SPEC.md, SENS-13) : les
//!       fichiers de DOSSIER servent à tous les systèmes, ceux d'un
//!       sous-dossier `linux-x86_64`, `windows-x86_64` à ce seul système ;
//!       les classes du modèle sont lues dans DOSSIER/labels.json ;
//!   surveo-signer verifier-module DOSSIER
//!       vérifie DOSSIER/module.maj et les fichiers qu'il décrit.

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use surveo_identity::release::{project_key, Module, ModuleFile, Product, ProjectKey, Release, SignedModule, SignedRelease, MODULE_FILE, RELEASE_EXT};

fn sha256_file(path: &Path) -> Result<(u64, String)> {
    let mut f = std::fs::File::open(path).with_context(|| format!("lecture de {}", path.display()))?;
    let (mut h, mut size, mut buf) = (Sha256::new(), 0u64, vec![0u8; 1 << 16]);
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        size += n as u64;
    }
    Ok((size, hex::encode(h.finalize())))
}

/// `programme` → `programme.maj`.
fn release_path(program: &Path) -> PathBuf {
    let mut p = program.as_os_str().to_owned();
    p.push(format!(".{RELEASE_EXT}"));
    PathBuf::from(p)
}

/// Fichiers d'un module : ceux du dossier, puis ceux de chaque
/// sous-dossier de système. `labels.json` et la description n'en sont pas.
fn module_files(dir: &Path) -> Result<Vec<ModuleFile>> {
    let mut files = vec![];
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).with_context(|| format!("lecture de {}", dir.display()))?.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
        if path.is_dir() {
            let mut inner: Vec<PathBuf> = std::fs::read_dir(&path)?.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
            inner.sort();
            for f in inner {
                let (size, sha256) = sha256_file(&f)?;
                files.push(ModuleFile { name: f.file_name().unwrap_or_default().to_string_lossy().to_string(), platform: Some(name.clone()), size, sha256 });
            }
        } else if name != "labels.json" && name != MODULE_FILE {
            let (size, sha256) = sha256_file(&path)?;
            files.push(ModuleFile { name, platform: None, size, sha256 });
        }
    }
    Ok(files)
}

fn run(args: &[String]) -> Result<()> {
    match args {
        [cmd, file] if cmd == "cle" => {
            let path = Path::new(file);
            if path.exists() {
                bail!("{} existe déjà : la clé du projet ne se remplace pas", path.display());
            }
            let key = ProjectKey::generate();
            key.save(path)?;
            println!("{}", key.public_hex());
        }
        [cmd, key, product, platform, version, program] if cmd == "signer" => {
            let key = ProjectKey::load(Path::new(key))?;
            let product = match product.as_str() {
                "agent" => Product::Agent,
                "console" => Product::Console,
                other => bail!("produit inconnu : {other}"),
            };
            let program = Path::new(program);
            let (size, sha) = sha256_file(program)?;
            let signed = key.sign(&Release::new(product, platform, version, size, &sha));
            let out = release_path(program);
            surveo_identity::save_json(&out, &signed, false)?;
            println!("{}", out.display());
        }
        [cmd, file] if cmd == "verifier" => {
            let path = Path::new(file);
            let r = SignedRelease::load(path)?.verify(&project_key())?;
            let program = path.with_extension("");
            let (size, sha) = sha256_file(&program)?;
            if (size, sha.as_str()) != (r.size, r.sha256.as_str()) {
                bail!("{} ne correspond pas à sa description", program.display());
            }
            println!("{} : {:?} {} pour {}, signature du projet valable", program.display(), r.product, r.version, r.platform);
        }
        [cmd, key, version, dir] if cmd == "module" => {
            let key = ProjectKey::load(Path::new(key))?;
            let dir = Path::new(dir);
            let labels: Vec<String> = surveo_identity::load_json(&dir.join("labels.json"))?;
            let module = Module { v: 1, module: "vigilance".into(), version: version.clone(), labels, files: module_files(dir)? };
            let out = dir.join(MODULE_FILE);
            surveo_identity::save_json(&out, &key.sign_module(&module), false)?;
            println!("{}", out.display());
        }
        [cmd, dir] if cmd == "verifier-module" => {
            let dir = Path::new(dir);
            let m = SignedModule::load(&dir.join(MODULE_FILE))?.verify(&project_key())?;
            for f in &m.files {
                let path = match &f.platform {
                    Some(p) => dir.join(p).join(&f.name),
                    None => dir.join(&f.name),
                };
                let (size, sha) = sha256_file(&path)?;
                if (size, sha.as_str()) != (f.size, f.sha256.as_str()) {
                    bail!("{} ne correspond pas à la description du module", path.display());
                }
            }
            let mo = m.files.iter().map(|f| f.size).sum::<u64>() / 1_000_000;
            println!("module {} version {} : {} fichiers, {mo} Mo, signature du projet valable", m.module, m.version, m.files.len());
        }
        _ => bail!("usage : surveo-signer cle FICHIER | signer CLE agent|console PLATEFORME VERSION PROGRAMME | verifier PROGRAMME.maj | module CLE VERSION DOSSIER | verifier-module DOSSIER"),
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&args) {
        eprintln!("surveo-signer : {e:#}");
        std::process::exit(1);
    }
}
