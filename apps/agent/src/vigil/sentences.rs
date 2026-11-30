//! Phrases terminées du champ où l'élève écrit (SPEC.md, SENS-9 ; IMPL.md,
//! 5.3).
//!
//! Le champ est relu chaque seconde ([`Tracker::observe`]). Une phrase est
//! terminée quand elle est suivie d'une ponctuation finale ou d'un retour à
//! la ligne. La dernière phrase, sans ponctuation, l'est aussi quand le
//! champ se vide (message envoyé), quand son texte est remplacé, quand le
//! champ perd le focus, ou quand elle reste [`IDLE_MS`] sans changer.
//!
//! Chaque phrase n'est rendue qu'une fois : on en garde l'empreinte, en
//! mémoire seulement, jusqu'à la fin de la séance. Le texte déjà présent
//! dans un champ qui prend le focus n'est pas ce que l'élève écrit : il est
//! tenu pour vu.

use std::collections::{HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use surveo_platform::typing::Field;

/// Une phrase sans ponctuation est terminée après ce délai sans
/// changement.
pub const IDLE_MS: u64 = 4_000;
/// Empreintes de phrases vues gardées au plus.
const SEEN_MAX: usize = 4096;
/// Une phrase de moins de lettres n'est pas analysée.
const MIN_LETTERS: usize = 4;

#[derive(Default)]
pub struct Tracker {
    field: Option<String>,
    text: String,
    changed_ms: u64,
    /// La dernière phrase du texte a déjà été rendue (ou tenue pour vue).
    tail_done: bool,
    seen: HashSet<u64>,
    order: VecDeque<u64>,
}

/// Phrases terminées d'un texte, et la dernière, en cours.
pub fn split(text: &str) -> (Vec<&str>, &str) {
    let mut done = vec![];
    let mut start = 0;
    let mut it = text.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let end = match c {
            '\n' => Some(i + 1),
            '.' | '!' | '?' | '…' => match it.peek() {
                // « ?! », « ... » : la phrase finit après le dernier signe.
                Some((_, n)) if matches!(n, '.' | '!' | '?' | '…') => None,
                Some((_, n)) if n.is_whitespace() => Some(i + c.len_utf8()),
                None => Some(i + c.len_utf8()),
                // « 3.5 », « www.site.fr » : pas une fin de phrase.
                Some(_) => None,
            },
            _ => None,
        };
        if let Some(end) = end {
            done.push(&text[start..end]);
            start = end;
        }
    }
    (done, &text[start..])
}

