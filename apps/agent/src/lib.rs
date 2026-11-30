//! Agent du poste élève (IMPL.md, « Architecture »).
//!
//! - [`setup`] : rattachement par le paquet, identité du poste,
//!   installation dans le compte de l'utilisateur (SPEC.md, chap. 7) ;
//! - [`core`] : connexion au relais, séance, capture de l'écran
//!   (SPEC.md, chap. 1) ;
//! - [`restrict`] : restrictions de la séance (SPEC.md, chap. 2), dont le
//!   filtrage web par le proxy local [`webfilter`] ;
//! - [`peda`] : TP, fichiers reçus, rendus et sondage (SPEC.md, chap. 3) ;
//! - [`games`] : repérage des jeux (SPEC.md, 5.3) ;
//! - [`vigil`] : détection de harcèlement et de détresse (SPEC.md, 5.4) ;
//! - [`comm`] : messages, conversation, demande d'aide et diffusion
//!   d'écran (SPEC.md, chap. 4) ;
//! - [`update`] : mise à jour signée, reçue par le relais (SPEC.md, 7.6),
//!   commune avec la console (crate `surveo-update`).
//!
//! L'affichage (indicateur de séance, identification, panneau élève) est
//! fourni par l'application, derrière le trait [`core::Ui`].

pub mod comm;
pub mod core;
pub mod games;
pub mod peda;
pub mod restrict;
pub mod setup;
pub use surveo_update as update;
pub mod vigil;
pub mod webfilter;
