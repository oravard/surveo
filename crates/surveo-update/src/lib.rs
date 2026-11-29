//! Mise à jour d'un programme Surveo par le relais (SPEC.md, MAJ-1 à
//! MAJ-4, MAJ-9 à MAJ-11 ; IMPL.md, 7.5 et 7.7), commune à l'agent et à
//! la console jointe :
//! - [`Updater`] vérifie une version proposée, la tire morceau par morceau
//!   et la garde prête ;
//! - [`install`] remplace l'exécutable en cours et relance le programme,
//!   [`finish`] efface l'ancien une fois relancé ;
//! - [`lock_file`], le verrou d'instance unique que l'ancien programme rend
//!   en s'arrêtant.

use anyhow::{Context, Result};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

mod updater;
pub use updater::{Ready, Updater};

/// Option de la relance qui suit une mise à jour : attendre que l'ancien
/// programme ait rendu le verrou.
pub const AFTER_UPDATE: &str = "--apres-mise-a-jour";
/// Délai laissé à la nouvelle version pour montrer qu'elle démarre.
const START_CHECK: std::time::Duration = std::time::Duration::from_secs(3);

/// Ancien exécutable, gardé le temps de la relance :
/// `surveo-agent.old.exe`, `surveo-console.old`.
fn old_exe(exe: &Path) -> PathBuf {
    let stem = exe.file_stem().unwrap_or_default().to_string_lossy();
    exe.with_file_name(if cfg!(windows) { format!("{stem}.old.exe") } else { format!("{stem}.old") })
}

/// Installe une mise à jour vérifiée (MAJ-3) : l'exécutable en cours est
/// mis de côté (Windows permet de renommer un programme qui tourne), le
/// nouveau prend sa place et se lance avec les mêmes options, puis ce
/// programme s'arrête. Si la nouvelle version ne démarre pas, l'ancienne
/// reprend sa place et l'erreur est rendue. La console jointe s'en sert
/// aussi (MAJ-11).
pub fn install(new: &Path) -> Result<()> {
    let exe = std::env::current_exe()?;
    let old = old_exe(&exe);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old).with_context(|| format!("{} ne peut pas être mis de côté", exe.display()))?;
    let restore = |e: anyhow::Error| -> anyhow::Error {
        let _ = std::fs::remove_file(&exe);
        if let Err(r) = std::fs::rename(&old, &exe) {
            log::error!("ancienne version impossible à remettre en place : {r}");
        }
        e
    };
    if std::fs::rename(new, &exe).is_err() {
        std::fs::copy(new, &exe).map_err(|e| restore(anyhow::anyhow!("copie de la nouvelle version impossible : {e}")))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).map_err(|e| restore(e.into()))?;
    }
    let args: Vec<_> = std::env::args_os().skip(1).filter(|a| a != AFTER_UPDATE).collect();
    let mut child = std::process::Command::new(&exe)
        .args(args)
        .arg(AFTER_UPDATE)
        .spawn()
        .map_err(|e| restore(anyhow::anyhow!("la nouvelle version ne se lance pas : {e}")))?;
    std::thread::sleep(START_CHECK);
    if let Some(status) = child.try_wait()? {
        return Err(restore(anyhow::anyhow!("la nouvelle version s'est arrêtée au démarrage ({status})")));
    }
    log::info!("nouvelle version lancée : ce programme s'arrête");
    std::process::exit(0);
}

/// Après une mise à jour : l'ancien exécutable est effacé dès que l'ancien
/// programme l'a lâché.
pub fn finish() {
    let Ok(exe) = std::env::current_exe() else { return };
    let old = old_exe(&exe);
    std::thread::spawn(move || {
        for _ in 0..30 {
            if !old.exists() || std::fs::remove_file(&old).is_ok() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    });
}

/// Verrou d'instance unique `name` dans `dir`, avec le numéro du
/// processus ; `None` s'il est déjà pris.
pub fn lock_file(dir: &Path, name: &str) -> Result<Option<File>> {
    std::fs::create_dir_all(dir)?;
    let mut f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(name))?;
    match f.try_lock() {
        Ok(()) => {
            f.set_len(0)?;
            write!(f, "{}", std::process::id())?;
            Ok(Some(f))
        }
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
    }
}
