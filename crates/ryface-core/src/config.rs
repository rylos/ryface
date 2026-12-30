//! Configuration: built-in defaults, then the vendor file, then admin overrides.
//!
//! Order (later wins, tables merged key by key):
//! 1. defaults compiled into the binary (`data/config.toml`), so ryface runs with an
//!    empty `/etc` and even without its vendor file;
//! 2. `<datadir>/config.toml` (`/usr/share/ryface` by default);
//! 3. `/etc/ryface/config.toml`;
//! 4. `/etc/ryface/config.d/*.toml` in lexical order.

use crate::attention::AttentionMode;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const DEFAULTS: &str = include_str!("../../../data/config.toml");

/// Vendor data directory, set at build time by packagers (`RYFACE_DATADIR`).
pub const DATADIR: &str = match option_env!("RYFACE_DATADIR") {
    Some(d) => d,
    None => "/usr/share/ryface",
};

/// State directory of the daemon (`RYFACE_STATEDIR` at build time).
pub const STATEDIR: &str = match option_env!("RYFACE_STATEDIR") {
    Some(d) => d,
    None => "/var/lib/ryface",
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
    pub quality: QualityConfig,
    pub liveness: LivenessConfig,
    #[serde(default)]
    pub attention: AttentionConfig,
    pub daemon: DaemonConfig,
    /// Written by the enrolment calibration (state directory), informational.
    #[serde(default)]
    pub calibration: Option<CalibrationInfo>,
}

/// The daemon process itself.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DaemonConfig {
    /// Seconds without requests before the daemon exits (D-Bus starts it again on demand).
    /// The camera is closed between requests whatever this is; 0 exits as soon as idle.
    pub idle_timeout: u32,
}

/// Face quality gate. Normally set by the calibration that runs with the first
/// enrolment; edit only if you know why.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QualityConfig {
    /// Minimum distance between the eyes in pixels (smaller = farther away).
    pub min_eye_distance: f32,
    /// Maximum eye distance as a fraction of the image width (too close).
    pub max_eye_distance_ratio: f32,
    pub min_brightness: f32,
    pub max_brightness: f32,
    /// Minimum Laplacian standard deviation on the face (focus / motion blur).
    pub min_sharpness: f32,
    pub max_yaw: f32,
    pub max_pitch: f32,
}

/// Liveness thresholds. They can only be raised above the built-in minimums
/// (decision D-NOPHOTO): lower values are refused.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LivenessConfig {
    pub min_response: f32,
    pub min_relief: f32,
    pub min_curvature: f32,
}

/// Built-in liveness minimums; configuration may only be stricter.
pub const LIVENESS_FLOOR: LivenessConfig = LivenessConfig {
    min_response: 1.12,
    min_relief: 1.08,
    min_curvature: 0.035,
};

/// Attention check thresholds (eyes open + 3-D gaze + head facing the screen).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttentionConfig {
    /// Minimum eyelid height/width ratio on IR cameras.
    pub min_eyes_open: f32,
    /// Maximum horizontal head yaw relative to the enrolled frontal pose.
    pub max_head_yaw: f32,
    /// Maximum horizontal gaze deviation from baseline in degrees.
    pub max_gaze_yaw_deg: f32,
    /// Maximum upward gaze deviation from baseline in degrees.
    pub max_gaze_up_deg: f32,
    /// Maximum downward gaze deviation from baseline in degrees.
    pub max_gaze_down_deg: f32,
}

impl Default for AttentionConfig {
    fn default() -> Self {
        Self {
            min_eyes_open: 0.22,
            max_head_yaw: 0.28,
            max_gaze_yaw_deg: 18.0,
            max_gaze_up_deg: 18.0,
            max_gaze_down_deg: 12.0,
        }
    }
}

