//! Core of ryface: configuration, and (milestones M2–M5) the authentication pipeline,
//! matcher, liveness fusion, lockout counters and the encrypted template store.

pub mod config;

pub use config::Config;
