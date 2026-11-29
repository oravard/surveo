//! Repérage des jeux (SPEC.md, CLASS-5 à CLASS-11 ; IMPL.md, 5.2).
//!
//! Le poste compare à une liste de référence (`jeux.txt`, livrée dans
//! l'agent) la fenêtre au premier plan, ses applications ouvertes et les
//! sites que voit le filtrage web. Il ne lit ni le clavier ni l'image de
//! l'écran, et n'en fait sortir qu'une [`GameHint`] : le degré, la nature
//! de l'indice et le nom de l'application, que l'enseignant voit déjà
//! (APP-1). Le titre de la fenêtre et l'adresse du site restent sur le
//! poste (CLASS-2).

use anyhow::{bail, Result};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use surveo_platform::apps::{self, Program};
use surveo_platform::foreground::{self, Foreground};
use surveo_protocol::{GameBasis, GameHint, GameLevel};

const REFERENCE: &str = include_str!("jeux.txt");

/// Période des observations : un jeu paraît sur la tuile en moins de
/// 10 secondes (SPEC.md, 5.8).
pub const SCAN_PERIOD: Duration = Duration::from_secs(4);
/// L'indication reste affichée ce temps après la dernière détection
/// (CLASS-8).
pub const HOLD: Duration = Duration::from_secs(30);
/// Un site reste « ouvert » ce temps après sa dernière connexion : un jeu
/// en ligne ne rouvre pas sans cesse de connexion.
pub const SITE_LINGER: Duration = Duration::from_secs(60);

/// Mots d'un texte, en minuscules : la ponctuation sépare les mots.
fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| w.to_lowercase()).collect()
}

/// Une expression de la liste se trouve, en mots entiers, dans ce texte.
fn has_phrase(phrases: &[Vec<String>], text: &[String]) -> bool {
    phrases.iter().any(|p| text.windows(p.len()).any(|w| w == p.as_slice()))
}

/// Liste de référence des jeux (CLASS-5).
#[derive(Debug, Default)]
pub struct Reference {
    programs: Vec<String>,
    titles: Vec<Vec<String>>,
    sites: Vec<String>,
    exceptions: Vec<Vec<String>>,
}

impl Reference {
    /// La liste livrée avec l'agent.
    pub fn builtin() -> &'static Reference {
        static R: OnceLock<Reference> = OnceLock::new();
        R.get_or_init(|| Reference::parse(REFERENCE).expect("liste de référence des jeux"))
    }

    pub fn parse(text: &str) -> Result<Self> {
        let mut r = Reference::default();
        let mut section = "";
        for (n, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = match s {
                    "programmes" | "titres" | "sites" | "exceptions" => s,
                    _ => bail!("ligne {} : rubrique inconnue « {s} »", n + 1),
                };
                continue;
            }
            match section {
                "programmes" => r.programs.push(line.to_lowercase()),
                "titres" | "exceptions" => {
                    let w = words(line);
                    if w.is_empty() {
                        bail!("ligne {} : aucun mot", n + 1);
                    }
                    if section == "titres" { r.titles.push(w) } else { r.exceptions.push(w) }
                }
                "sites" => r.sites.push(line.to_ascii_lowercase()),
                _ => bail!("ligne {} : hors de toute rubrique", n + 1),
            }
        }
        Ok(r)
    }

    /// Le titre d'une fenêtre est celui d'un jeu.
    pub fn title(&self, title: &str) -> bool {
        let w = words(title);
        !has_phrase(&self.exceptions, &w) && has_phrase(&self.titles, &w)
    }

    /// Le programme est un jeu, ou une plateforme de jeux.
    pub fn program(&self, p: &Program) -> bool {
        !has_phrase(&self.exceptions, &words(&p.name)) && self.programs.iter().any(|t| p.matches(t))
    }

    /// Le site est un site de jeux ; un domaine de la liste couvre ses
    /// sous-domaines.
    pub fn site(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        self.sites.iter().any(|d| host == *d || host.strip_suffix(d.as_str()).is_some_and(|p| p.ends_with('.')))
    }
}

/// Ce que le poste observe à un instant.
#[derive(Default)]
pub struct Observed {
    pub foreground: Option<Foreground>,
    pub programs: Vec<Program>,
    /// Sites ouverts, vus par le filtrage web.
    pub sites: Vec<String>,
}

impl Observed {
    /// Observe la session, avec les sites que voit le filtrage web.
    pub fn now(sites: Vec<String>) -> Self {
        Observed { foreground: foreground::foreground(), programs: apps::scan(), sites }
    }
}

