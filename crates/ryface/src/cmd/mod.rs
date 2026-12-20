//! Command implementations.

pub mod config;
pub mod devices;
pub mod doctor;
pub mod manage;
pub mod pam;
pub mod preview;
pub mod test;

use crate::Failure;
use ryface_core::config::{Config, Sources};
use ryface_proto::ExitCode;

pub fn load_config() -> Result<Config, Failure> {
    Config::load(&Sources::default()).map_err(|e| Failure::new(ExitCode::Usage, e.to_string()))
}

pub fn camera_error(e: ryface_camera::Error) -> Failure {
    if e.is_permission_denied() {
        Failure::new(
            ExitCode::PermissionDenied,
            format!("{e} (add your user to the `video` group, or run from the local session)"),
        )
    } else if matches!(e, ryface_camera::Error::NotFound(_)) {
        Failure::new(ExitCode::Unavailable, format!("{e}; see `ryface devices`"))
    } else {
        Failure::new(ExitCode::Unavailable, e.to_string())
    }
}

/// Camera options from the configuration, with an optional `--device` override.
pub fn open_options(
    cfg: &Config,
    device: Option<&str>,
) -> Result<ryface_camera::OpenOptions, Failure> {
    let sel = device.unwrap_or(&cfg.camera.device);
    let selector = sel
        .parse()
        .map_err(|e: String| Failure::new(ExitCode::Usage, e))?;
    let emitter = if cfg.camera.emitter == "none" {
        Vec::new()
    } else {
        cfg.camera
            .emitter_controls
            .iter()
            .map(|c| ryface_camera::XuControl {
                unit: c.unit,
                selector: c.selector,
                control: c.control.clone(),
            })
            .collect()
    };
    Ok(ryface_camera::OpenOptions {
        selector,
        allow_rgb: cfg.camera.fallback_rgb || device.is_some(),
        emitter,
        known_emitter: cfg.camera.emitter != "none",
        rotate: (cfg.camera.rotate / 90) as u8,
        fps: 30,
    })
}