fn normalize(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Empreinte d'une phrase, sans majuscules ni ponctuation finale : « t'es
/// nul » et « T'es nul. » sont la même phrase.
fn fingerprint(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.trim_end_matches(|c: char| matches!(c, '.' | '!' | '?' | '…') || c.is_whitespace()).to_lowercase().hash(&mut h);
    h.finish()
}

impl Tracker {
    /// Tient la phrase pour vue ; rend `true` si elle est nouvelle et
    /// assez longue pour être analysée.
    fn mark(&mut self, s: &str) -> Option<String> {
        let s = normalize(s);
        if s.chars().filter(|c| c.is_alphabetic()).count() < MIN_LETTERS {
            return None;
        }
        let h = fingerprint(&s);
        if !self.seen.insert(h) {
            return None;
        }
        self.order.push_back(h);
        if self.order.len() > SEEN_MAX {
            if let Some(old) = self.order.pop_front() {
                self.seen.remove(&old);
            }
        }
        Some(s)
    }

    /// La dernière phrase du texte connu, si elle n'a pas été rendue.
    fn finish_tail(&mut self, out: &mut Vec<String>) {
        if !self.tail_done {
            let tail = split(&self.text).1.to_string();
            out.extend(self.mark(&tail));
            self.tail_done = true;
        }
    }

    /// Nouvel état du champ qui a le focus (aucun : pas de champ
    /// modifiable) ; rend les phrases terminées à analyser.
    pub fn observe(&mut self, field: Option<Field>, now: u64) -> Vec<String> {
        let mut out = vec![];
        let key = field.as_ref().map(|f| f.key.clone());
        if key != self.field {
            // Le focus a changé : la dernière phrase de l'ancien champ est
            // terminée ; le texte du nouveau est tenu pour vu.
            self.finish_tail(&mut out);
            self.field = key;
            self.text = field.map(|f| f.text).unwrap_or_default();
            let (done, tail) = split(&self.text);
            let existing: Vec<String> = done.iter().map(|s| s.to_string()).chain([tail.to_string()]).collect();
            for s in existing {
                self.mark(&s);
            }
            self.changed_ms = now;
            self.tail_done = true;
            return out;
        }
        let Some(field) = field else { return out };
        if field.text == self.text {
            if now >= self.changed_ms + IDLE_MS {
                self.finish_tail(&mut out);
            }
            return out;
        }
        // Champ vidé (message envoyé), ou texte remplacé : la dernière phrase
        // d'avant est terminée. Une correction garde le début du texte.
        let replaced = field.text.trim().is_empty() || common_prefix(&self.text, &field.text) == 0;
        if replaced {
            self.finish_tail(&mut out);
        }
        let (done, tail) = split(&field.text);
        let done: Vec<String> = done.iter().map(|s| s.to_string()).collect();
        let tail_empty = tail.trim().is_empty();
        for s in done {
            out.extend(self.mark(&s));
        }
        self.text = field.text;
        self.changed_ms = now;
        self.tail_done = tail_empty;
        out
    }

    /// Fin de la séance : tout est oublié.
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

fn common_prefix(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_000_000;

    fn field(key: &str, text: &str) -> Option<Field> {
        Some(Field { key: key.into(), text: text.into() })
    }

    #[test]
    fn sentences_end_with_a_final_mark_or_a_new_line() {
        assert_eq!(split("Bonjour. Ça va ?! Oui"), (vec!["Bonjour.", " Ça va ?!"], " Oui"));
        assert_eq!(split("Le prix est 3.5 euros sur www.site.fr"), (vec![], "Le prix est 3.5 euros sur www.site.fr"));
        assert_eq!(split("ligne un\nligne deux..."), (vec!["ligne un\n", "ligne deux..."], ""));
        assert_eq!(split("Fini…"), (vec!["Fini…"], ""));
    }

    #[test]
    fn a_sentence_is_given_once_when_it_ends() {
        let mut t = Tracker::default();
        assert!(t.observe(field("a", ""), T0).is_empty());
        assert!(t.observe(field("a", "Je suis"), T0 + 1000).is_empty());
        assert!(t.observe(field("a", "Je suis triste"), T0 + 2000).is_empty());
        assert_eq!(t.observe(field("a", "Je suis triste. Pl"), T0 + 3000), ["Je suis triste."]);
        // Corrigée, puis laissée sans changement : terminée.
        assert!(t.observe(field("a", "Je suis triste. Plus perso"), T0 + 4000).is_empty());
        assert!(t.observe(field("a", "Je suis triste. Personne ne me parle"), T0 + 5000).is_empty());
        assert!(t.observe(field("a", "Je suis triste. Personne ne me parle"), T0 + 8000).is_empty());
        assert_eq!(t.observe(field("a", "Je suis triste. Personne ne me parle"), T0 + 9000), ["Personne ne me parle"]);
        assert!(t.observe(field("a", "Je suis triste. Personne ne me parle"), T0 + 20_000).is_empty(), "une seule fois");
    }

    #[test]
    fn a_message_sent_or_a_field_left_ends_its_last_sentence() {
        let mut t = Tracker::default();
        t.observe(field("chat", ""), T0);
        t.observe(field("chat", "t'es vraiment nul"), T0 + 1000);
        // Message envoyé : le champ se vide.
        assert_eq!(t.observe(field("chat", ""), T0 + 2000), ["t'es vraiment nul"]);
        // La même phrase écrite de nouveau n'est pas réanalysée.
        t.observe(field("chat", "T'es vraiment  nul"), T0 + 3000);
        assert!(t.observe(field("chat", ""), T0 + 4000).is_empty());
        // Le focus part ailleurs : la phrase en cours est terminée.
        t.observe(field("chat", "personne ne viendra"), T0 + 5000);
        assert_eq!(t.observe(None, T0 + 6000), ["personne ne viendra"]);
    }

    #[test]
    fn text_already_in_a_field_is_not_what_the_student_writes() {
        let mut t = Tracker::default();
        assert!(t.observe(field("doc", "Un brouillon. Déjà écrit"), T0).is_empty());
        assert!(t.observe(field("doc", "Un brouillon. Déjà écrit"), T0 + 10_000).is_empty());
        assert_eq!(t.observe(field("doc", "Un brouillon. Déjà écrit. Nouveau"), T0 + 11_000), Vec::<String>::new(), "déjà vue");
        assert_eq!(t.observe(field("doc", "Un brouillon. Déjà écrit. Nouveau texte."), T0 + 12_000), ["Nouveau texte."]);
        // Trop courte pour être analysée.
        t.observe(field("doc", "ok"), T0 + 13_000);
        assert!(t.observe(field("doc", ""), T0 + 14_000).is_empty());
        t.clear();
        assert!(t.observe(field("x", "a"), T0).is_empty());
    }
}
