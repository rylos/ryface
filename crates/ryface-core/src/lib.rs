//! Core of ryface: configuration, quality gate, liveness, matching, the encrypted
//! template store and the frame-by-frame verification logic.

pub mod attention;
pub mod config;
pub mod liveness;
pub mod matcher;
pub mod quality;
pub mod session;
pub mod store;

pub use config::Config;
pub use session::{Engine, Observation, Outcome, Tracker, Verifier, VerifyParams};
pub use store::{Store, TemplateSet, UserTemplates};
