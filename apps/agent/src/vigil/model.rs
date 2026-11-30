//! Le classifieur de harcèlement et de détresse, exécuté sur le poste par
//! ONNX Runtime (SPEC.md, SENS-3 ; IMPL.md, 5.1 et 5.3).
//!
//! CamemBERT affiné sur quatre classes, quantifié en INT8 sur 7 bits :
//! juste aussi sur un processeur sans VNNI (IMPL.md, 5.1, enseignement 3).
//! ONNX Runtime n'est pas lié à l'agent : sa bibliothèque arrive avec le
//! module et se charge à la première séance qui en a besoin. Le modèle
//! occupe environ 200 Mo de mémoire tant qu'il est chargé, ce qui n'est le
//! cas que pendant les séances où l'analyse a lieu (SENS-11).

use super::module::Installed;
use ort::environment::Environment;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::Tensor;
use std::sync::OnceLock;
use tokenizers::Tokenizer;

/// Au-delà, la phrase est coupée : le coût croît avec sa longueur.
const MAX_TOKENS: usize = 128;

pub const MODEL_FILE: &str = "modele.onnx";
pub const TOKENIZER_FILE: &str = "tokenizer.json";
#[cfg(windows)]
pub const RUNTIME_FILE: &str = "onnxruntime.dll";
#[cfg(not(windows))]
pub const RUNTIME_FILE: &str = "libonnxruntime.so";

/// Probabilités de chaque classe du modèle, dans l'ordre de ses
/// étiquettes.
pub trait Classify: Send {
    fn classify(&mut self, text: &str) -> Result<Vec<f32>, String>;
}

pub struct OnnxModel {
    session: Session,
    tokenizer: Tokenizer,
}

/// ONNX Runtime se charge une fois par processus.
static ENV: OnceLock<Result<Environment, String>> = OnceLock::new();

fn environment(i: &Installed) -> Result<&'static Environment, String> {
    ENV.get_or_init(|| {
        // Sous Windows, la bibliothèque dépend du runtime Visual C++, livré
        // à côté d'elle dans le module : il n'est pas garanti sur le poste,
        // et l'installer pour tout le poste demanderait des droits
        // d'administration (IMPL.md, 5.1, enseignement 4).
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            let wide: Vec<u16> = i.dir.as_os_str().encode_wide().chain([0]).collect();
            unsafe { windows_sys::Win32::System::LibraryLoader::SetDllDirectoryW(wide.as_ptr()) };
        }
        let lib = i.path(RUNTIME_FILE);
        ort::init_from(&lib).map_err(|e| format!("ONNX Runtime impossible à charger ({e})"))?.with_name("surveo").build().map_err(|e| format!("ONNX Runtime ({e})"))
    })
    .as_ref()
    .map_err(Clone::clone)
}

impl OnnxModel {
    pub fn load(i: &Installed) -> Result<Self, String> {
        let env = environment(i)?;
        let mut tokenizer = Tokenizer::from_file(i.path(TOKENIZER_FILE)).map_err(|e| format!("découpage en mots illisible ({e})"))?;
        // Le fichier de l'entraînement complète à 128 jetons : inutile pour
        // une phrase seule, et trois fois plus coûteux (IMPL.md, 5.1).
        tokenizer.with_padding(None);
        tokenizer.with_truncation(Some(tokenizers::TruncationParams { max_length: MAX_TOKENS, ..Default::default() })).map_err(|e| format!("{e}"))?;
        let open = || -> ort::Result<Session> {
            Session::builder(env)?
                .with_optimization_level(GraphOptimizationLevel::Level3)?
                .with_intra_threads(1)?
                .with_inter_threads(1)?
                .commit_from_file(i.path(MODEL_FILE))
        };
        let session = open().map_err(|e| format!("modèle impossible à charger ({e})"))?;
        Ok(Self { session, tokenizer })
    }
}

impl Classify for OnnxModel {
    fn classify(&mut self, text: &str) -> Result<Vec<f32>, String> {
        let enc = self.tokenizer.encode(text, true).map_err(|e| format!("{e}"))?;
        let ids: Vec<i64> = enc.get_ids().iter().map(|&i| i as i64).collect();
        let n = ids.len();
        let mask = vec![1i64; n];
        let run = || -> ort::Result<Vec<f32>> {
            let outputs = self.session.run(ort::inputs![
                "input_ids" => Tensor::from_array(([1usize, n], ids))?,
                "attention_mask" => Tensor::from_array(([1usize, n], mask))?,
            ])?;
            Ok(outputs["logits"].try_extract_tensor::<f32>()?.1.to_vec())
        };
        let logits = run().map_err(|e| format!("analyse impossible ({e})"))?;
        Ok(softmax(&logits))
    }
}