/// Indication tirée d'une observation (CLASS-6) : probable si le jeu est
/// au premier plan, possible s'il est seulement ouvert ou repéré par un
/// site.
pub fn assess(r: &Reference, o: &Observed) -> Option<GameHint> {
    if let Some(f) = &o.foreground {
        let program = f.pid.and_then(|pid| o.programs.iter().find(|p| p.pids.contains(&pid)));
        if r.title(&f.title) || program.is_some_and(|p| r.program(p)) {
            return Some(GameHint { level: GameLevel::Probable, basis: GameBasis::Foreground, app: program.map(|p| p.name.clone()) });
        }
    }
    // Une application que l'enseignant voit dans la liste d'abord (APP-1).
    let mut games: Vec<&Program> = o.programs.iter().filter(|p| r.program(p)).collect();
    games.sort_by_key(|p| !p.listed);
    if let Some(p) = games.first() {
        return Some(GameHint { level: GameLevel::Possible, basis: GameBasis::App, app: Some(p.name.clone()) });
    }
    o.sites.iter().any(|s| r.site(s)).then_some(GameHint { level: GameLevel::Possible, basis: GameBasis::Site, app: None })
}

/// Repérage en cours sur le poste : observations périodiques et maintien
/// de l'indication (CLASS-8).
#[derive(Default)]
pub struct GameWatch {
    active: bool,
    hint: Option<GameHint>,
    seen: Option<Instant>,
    next_scan: Option<Instant>,
}

impl GameWatch {
    /// Vérification périodique. `active` : la séance demande le repérage
    /// et le poste n'est pas en examen (CLASS-9, CLASS-10) ; sinon rien
    /// n'est observé et l'indication tombe. Rend `true` si l'indication a
    /// changé.
    pub fn tick(&mut self, active: bool, now: Instant, observe: impl FnOnce() -> Observed) -> bool {
        let before = self.hint.clone();
        if !active {
            *self = GameWatch::default();
            return before.is_some();
        }
        if !self.active || self.next_scan.is_none_or(|t| now >= t) {
            self.active = true;
            self.next_scan = Some(now + SCAN_PERIOD);
            if let Some(h) = assess(Reference::builtin(), &observe()) {
                self.hint = Some(h);
                self.seen = Some(now);
            }
        }
        if self.seen.is_some_and(|s| now.duration_since(s) >= HOLD) {
            self.hint = None;
            self.seen = None;
        }
        self.hint != before
    }

