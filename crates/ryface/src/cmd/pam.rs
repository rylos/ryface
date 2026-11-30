//! `ryface pam`: managed, reversible PAM integration.
//!
//! - Debian/Ubuntu: delegates to `pam-auth-update` with the shipped profile.
//! - Fedora/RHEL (`authselect`): explains the supported way instead of editing generated
//!   files.
//! - Everything else: inserts one marker-delimited `auth sufficient pam_ryface.so` line
//!   above the first `auth` line of `/etc/pam.d/<service>`, after a backup, with an atomic
//!   write. `disable` removes exactly that block.
//!
//! Installing the package never calls this (decision D-PORT).

use crate::cli::PamAction;
use crate::{Failure, Output};
use ryface_proto::ExitCode;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

const BEGIN: &str = "# BEGIN ryface (managed by `ryface pam`; remove with `ryface pam disable`)";
const END: &str = "# END ryface";
const LINE: &str = "auth       sufficient   pam_ryface.so";
const PAM_DIR: &str = "/etc/pam.d";
const VENDOR_PAM_DIR: &str = "/usr/lib/pam.d";
const BACKUP_DIR: &str = "/var/lib/ryface/pam-backup";

/// Services offered by default by `ryface pam enable` without arguments in docs/setup.
pub const COMMON: &[&str] = &[
    "sudo",
    "polkit-1",
    "system-local-login",
    "sddm",
    "greetd",
    "gdm-password",
    "kde",
    "login",
];

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ServiceStatus {
    pub service: String,
    pub file: Option<PathBuf>,
    pub ryface: bool,
    pub howdy: bool,
    pub fprintd: bool,
    pub vendor_only: bool,
}

/// Inserts the managed block above the first `auth` line. Idempotent.
pub fn insert_block(text: &str) -> Option<String> {
    if text.contains(BEGIN) {
        return None;
    }
    let mut out = String::with_capacity(text.len() + 128);
    let mut done = false;
    for line in text.split_inclusive('\n') {
        let t = line.trim_start();
        let is_auth = t.starts_with("auth") || t.starts_with("-auth");
        if !done && is_auth {
            out.push_str(BEGIN);
            out.push('\n');
            out.push_str(LINE);
            out.push('\n');
            out.push_str(END);
            out.push('\n');
            done = true;
        }
        out.push_str(line);
    }
    if !done {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&format!("{BEGIN}\n{LINE}\n{END}\n"));
    }
    Some(out)
}

/// Removes the managed block. `None` if there was none.
pub fn remove_block(text: &str) -> Option<String> {
    if !text.contains(BEGIN) {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut inside = false;
    for line in text.split_inclusive('\n') {
        let t = line.trim_end_matches('\n');
        if t == BEGIN {
            inside = true;
            continue;
        }
        if inside {
            if t == END {
                inside = false;
            }
            continue;
        }
        out.push_str(line);
    }
    Some(out)
}

fn active_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#') && !l.is_empty())
}

pub fn status(service: &str) -> ServiceStatus {
    let etc = Path::new(PAM_DIR).join(service);
    let vendor = Path::new(VENDOR_PAM_DIR).join(service);
    let file = if etc.is_file() {
        Some(etc)
    } else if vendor.is_file() {
        Some(vendor.clone())
    } else {
        None
    };
    let text = file
        .as_ref()
        .and_then(|f| fs::read_to_string(f).ok())
        .unwrap_or_default();
    let has = |m: &str| active_lines(&text).any(|l| l.contains(m));
    ServiceStatus {
        service: service.to_string(),
        vendor_only: file.as_deref() == Some(vendor.as_path()),
        ryface: has("pam_ryface.so"),
        howdy: has("pam_howdy.so"),
        fprintd: has("pam_fprintd.so"),
        file,
    }
}

fn require_root() -> Result<(), Failure> {
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } != 0 {
        return Err(Failure::new(
            ExitCode::PermissionDenied,
            "changing PAM needs root: run with sudo",
        ));
    }
    Ok(())
}