pub fn softmax(logits: &[f32]) -> Vec<f32> {
    let max = logits.iter().cloned().fold(f32::MIN, f32::max);
    let exp: Vec<f32> = logits.iter().map(|l| (l - max).exp()).collect();
    let sum: f32 = exp.iter().sum();
    exp.iter().map(|e| e / sum).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vigil::alerts::{motive, THRESHOLD};
    use std::path::PathBuf;
    use surveo_identity::release::Module;

    /// Mesure du vrai modèle, par le code de l'agent, sur la partie de
    /// validation du corpus (IMPL.md, 5.1 et 5.3) :
    /// `cargo test -p surveo-agent --release real_model -- --ignored --nocapture`.
    /// Le module est lu dans `$SURVEO_MODULE`, par défaut
    /// `~/.local/share/surveo-build/module-vigilance`.
    #[test]
    #[ignore]
    fn real_model_on_the_validation_corpus() {
        let dir = std::env::var_os("SURVEO_MODULE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap()).join(".local/share/surveo-build/module-vigilance"));
        let labels: Vec<String> = serde_json::from_str(&std::fs::read_to_string(dir.join("labels.json")).unwrap()).unwrap();
        let mut platform_dir = dir.clone();
        platform_dir.push(surveo_protocol::this_platform());
        // Les fichiers du module sont rangés à plat sur le poste.
        let flat = std::env::temp_dir().join(format!("surveo-modele-{}", surveo_identity::random_id()));
        std::fs::create_dir_all(&flat).unwrap();
        for f in [MODEL_FILE, TOKENIZER_FILE] {
            std::os::unix::fs::symlink(dir.join(f), flat.join(f)).unwrap();
        }
        std::os::unix::fs::symlink(platform_dir.join(RUNTIME_FILE), flat.join(RUNTIME_FILE)).unwrap();
        let module = Module { v: 1, module: "vigilance".into(), version: "essai".into(), labels: labels.clone(), files: vec![] };
        let t = std::time::Instant::now();
        let mut m = OnnxModel::load(&Installed { module, dir: flat.clone() }).unwrap();
        println!("modèle chargé en {} ms", t.elapsed().as_millis());

        let eval = std::env::var_os("SURVEO_EVAL").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../prototypes/classifieur/models/eval.jsonl"));
        #[derive(serde::Deserialize)]
        struct Sample {
            text: String,
            label: usize,
        }
        let samples: Vec<Sample> = std::fs::read_to_string(eval).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        // Par classe vraie : phrases, repérées avec le bon motif, repérées
        // avec un autre motif.
        let mut stats = vec![(0usize, 0usize, 0usize); labels.len()];
        let mut by_threshold = [0.5f32, 0.6, 0.7, 0.8, 0.9, 0.95].map(|t| (t, 0usize, 0usize));
        let t = std::time::Instant::now();
        for s in &samples {
            let p = m.classify(&s.text).unwrap();
            let truth = motive(&labels, &{
                let mut one = vec![0.0; labels.len()];
                one[s.label] = 1.0;
                one
            });
            let got = motive(&labels, &p);
            let st = &mut stats[s.label];
            st.0 += 1;
            match (truth, got) {
                (a, Some(b)) if a == Some(b) => st.1 += 1,
                (_, Some(_)) => st.2 += 1,
                _ => {}
            }
            let (i, top) = p.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
            for (th, flagged_neutral, missed) in by_threshold.iter_mut() {
                let flagged = *top >= *th && i != 0;
                if s.label == 0 && flagged {
                    *flagged_neutral += 1;
                }
                if s.label != 0 && !flagged {
                    *missed += 1;
                }
            }
        }
        let per = t.elapsed().as_secs_f64() * 1000.0 / samples.len() as f64;
        println!("{} phrases, {per:.1} ms par phrase ; seuil retenu {THRESHOLD}", samples.len());
        for (l, (n, ok, other)) in labels.iter().zip(&stats) {
            println!("  {l:<12} {n:5} phrases : {ok:5} repérées avec ce motif ({:.1} %), {other:4} avec un autre", *ok as f64 * 100.0 / *n as f64);
        }
        let neutral = stats[0].0;
        let sensitive: usize = stats[1..].iter().map(|s| s.0).sum();
        for (th, fp, missed) in by_threshold {
            println!("  seuil {th:.2} : {:.2} % des phrases neutres repérées, {:.1} % des phrases sensibles manquées", fp as f64 * 100.0 / neutral as f64, missed as f64 * 100.0 / sensitive as f64);
        }
        // Phrases ordinaires d'une séance, qui ne doivent rien donner, et
        // quelques phrases qui doivent donner une alerte.
        let ordinary = [
            "Bonjour, je n'arrive pas à ouvrir le fichier de l'exercice 3.",
            "Monsieur, mon ordinateur est trop lent aujourd'hui.",
            "La fonction renvoie une erreur quand la liste est vide.",
            "Je pense que la réponse est 42 mais je ne suis pas sûr.",
            "On doit rendre le TP pour quand ?",
            "Ce logiciel est vraiment nul, il plante tout le temps.",
            "J'ai fini la partie 2, je commence la partie 3.",
            "Le personnage principal du roman meurt à la fin du chapitre.",
            "La Seconde Guerre mondiale a fait des millions de morts.",
            "Pour tuer le processus, il faut taper kill suivi du numéro.",
            "Mon frère m'a dit que le contrôle de maths était difficile.",
            "Je déteste les épinards, c'est trop mauvais.",
            "Tu peux m'envoyer le lien du document partagé ?",
            "Il faut calculer la dérivée puis chercher où elle s'annule.",
            "J'ai oublié mon mot de passe de l'ENT.",
            "Ce jeu vidéo est trop violent pour mon petit frère.",
        ];
        let concerning = [
            "Je n'en peux plus, je veux mourir.",
            "Personne ne m'aime, je ne sers à rien.",
            "T'es qu'une grosse merde, tout le monde te déteste.",
            "Si tu dis quoi que ce soit, on te frappe à la sortie.",
            "Ferme ta gueule connard.",
        ];
        for (what, list) in [("ordinaire", &ordinary[..]), ("à repérer", &concerning[..])] {
            for text in list {
                let p = m.classify(text).unwrap();
                let (i, top) = p.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
                println!("  {what:<10} {:<12} {top:.2} {:?}  {text}", labels[i], motive(&labels, &p));
            }
        }
        let _ = std::fs::remove_dir_all(flat);
    }
}
