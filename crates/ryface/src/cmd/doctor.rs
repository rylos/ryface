//! `ryface doctor` and `ryface setup`.

use crate::client::Client;
use crate::{Failure, Output};
use ryface_proto::ExitCode;
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Ok,
    Warn,
    Error,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Check {
    pub id: &'static str,
    pub level: Level,
    pub message: String,
}

fn check(id: &'static str, level: Level, message: impl Into<String>) -> Check {
    Check {
        id,
        level,
        message: message.into(),
    }
}

/// Which command, if any, turns the IR emitter on.
fn emitter_check(c: &ryface_core::config::CameraConfig, path: &std::path::Path) -> Check {
    if c.emitter == "none" {
        return check(
            "emitter",
            Level::Ok,
            "no emitter command (camera.emitter = none)",
        );
    }
    if !c.emitter_controls.is_empty() {
        return check(
            "emitter",
            Level::Ok,
            format!(
                "{} emitter control(s) from the configuration",
                c.emitter_controls.len()
            ),
        );
    }
    match ryface_camera::emitter::known_for(path) {
        Some((_, source)) => check(
            "emitter",
            Level::Ok,
            format!("built-in emitter command: {source}"),
        ),
        None => check(
            "emitter",
            Level::Ok,
            "no emitter command needed if the IR LEDs flash during `ryface test`; \
             otherwise see camera.emitter_controls",
        ),
    }
}

pub fn checks() -> Vec<Check> {
    let mut v = Vec::new();
    let cfg = match super::load_config() {
        Ok(c) => {
            v.push(check("config", Level::Ok, "configuration valid"));
            Some(c)
        }
        Err(f) => {
            v.push(check("config", Level::Error, f.message));
            None
        }
    };
    let module = [
        "/usr/lib/security",
        "/usr/lib64/security",
        "/usr/lib/x86_64-linux-gnu/security",
        "/usr/lib/aarch64-linux-gnu/security",
        "/lib/security",
    ]
    .iter()
    .map(|d| Path::new(d).join("pam_ryface.so"))
    .find(|p| p.is_file());
    match module {
        Some(p) => v.push(check(
            "pam_module",
            Level::Ok,
            format!("PAM module installed at {}", p.display()),
        )),
        None => v.push(check(
            "pam_module",
            Level::Error,
            "pam_ryface.so not found in the PAM module directory",
        )),
    }
    let status = Client::connect(Duration::from_secs(15)).and_then(|c| c.status());
    match &status {
        Ok(s) => {
            v.push(check(
                "daemon",
                Level::Ok,
                format!("daemon {} reachable", s["version"].as_str().unwrap_or("?")),
            ));
            let cam = &s["camera"];
            if cam.is_null() {
                v.push(check(
                    "camera",
                    Level::Error,
                    "no usable camera (an IR camera is required; see `ryface devices`)",
                ));
            } else if cam["kind"] == "ir" {
                let path = cam["path"].as_str().unwrap_or("?");
                v.push(check("camera", Level::Ok, format!("IR camera {path}")));
                if let Some(c) = &cfg {
                    v.push(emitter_check(&c.camera, std::path::Path::new(path)));
                }
            } else {
                v.push(check(
                    "camera",
                    Level::Warn,
                    "RGB camera only: weak against photos, sudo/polkit should stay off",
                ));
            }
            match s["enrolled_models"].as_u64() {
                Some(0) | None => v.push(check(
                    "enrolled",
                    Level::Warn,
                    format!(
                        "no face enrolled for {}: run `ryface enroll`",
                        s["user"].as_str().unwrap_or("you")
                    ),
                )),
                Some(n) => v.push(check(
                    "enrolled",
                    Level::Ok,
                    format!(
                        "{n} face model(s) for {}",
                        s["user"].as_str().unwrap_or("you")
                    ),
                )),
            }
            if let Some(mode) = s["attention_mode"].as_str() {
                let msg = match mode {
                    "gaze" => "gaze (eyes open + gaze check enabled)".to_string(),
                    "eyes-open" => "eyes-open (requires open eyes)".to_string(),
                    _ => {
                        "off (enable with `sudo ryface config set auth.attention gaze`)".to_string()
                    }
                };
                v.push(check("attention", Level::Ok, msg));
            }
            if s["locked_out"].as_bool() == Some(true) {
                v.push(check(
                    "lockout",
                    Level::Warn,
                    "face login suspended after repeated failures (5 minutes)",
                ));
            }
        }
        Err(f) => v.push(check("daemon", Level::Error, f.message.clone())),
    }
    let services: Vec<_> = super::pam::COMMON
        .iter()
        .map(|s| super::pam::status(s))
        .filter(|s| s.file.is_some())
        .collect();
    let enabled: Vec<&str> = services
        .iter()
        .filter(|s| s.ryface)
        .map(|s| s.service.as_str())
        .collect();
    if enabled.is_empty() {
        v.push(check(
            "pam",
            Level::Warn,
            "ryface is not enabled in any PAM service: `sudo ryface pam enable sudo polkit-1`",
        ));
    } else {
        v.push(check(
            "pam",
            Level::Ok,
            format!("enabled for {}", enabled.join(", ")),
        ));
    }
    let howdy: Vec<&str> = services
        .iter()
        .filter(|s| s.howdy)
        .map(|s| s.service.as_str())
        .collect();
    if !howdy.is_empty() {
        v.push(check("howdy", Level::Warn, format!("howdy still in PAM for {}: remove it once ryface works (both use the camera in turn)", howdy.join(", "))));
    }
    let dropin = Path::new("/etc/systemd/system/polkit-agent-helper@.service.d");
    if dropin.is_dir() {
        v.push(check(
            "polkit_dropin",
            Level::Warn,
            format!(
                "{} weakens the polkit sandbox for howdy; ryface does not need it",
                dropin.display()
            ),
        ));
    }
    if let Ok(t) = std::fs::read_to_string("/etc/security/faillock.conf") {
        let deny = t.lines().map(str::trim).find_map(|l| {
            l.strip_prefix("deny")
                .map(|r| r.trim_start_matches([' ', '=']).trim().to_string())
        });
        v.push(check(
            "faillock",
            Level::Ok,
            format!(
                "pam_faillock deny = {} (face failures are never counted)",
                deny.unwrap_or_else(|| "3 (default)".into())
            ),
        ));
    }
    v
}

