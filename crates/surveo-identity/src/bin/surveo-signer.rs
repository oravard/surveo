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
//!       l'empreinte du programme qu'elle accompagne.

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use surveo_identity::release::{project_key, Product, ProjectKey, Release, SignedRelease, RELEASE_EXT};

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
        _ => bail!("usage : surveo-signer cle FICHIER | signer CLE agent|console PLATEFORME VERSION PROGRAMME | verifier PROGRAMME.maj"),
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