/// Lowest similarity threshold accepted in the configuration.
pub const THRESHOLD_FLOOR: f32 = 0.40;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalibrationInfo {
    /// Camera the values were measured with (stable name).
    pub camera: String,
    /// Unix seconds.
    pub date: u64,
    pub eye_distance: f32,
    pub sharpness: f32,
    pub brightness: f32,
    pub samples: u32,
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
    #[serde(default)]
    pub attention: AttentionMode,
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
    /// Written by the enrolment calibration; admin files still win over it.
    pub calibration: PathBuf,
    pub admin: PathBuf,
    pub dropin_dir: PathBuf,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            vendor: Path::new(DATADIR).join("config.toml"),
            calibration: Path::new(STATEDIR).join("calibration.toml"),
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
        if self.daemon.idle_timeout > 86_400 {
            return Err(ConfigError::Invalid(format!(
                "daemon.idle_timeout must be 0..86400 seconds, not {}",
                self.daemon.idle_timeout
            )));
        }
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
        if matches!(self.auth.threshold, Threshold::Value(v) if !(THRESHOLD_FLOOR..=1.0).contains(&v))
        {
            return Err(ConfigError::Invalid(format!(
                "auth.threshold must be strict, standard, relaxed or a number between {THRESHOLD_FLOOR} and 1"
            )));
        }
        let l = &self.liveness;
        let f = LIVENESS_FLOOR;
        if l.min_response < f.min_response
            || l.min_relief < f.min_relief
            || l.min_curvature < f.min_curvature
        {
            return Err(ConfigError::Invalid(format!(
                "liveness thresholds cannot be lower than the built-in minimums (response {}, relief {}, curvature {}): a photo must never unlock",
                f.min_response, f.min_relief, f.min_curvature
            )));
        }
        let q = &self.quality;
        if q.min_eye_distance < 10.0
            || q.min_sharpness < 0.0
            || q.min_brightness < 0.0
            || q.max_brightness > 255.0
            || q.max_yaw > 0.8
            || q.max_pitch > 1.0
        {
            return Err(ConfigError::Invalid(
                "quality limits out of range (min_eye_distance >= 10, brightness 0..255, max_yaw <= 0.8, max_pitch <= 1)".into(),
            ));
        }
        let a = &self.attention;
        if !(0.14..=0.50).contains(&a.min_eyes_open)
            || !(0.10..=0.80).contains(&a.max_head_yaw)
            || !(5.0..=60.0).contains(&a.max_gaze_yaw_deg)
            || !(5.0..=60.0).contains(&a.max_gaze_up_deg)
            || !(5.0..=60.0).contains(&a.max_gaze_down_deg)
        {
            return Err(ConfigError::Invalid(
                "attention limits out of range (min_eyes_open 0.14..0.50, max_head_yaw 0.10..0.80, max_gaze_*_deg 5..60)".into(),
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
    fn security_floors_are_enforced() {
        let low = Config::from_tables(vec![
            ("d".into(), DEFAULTS.into()),
            ("o".into(), "[liveness]\nmin_relief = 1.0\n".into()),
        ]);
        assert!(low.expect_err("refused").to_string().contains("photo"));
        let ok = Config::from_tables(vec![
            ("d".into(), DEFAULTS.into()),
            ("o".into(), "[liveness]\nmin_relief = 1.2\n".into()),
        ]);
        assert_eq!(ok.expect("stricter is fine").liveness.min_relief, 1.2);
        assert!(
            Config::from_tables(vec![
                ("d".into(), DEFAULTS.into()),
                ("o".into(), "[auth]\nthreshold = 0.2\n".into())
            ])
            .is_err()
        );
    }

    #[test]
    fn calibration_layer_sits_below_admin() {
        let c = Config::from_tables(vec![
            ("d".into(), DEFAULTS.into()),
            (
                "cal".into(),
                "[quality]\nmin_eye_distance = 16.0\nmin_sharpness = 2.0\n".into(),
            ),
            ("admin".into(), "[quality]\nmin_sharpness = 4.0\n".into()),
        ])
        .expect("valid");
        assert_eq!(c.quality.min_eye_distance, 16.0);
        assert_eq!(c.quality.min_sharpness, 4.0);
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

    #[test]
    fn attention_config_parses_and_validates() {
        let c = Config::from_tables(vec![
            ("d".into(), DEFAULTS.into()),
            (
                "o".into(),
                "[auth]\nattention = \"gaze\"\n[attention]\nmin_eyes_open = 0.24\nmax_gaze_yaw_deg = 22.0\n".into(),
            ),
        ])
        .expect("valid");
        assert_eq!(c.auth.attention, AttentionMode::Gaze);
        assert_eq!(c.attention.min_eyes_open, 0.24);
        assert_eq!(c.attention.max_gaze_yaw_deg, 22.0);
        assert!(
            Config::from_tables(vec![
                ("d".into(), DEFAULTS.into()),
                ("o".into(), "[attention]\nmin_eyes_open = 0.9\n".into()),
            ])
            .is_err()
        );
        assert!(
            Config::from_tables(vec![
                ("d".into(), DEFAULTS.into()),
                ("o".into(), "[attention]\nmin_eyes_open = 0.05\n".into()),
            ])
            .is_err()
        );
    }
}