pub fn doctor(out: &Output) -> Result<(), Failure> {
    let v = checks();
    let worst = v
        .iter()
        .map(|c| c.level)
        .max_by_key(|l| *l as u8)
        .unwrap_or(Level::Ok);
    if out.json {
        out.json_doc(&serde_json::json!({"v": 1, "kind": "doctor", "checks": v}));
    } else {
        use std::io::IsTerminal;
        let color = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
        for c in &v {
            let mark = match (c.level, color) {
                (Level::Ok, true) => "\x1b[32m✓\x1b[0m",
                (Level::Warn, true) => "\x1b[33m!\x1b[0m",
                (Level::Error, true) => "\x1b[31m✗\x1b[0m",
                (Level::Ok, false) => "✓",
                (Level::Warn, false) => "!",
                (Level::Error, false) => "✗",
            };
            println!("{mark} {:<14} {}", c.id, c.message);
        }
    }
    if worst == Level::Error {
        Err(Failure::new(ExitCode::Unavailable, "problems found"))
    } else {
        Ok(())
    }
}

pub fn setup(out: &Output) -> Result<(), Failure> {
    if out.json {
        return Err(Failure::new(
            ExitCode::Usage,
            "setup is interactive; use doctor, enroll and pam enable for scripts",
        ));
    }
    println!("1. Checking the installation\n");
    let v = checks();
    for c in &v {
        println!(
            "   {} {}",
            if c.level == Level::Ok { "✓" } else { "!" },
            c.message
        );
    }
    if v.iter()
        .any(|c| c.level == Level::Error && matches!(c.id, "daemon" | "camera" | "pam_module"))
    {
        return Err(Failure::new(
            ExitCode::Unavailable,
            "fix the problems above first",
        ));
    }
    println!("\n2. Enrolling your face\n");
    super::manage::enroll(out, &None, Some("default"), false)?;
    println!("\n3. Enable face login (your password keeps working):\n");
    println!(
        "   sudo ryface pam enable sudo polkit-1           # sudo, run0 and authentication dialogs"
    );
    println!("   sudo ryface pam enable system-local-login      # lock screen and console login");
    println!(
        "\n   Check it any time with `ryface test`; undo with `sudo ryface pam disable --all`."
    );
    Ok(())
}