fn write_atomic(path: &Path, text: &str) -> Result<(), Failure> {
    let io =
        |e: std::io::Error| Failure::new(ExitCode::Internal, format!("{}: {e}", path.display()));
    let meta = fs::metadata(path).map_err(io)?;
    fs::create_dir_all(BACKUP_DIR).map_err(io)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    fs::copy(path, Path::new(BACKUP_DIR).join(format!("{name}.{stamp}"))).map_err(io)?;
    let tmp = path.with_extension("ryface-tmp");
    {
        let mut f = fs::File::create(&tmp).map_err(io)?;
        f.write_all(text.as_bytes())
            .and_then(|_| f.sync_all())
            .map_err(io)?;
    }
    fs::set_permissions(&tmp, fs::Permissions::from_mode(meta.mode() & 0o7777)).map_err(io)?;
    std::os::unix::fs::chown(&tmp, Some(meta.uid()), Some(meta.gid())).map_err(io)?;
    fs::rename(&tmp, path).map_err(io)
}

fn has_tool(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
        .unwrap_or(false)
}

pub fn run(out: &Output, action: PamAction) -> Result<(), Failure> {
    match action {
        PamAction::Status => {
            let mut services: Vec<String> = COMMON.iter().map(|s| s.to_string()).collect();
            if let Ok(rd) = fs::read_dir(PAM_DIR) {
                for e in rd.flatten() {
                    let n = e.file_name().to_string_lossy().into_owned();
                    if !services.contains(&n)
                        && fs::read_to_string(e.path()).is_ok_and(|t| t.contains(BEGIN))
                    {
                        services.push(n);
                    }
                }
            }
            let list: Vec<ServiceStatus> = services
                .iter()
                .map(|s| status(s))
                .filter(|s| s.file.is_some())
                .collect();
            if out.json {
                out.json_doc(&serde_json::json!({"v": 1, "kind": "pam_status", "services": list}));
                return Ok(());
            }
            for s in &list {
                let mut notes = Vec::new();
                if s.howdy {
                    notes.push("howdy");
                }
                if s.fprintd {
                    notes.push("fprintd");
                }
                if s.vendor_only {
                    notes.push("vendor file only");
                }
                println!(
                    "{:<20} {:<8} {}",
                    s.service,
                    if s.ryface { "ryface" } else { "-" },
                    if notes.is_empty() {
                        String::new()
                    } else {
                        format!("({})", notes.join(", "))
                    }
                );
            }
            Ok(())
        }
        PamAction::Enable { services } => {
            require_root()?;
            if has_tool("pam-auth-update") && Path::new("/usr/share/pam-configs/ryface").is_file() {
                let st = std::process::Command::new("pam-auth-update")
                    .args(["--enable", "ryface"])
                    .status();
                return match st {
                    Ok(s) if s.success() => {
                        if !out.quiet {
                            println!(
                                "Enabled with pam-auth-update (applies to every service using common-auth)."
                            );
                        }
                        Ok(())
                    }
                    _ => Err(Failure::new(ExitCode::Internal, "pam-auth-update failed")),
                };
            }
            if has_tool("authselect") && Path::new("/etc/authselect/authselect.conf").is_file() {
                return Err(Failure::new(
                    ExitCode::Unavailable,
                    "this system manages PAM with authselect: create a custom profile and add `auth sufficient pam_ryface.so` there (see docs/phase0/07-portability.md); ryface does not edit files generated by authselect",
                ));
            }
            if services.is_empty() {
                return Err(Failure::new(
                    ExitCode::Usage,
                    "name the PAM services, e.g. `ryface pam enable sudo polkit-1`",
                ));
            }
            let mut changed = Vec::new();
            for svc in &services {
                if svc.contains('/') || svc.starts_with('.') {
                    return Err(Failure::new(
                        ExitCode::Usage,
                        format!("invalid service name {svc}"),
                    ));
                }
                let path = Path::new(PAM_DIR).join(svc);
                if !path.is_file() {
                    let vendor = Path::new(VENDOR_PAM_DIR).join(svc);
                    let msg = if vendor.is_file() {
                        format!(
                            "{svc} exists only as {} (vendor file). Copy it to {} first if you want ryface there; ryface does not shadow vendor files on its own",
                            vendor.display(),
                            path.display()
                        )
                    } else {
                        format!("no PAM service {svc}")
                    };
                    return Err(Failure::new(ExitCode::Usage, msg));
                }
                let text = fs::read_to_string(&path).map_err(|e| {
                    Failure::new(ExitCode::Internal, format!("{}: {e}", path.display()))
                })?;
                if let Some(new) = insert_block(&text) {
                    write_atomic(&path, &new)?;
                    changed.push(svc.clone());
                }
            }
            if out.json {
                out.json_doc(
                    &serde_json::json!({"v": 1, "kind": "pam_enabled", "changed": changed}),
                );
            } else if !out.quiet {
                if changed.is_empty() {
                    println!("Nothing to change.");
                }
                for c in &changed {
                    let s = status(c);
                    println!(
                        "{c}: ryface enabled{}",
                        if s.howdy {
                            " (howdy is still listed after it; remove it when ryface works for you)"
                        } else {
                            ""
                        }
                    );
                }
                println!(
                    "Your password keeps working: ryface is `sufficient` and steps aside when it cannot decide."
                );
            }
            Ok(())
        }
        PamAction::Disable { services, all } => {
            require_root()?;
            if has_tool("pam-auth-update")
                && Path::new("/usr/share/pam-configs/ryface").is_file()
                && (all || services.is_empty())
            {
                let _ = std::process::Command::new("pam-auth-update")
                    .args(["--remove", "ryface"])
                    .status();
            }
            let targets: Vec<PathBuf> = if all || services.is_empty() {
                fs::read_dir(PAM_DIR)
                    .map(|rd| {
                        rd.flatten()
                            .map(|e| e.path())
                            .filter(|p| p.is_file())
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                services
                    .iter()
                    .map(|s| Path::new(PAM_DIR).join(s))
                    .collect()
            };
            let mut changed = Vec::new();
            for path in targets {
                let Ok(text) = fs::read_to_string(&path) else {
                    continue;
                };
                if let Some(new) = remove_block(&text) {
                    write_atomic(&path, &new)?;
                    changed.push(
                        path.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                    );
                }
            }
            if out.json {
                out.json_doc(
                    &serde_json::json!({"v": 1, "kind": "pam_disabled", "changed": changed}),
                );
            } else if !out.quiet {
                if changed.is_empty() {
                    println!("ryface was not enabled in any PAM file.");
                }
                for c in changed {
                    println!("{c}: ryface removed");
                }
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUDO: &str = "#%PAM-1.0\nauth sufficient /lib/security/pam_howdy.so\nauth            include         system-auth\naccount         include         system-auth\n";

    #[test]
    fn insert_then_remove_is_identity() {
        let with = insert_block(SUDO).expect("inserted");
        assert!(with.contains(LINE));
        let first_auth = with.lines().find(|l| l.starts_with("auth")).expect("auth");
        assert_eq!(first_auth, LINE);
        assert!(insert_block(&with).is_none(), "idempotent");
        assert_eq!(remove_block(&with).expect("removed"), SUDO);
        assert!(remove_block(SUDO).is_none());
    }

    #[test]
    fn file_without_auth_gets_block_appended() {
        let t = "account include system-auth";
        let with = insert_block(t).expect("inserted");
        assert!(with.ends_with(&format!("{END}\n")));
        assert_eq!(
            remove_block(&with).expect("removed"),
            "account include system-auth\n"
        );
    }

    #[test]
    fn optional_auth_lines_count() {
        let t = "-auth optional pam_gnome_keyring.so\n";
        let with = insert_block(t).expect("inserted");
        assert!(with.starts_with(BEGIN));
    }
}