    pub fn hint(&self) -> Option<GameHint> {
        self.hint.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fg(title: &str, pid: u32) -> Option<Foreground> {
        Some(Foreground { title: title.into(), pid: Some(pid) })
    }

    fn firefox() -> Program {
        Program::new("firefox", "Firefox", true, vec![10], &["firefox"])
    }

    #[test]
    fn the_builtin_list_reads() {
        let r = Reference::builtin();
        assert!(r.programs.len() > 30 && r.titles.len() > 100 && r.sites.len() > 40, "{r:?}");
    }

    #[test]
    fn unknown_sections_are_refused() {
        assert!(Reference::parse("[jeux]\nroblox\n").unwrap_err().to_string().contains("rubrique inconnue"));
        assert!(Reference::parse("roblox\n").is_err());
    }

    /// Titres réels relevés par l'ancienne version (IMPL.md, 5.2) : ceux
    /// d'un jeu sont reconnus, y compris dans un navigateur.
    #[test]
    fn real_game_titles_are_recognized() {
        let r = Reference::builtin();
        for t in [
            "Roblox",
            "League of Legends (TM) Client",
            "Tomb Raider HD",
            "Dead Island 2  ",
            "Steam",
            "DRIVE MAD - Jouez en Ligne Gratuitement ! | Poki — Mozilla Firefox",
            "Granny 2 - Play Granny 2 On Granny 2 - Google Chrome",
            "Stimulation Clicker et 2 pages de plus - Profil 1 – Microsoft\u{200b} Edge",
            "2 Hour Compilation Subway Surfers Gameplay / Subway Surf /2024/ Play - YouTube",
            "Agar.io - Mozilla Firefox",
            "Krunker.io - Brave",
            "Minecraft 1.20.4",
        ] {
            assert!(r.title(t), "jeu non reconnu : {t}");
        }
    }

    /// Titres de travail ordinaires, dont des pièges : un mot de la liste
    /// dans un autre mot, un article sur un jeu, un logiciel éducatif.
    #[test]
    fn ordinary_titles_are_left_alone() {
        let r = Reference::builtin();
        for t in [
            "main.py - Visual Studio Code",
            "TP3 réseaux.docx - LibreOffice Writer",
            "*;,n;, lkj!kjlk jkhkjhkjh  lkhj lk – Bloc-notes",
            "Pretty color dirty rug satisfying cleaning - YouTube — Mozilla Firefox",
            "Accès rapide - Opera",
            "Minecraft — Wikipédia - Mozilla Firefox",
            "Minecraft Education",
            "Steampunk — Wikipédia",
            "Les pokémons et la génétique.pdf",
            "draw.io - schéma réseau",
            "Regression with lagged variables - R Studio",
            "Inbox (1) - Telegram",
        ] {
            assert!(!r.title(t), "pris pour un jeu : {t}");
        }
    }

    #[test]
    fn programs_and_sites_are_matched() {
        let r = Reference::builtin();
        assert!(r.program(&Program::new("roblox", "RobloxPlayerBeta", false, vec![1], &["RobloxPlayerBeta.exe"])));
        assert!(r.program(&Program::new("steam", "Steam", true, vec![1], &["steam"])));
        assert!(!r.program(&Program::new("java", "javaw", false, vec![1], &["javaw.exe"])));
        assert!(!r.program(&firefox()));
        assert!(!r.program(&Program::new("mc", "Minecraft Education", true, vec![1], &["Minecraft.Windows.exe"])));
        assert!(r.site("poki.com") && r.site("games.poki.com") && r.site("agar.io."));
        assert!(!r.site("notpoki.com") && !r.site("wikipedia.org") && !r.site("github.io"));
    }

    #[test]
    fn the_foreground_makes_it_probable_and_names_only_the_application() {
        let r = Reference::builtin();
        let o = Observed { foreground: fg("Agar.io - Mozilla Firefox", 10), programs: vec![firefox()], sites: vec![] };
        let h = assess(r, &o).unwrap();
        assert_eq!(h, GameHint { level: GameLevel::Probable, basis: GameBasis::Foreground, app: Some("Firefox".into()) });
        // Le titre ne sort pas du poste (CLASS-2).
        assert!(!serde_json::to_string(&h).unwrap().contains("Agar"));

        // Un jeu ouvert derrière le travail : possible.
        let roblox = Program::new("roblox", "Roblox", true, vec![20], &["RobloxPlayerBeta"]);
        let o = Observed { foreground: fg("main.py - Visual Studio Code", 30), programs: vec![firefox(), roblox.clone()], sites: vec![] };
        assert_eq!(assess(r, &o).unwrap(), GameHint { level: GameLevel::Possible, basis: GameBasis::App, app: Some("Roblox".into()) });
        // Au premier plan, d'après son programme : probable.
        let o = Observed { foreground: fg("", 20), programs: vec![roblox], sites: vec![] };
        assert_eq!(assess(r, &o).unwrap().level, GameLevel::Probable);

        // Un site de jeux, sans l'adresse ; rien du tout : aucune indication.
        let o = Observed { foreground: None, programs: vec![firefox()], sites: vec!["www.crazygames.com".into()] };
        assert_eq!(assess(r, &o).unwrap(), GameHint { level: GameLevel::Possible, basis: GameBasis::Site, app: None });
        let o = Observed { foreground: fg("Moodle - Mozilla Firefox", 10), programs: vec![firefox()], sites: vec!["moodle.fr".into()] };
        assert_eq!(assess(r, &o), None);
    }

    #[test]
    fn the_hint_is_held_then_dropped() {
        let t0 = Instant::now();
        let game = || Observed { foreground: fg("Roblox", 1), ..Default::default() };
        let work = || Observed { foreground: fg("main.py - Visual Studio Code", 1), ..Default::default() };
        let mut w = GameWatch::default();
        assert!(w.tick(true, t0, game), "observé dès l'activation");
        assert_eq!(w.hint().unwrap().level, GameLevel::Probable);
        // Pas de nouvelle observation avant la période.
        assert!(!w.tick(true, t0 + Duration::from_secs(1), || panic!("observation trop tôt")));
        // L'élève revient au travail : l'indication reste 30 s (CLASS-8).
        let mut t = t0;
        while t < t0 + HOLD - SCAN_PERIOD {
            t += SCAN_PERIOD;
            assert!(!w.tick(true, t, work));
        }
        assert!(w.tick(true, t0 + HOLD, work));
        assert_eq!(w.hint(), None);

        // Désactivé (fin de séance, examen, réglage) : tout tombe aussitôt,
        // sans rien observer.
        assert!(w.tick(true, t0 + HOLD + SCAN_PERIOD, game));
        assert!(w.tick(false, t0 + HOLD + SCAN_PERIOD, || panic!("observation désactivée")));
        assert_eq!(w.hint(), None);
        assert!(!w.tick(false, t0 + HOLD * 2, || panic!("observation désactivée")));
    }
}
