//! Niveaux et motifs des alertes (SPEC.md, SENS-10 ; IMPL.md, 5.3).
//!
//! Une phrase n'est repérée que si le modèle donne à l'une des classes
//! sensibles au moins [`THRESHOLD`] ; le doute ne donne rien. Une phrase de
//! détresse est « Préoccupant » d'emblée ; les autres sont « À surveiller »,
//! puis « Préoccupant » à la troisième phrase repérée en [`WINDOW_MS`]. Le
//! même motif au même niveau n'est pas répété avant [`REPEAT_MS`] ; un
//! niveau qui monte part aussitôt.

use std::collections::{HashMap, VecDeque};
use surveo_protocol::{AlertLevel, AlertMotive};

/// Probabilité minimale d'une classe sensible. Mesurée sur la partie de
/// validation du corpus (IMPL.md, 5.3).
pub const THRESHOLD: f32 = 0.80;
pub const WINDOW_MS: u64 = 10 * 60_000;
pub const REPEAT_MS: u64 = 10 * 60_000;
/// Phrases repérées en [`WINDOW_MS`] qui font passer à « Préoccupant ».
pub const CONCERNING_COUNT: usize = 3;

/// Motif de la classe la plus probable, si elle est sensible et assez sûre.
pub fn motive(labels: &[String], probs: &[f32]) -> Option<AlertMotive> {
    let (i, p) = probs.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
    if *p < THRESHOLD {
        return None;
    }
    match labels.get(i)?.as_str() {
        "toxique" => Some(AlertMotive::Insult),
        "harcèlement" => Some(AlertMotive::Harassment),
        "détresse" => Some(AlertMotive::Distress),
        _ => None,
    }
}

#[derive(Default)]
pub struct Scorer {
    /// Heures des phrases repérées dans la fenêtre.
    flags: VecDeque<u64>,
    /// Dernière alerte partie pour chaque motif : niveau et heure.
    sent: HashMap<AlertMotive, (AlertLevel, u64)>,
}

impl Scorer {
    /// Une phrase repérée : rend le niveau de l'alerte à envoyer, s'il y a
    /// lieu.
    pub fn flag(&mut self, motive: AlertMotive, now: u64) -> Option<AlertLevel> {
        self.flags.retain(|t| now < t + WINDOW_MS);
        self.flags.push_back(now);
        let level = if motive == AlertMotive::Distress || self.flags.len() >= CONCERNING_COUNT { AlertLevel::Concerning } else { AlertLevel::Watch };
        let due = match self.sent.get(&motive) {
            None => true,
            Some((prev, at)) => level > *prev || now >= at + REPEAT_MS,
        };
        if !due {
            return None;
        }
        self.sent.insert(motive, (level, now));
        Some(level)
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use AlertLevel::*;
    use AlertMotive::*;

    const T0: u64 = 1_000_000;

    #[test]
    fn only_a_confident_sensitive_class_is_a_motive() {
        let labels: Vec<String> = ["neutre", "toxique", "détresse", "harcèlement"].map(String::from).into();
        assert_eq!(motive(&labels, &[0.05, 0.9, 0.03, 0.02]), Some(Insult));
        assert_eq!(motive(&labels, &[0.01, 0.01, 0.97, 0.01]), Some(Distress));
        assert_eq!(motive(&labels, &[0.0, 0.1, 0.0, 0.9]), Some(Harassment));
        assert_eq!(motive(&labels, &[0.3, 0.6, 0.05, 0.05]), None, "le doute ne donne rien");
        assert_eq!(motive(&labels, &[0.95, 0.03, 0.01, 0.01]), None);
    }

    #[test]
    fn distress_is_concerning_at_once_and_repeats_climb() {
        let mut s = Scorer::default();
        assert_eq!(s.flag(Distress, T0), Some(Concerning));
        assert_eq!(s.flag(Distress, T0 + 60_000), None, "pas répétée avant dix minutes");
        assert_eq!(s.flag(Distress, T0 + REPEAT_MS), Some(Concerning));

        let mut s = Scorer::default();
        assert_eq!(s.flag(Insult, T0), Some(Watch));
        assert_eq!(s.flag(Insult, T0 + 1000), None);
        // Troisième phrase repérée en dix minutes : le niveau monte aussitôt.
        assert_eq!(s.flag(Harassment, T0 + 2000), Some(Concerning));
        assert_eq!(s.flag(Insult, T0 + 3000), Some(Concerning));
        assert_eq!(s.flag(Insult, T0 + 4000), None);

        // Des phrases espacées de plus de dix minutes restent « À surveiller ».
        let mut s = Scorer::default();
        for k in 0..4 {
            assert_eq!(s.flag(Insult, T0 + k * (WINDOW_MS + 1)), Some(Watch));
        }
    }
}
