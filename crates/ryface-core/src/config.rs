//! Configuration: built-in defaults, then the vendor file, then admin overrides.
//!
//! Order (later wins, tables merged key by key):
//! 1. defaults compiled into the binary (`data/config.toml`), so ryface runs with an
//!    empty `/etc` and even without its vendor file;
//! 2. `<datadir>/config.toml` (`/usr/share/ryface` by default);
//! 3. `/etc/ryface/config.toml`;
//! 4. `/etc/ryface/config.d/*.toml` in lexical order.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const DEFAULTS: &str = include_str!("../../../data/config.toml");

/// Vendor data directory, set at build time by packagers (`RYFACE_DATADIR`).
pub const DATADIR: &str = match option_env!("RYFACE_DATADIR") {
    Some(d) => d,
    None => "/usr/share/ryface",
};

/// Admin configuration directory (`RYFACE_SYSCONFDIR` at build time).
pub const SYSCONFDIR: &str = match option_env!("RYFACE_SYSCONFDIR") {
    Some(d) => d,
    None => "/etc/ryface",
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub camera: CameraConfig,
    pub auth: AuthConfig,
    #[serde(default)]
    pub services: std::collections::BTreeMap<String, ServicePolicy>,
    pub privacy: PrivacyConfig,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraConfig {
    /// `auto`, `/dev/videoN`, `by-id:NAME` or `by-path:NAME`.
    pub device: String,
    pub fallback_rgb: bool,
    /// `auto` (use `emitter_controls` when given) or `none`.
    pub emitter: String,
    #[serde(default)]
    pub emitter_controls: Vec<EmitterControl>,
    /// `auto` or a number of frames to drop after the stream starts.
    pub warmup_frames: WarmupFrames,
    /// Clockwise rotation in degrees: 0, 90, 180, 270.
    #[serde(default)]
    pub rotate: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmitterControl {
    pub unit: u8,
    pub selector: u8,
    pub control: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum WarmupFrames {
    Count(u32),
    Named(Auto),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Auto {
    Auto,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthConfig {
    pub timeout_ms: u32,
    pub frames_required: u32,
    pub threshold: Threshold,
    pub liveness: Liveness,
    pub lid_closed: LidPolicy,
    pub lockout_after: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Threshold {
    Value(f32),
    Named(ThresholdLevel),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThresholdLevel {
    Strict,
    Standard,
    Relaxed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Liveness {
    // No `off`: a photo must never unlock (decision D-NOPHOTO).
    Standard,
    Strict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LidPolicy {
    Unavailable,
    Ignore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ServicePolicy {
    Allow,
    UnlockOnly,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrivacyConfig {
    pub snapshots_on_failure: bool,
    pub keep_enrolment_images: bool,
}

/// A configuration problem, with the file it came from.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("{path}: {message}")]
    Parse { path: PathBuf, message: String },
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid configuration: {0}")]
    Invalid(String),
}

/// Where configuration files are read from.
#[derive(Debug, Clone)]
pub struct Sources {
    pub vendor: PathBuf,
    pub admin: PathBuf,
    pub dropin_dir: PathBuf,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            vendor: Path::new(DATADIR).join("config.toml"),
            admin: Path::new(SYSCONFDIR).join("config.toml"),
            dropin_dir: Path::new(SYSCONFDIR).join("config.d"),
        }
    }
}

impl Sources {
    /// Existing files in the order they are applied.
    pub fn files(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = [&self.vendor, &self.admin]
            .into_iter()
            .filter(|p| p.is_file())
            .cloned()
            .collect();
        if let Ok(rd) = std::fs::read_dir(&self.dropin_dir) {
            let mut d: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "toml") && p.is_file())
                .collect();
            d.sort();
            v.extend(d);
        }
        v
    }
}

fn merge(base: &mut toml::Table, over: toml::Table) {
    for (k, v) in over {
        match (base.get_mut(&k), v) {
            (Some(toml::Value::Table(b)), toml::Value::Table(o)) => merge(b, o),
            (_, v) => {
                base.insert(k, v);
            }
        }
    }
}

impl Config {
    /// The built-in defaults as TOML text.
    pub fn defaults_text() -> &'static str {
        DEFAULTS
    }

    /// Built-in defaults only.
    pub fn defaults() -> Self {
        #[allow(clippy::expect_used)]
        Self::from_tables(vec![("<built-in>".into(), DEFAULTS.to_string())])
            .expect("built-in defaults are valid")
    }

    /// Loads defaults plus every existing file of `sources`.
    pub fn load(sources: &Sources) -> Result<Self, ConfigError> {
        let mut texts = vec![(PathBuf::from("<built-in>"), DEFAULTS.to_string())];
        for p in sources.files() {
            let s = std::fs::read_to_string(&p).map_err(|e| ConfigError::Io {
                path: p.clone(),
                source: e,
            })?;
            texts.push((p, s));
        }
        Self::from_tables(texts)
    }

    /// Merges TOML documents in order and validates the result.
    pub fn from_tables(texts: Vec<(PathBuf, String)>) -> Result<Self, ConfigError> {
        let mut table = toml::Table::new();
        for (path, text) in texts {
            let t: toml::Table = text
                .parse()
                .map_err(|e: toml::de::Error| ConfigError::Parse {
                    path: path.clone(),
                    message: e.message().to_string(),
                })?;
            merge(&mut table, t);
        }
        let cfg: Config = toml::Value::Table(table)
            .try_into()
            .map_err(|e: toml::de::Error| ConfigError::Parse {
                path: "<merged>".into(),
                message: e.message().to_string(),
            })?;
        cfg.validate()?;
        Ok(cfg)
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if !matches!(self.camera.rotate, 0 | 90 | 180 | 270) {
            return Err(ConfigError::Invalid(format!(
                "camera.rotate must be 0, 90, 180 or 270, not {}",
                self.camera.rotate
            )));
        }
        if !matches!(self.camera.emitter.as_str(), "auto" | "none") {
            return Err(ConfigError::Invalid(format!(
                "camera.emitter must be auto or none, not {:?}",
                self.camera.emitter
            )));
        }
        if !(500..=30_000).contains(&self.auth.timeout_ms) {
            return Err(ConfigError::Invalid(
                "auth.timeout_ms must be between 500 and 30000".into(),
            ));
        }
        if !(1..=10).contains(&self.auth.frames_required) {
            return Err(ConfigError::Invalid(
                "auth.frames_required must be between 1 and 10".into(),
            ));
        }
        // (MSRV 1.91, set by tract)
        if matches!(self.auth.threshold, Threshold::Value(v) if !(0.0..=1.0).contains(&v)) {
            return Err(ConfigError::Invalid(
                "auth.threshold must be strict, standard, relaxed or a number in 0..1".into(),
            ));
        }
        Ok(())
    }

    /// Policy for a PAM service (unlisted services are allowed).
    pub fn service_policy(&self, service: &str) -> ServicePolicy {
        self.services
            .get(service)
            .copied()
            .unwrap_or(ServicePolicy::Allow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_load() {
        let c = Config::defaults();
        assert_eq!(c.camera.device, "auto");
        assert_eq!(c.auth.timeout_ms, 4000);
        assert_eq!(c.auth.threshold, Threshold::Named(ThresholdLevel::Standard));
        assert_eq!(c.camera.warmup_frames, WarmupFrames::Named(Auto::Auto));
        assert_eq!(c.service_policy("sudo"), ServicePolicy::Allow);
    }

    #[test]
    fn overrides_merge() {
        let c = Config::from_tables(vec![
            ("d".into(), DEFAULTS.into()),
            (
                "o".into(),
                "[camera]\ndevice = \"/dev/video2\"\nrotate = 90\n[auth]\nthreshold = 0.42\n[services]\nsddm = \"unlock-only\"\n".into(),
            ),
        ])
        .expect("valid");
        assert_eq!(c.camera.device, "/dev/video2");
        assert_eq!(c.camera.rotate, 90);
        assert!(!c.camera.fallback_rgb); // kept from defaults
        assert_eq!(c.auth.threshold, Threshold::Value(0.42));
        assert_eq!(c.service_policy("sddm"), ServicePolicy::UnlockOnly);
    }

    #[test]
    fn errors_name_the_file() {
        let e = Config::from_tables(vec![
            ("d".into(), DEFAULTS.into()),
            ("/etc/ryface/x.toml".into(), "[camera\n".into()),
        ])
        .expect_err("invalid");
        assert!(e.to_string().starts_with("/etc/ryface/x.toml"));
        let e = Config::from_tables(vec![
            ("d".into(), DEFAULTS.into()),
            ("o".into(), "[camera]\nrotate = 45\n".into()),
        ])
        .expect_err("invalid");
        assert!(e.to_string().contains("rotate"));
        let e = Config::from_tables(vec![
            ("d".into(), DEFAULTS.into()),
            ("o".into(), "[camera]\nbogus = 1\n".into()),
        ])
        .expect_err("unknown key");
        assert!(e.to_string().contains("bogus"));
    }
}
