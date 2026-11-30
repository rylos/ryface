//! Developer and packager tasks.
//!
//! ```text
//! cargo xtask install [--prefix /usr] [--destdir DIR] [--sysconfdir /etc] [--libexecdir DIR]
//!                     [--pam-moduledir DIR] [--systemd auto|yes|no] [--pam-configs auto|yes|no]
//!                     [--target TRIPLE] [--no-build]
//! cargo xtask check-deps [--target TRIPLE]
//! ```
//!
//! `install` follows the layout in `docs/phase0/07-portability.md`: binaries and vendor
//! data under the prefix, nothing in /etc except what the admin creates, honours DESTDIR
//! for packagers. It never touches PAM configuration.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

type Result<T> = std::result::Result<T, String>;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let res = match args.first().map(String::as_str) {
        Some("install") => install(&args[1..]),
        Some("check-deps") => check_deps(&args[1..]),
        Some("deb") => deb(&args[1..]),
        _ => Err("usage: cargo xtask <install|check-deps|deb> [options]".into()),
    };
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Parses `--key value` pairs and bare `--flag`s.
fn parse_opts(args: &[String], flags: &[&str]) -> Result<BTreeMap<String, String>> {
    let mut m = BTreeMap::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let key = a
            .strip_prefix("--")
            .ok_or_else(|| format!("unexpected argument {a}"))?;
        if let Some((k, v)) = key.split_once('=') {
            m.insert(k.to_string(), v.to_string());
        } else if flags.contains(&key) {
            m.insert(key.to_string(), "yes".into());
        } else {
            let v = it.next().ok_or_else(|| format!("--{key} needs a value"))?;
            m.insert(key.to_string(), v.clone());
        }
    }
    Ok(m)
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn artifact_dir(target: Option<&str>) -> PathBuf {
    let base = env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("target"));
    match target {
        Some(t) => base.join(t).join("release"),
        None => base.join("release"),
    }
}

fn pkg_config_var(pkg: &str, var: &str) -> Option<String> {
    let out = Command::new("pkg-config")
        .args([&format!("--variable={var}"), pkg])
        .output()
        .ok()?;
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

/// The distribution's PAM module directory (see 07-portability § 2, "Paths").
fn detect_pam_moduledir() -> Option<String> {
    if let Some(libdir) = pkg_config_var("pam", "libdir") {
        return Some(format!("{libdir}/security"));
    }
    [
        "/usr/lib64/security",
        "/usr/lib/x86_64-linux-gnu/security",
        "/usr/lib/aarch64-linux-gnu/security",
        "/usr/lib/security",
        "/lib/security",
    ]
    .iter()
    .find(|d| Path::new(d).join("pam_unix.so").exists())
    .map(|d| d.to_string())
}

fn yes_no_auto(v: Option<&String>, auto: impl FnOnce() -> bool) -> Result<bool> {
    match v.map(String::as_str) {
        None | Some("auto") => Ok(auto()),
        Some("yes") => Ok(true),
        Some("no") => Ok(false),
        Some(o) => Err(format!("expected auto|yes|no, got {o}")),
    }
}

fn install(args: &[String]) -> Result<()> {
    let o = parse_opts(args, &["no-build"])?;
    let prefix = o
        .get("prefix")
        .cloned()
        .unwrap_or_else(|| "/usr/local".into());
    let destdir = o
        .get("destdir")
        .map(PathBuf::from)
        .or_else(|| env::var_os("DESTDIR").map(PathBuf::from));
    let sysconfdir = o
        .get("sysconfdir")
        .cloned()
        .unwrap_or_else(|| "/etc".into());
    let libexecdir = o
        .get("libexecdir")
        .cloned()
        .unwrap_or_else(|| format!("{prefix}/lib/ryface"));
    let pam_moduledir = match o.get("pam-moduledir") {
        Some(d) => d.clone(),
        None => detect_pam_moduledir()
            .ok_or("cannot find the PAM module directory; pass --pam-moduledir")?,
    };
    let systemd_unitdir = pkg_config_var("systemd", "systemdsystemunitdir")
        .unwrap_or_else(|| format!("{prefix}/lib/systemd/system"));
    let with_systemd = yes_no_auto(o.get("systemd"), || {
        Path::new("/run/systemd/system").exists()
            || pkg_config_var("systemd", "systemdsystemunitdir").is_some()
    })?;
    let with_pam_configs = yes_no_auto(o.get("pam-configs"), || {
        Path::new("/usr/share/pam-configs").is_dir()
    })?;
    let target = o.get("target").map(String::as_str);

    if !o.contains_key("no-build") {
        let mut cmd = Command::new(env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
        cmd.args([
            "build",
            "--release",
            "-p",
            "ryface",
            "-p",
            "ryfaced",
            "-p",
            "pam_ryface",
        ]);
        if let Some(t) = target {
            cmd.args(["--target", t]);
        }
        run(&mut cmd)?;
    }

    let art = artifact_dir(target);
    let dest = |p: &str| -> PathBuf {
        match &destdir {
            Some(d) => d.join(p.trim_start_matches('/')),
            None => PathBuf::from(p),
        }
    };
    let subst = |s: String| -> String {
        s.replace("@LIBEXECDIR@", &libexecdir)
            .replace("@SYSCONFDIR@", &sysconfdir)
            .replace("@PREFIX@", &prefix)
    };
    let data = root().join("data");

    copy(
        &art.join("ryface"),
        &dest(&format!("{prefix}/bin/ryface")),
        0o755,
    )?;
    copy(
        &art.join("ryfaced"),
        &dest(&format!("{libexecdir}/ryfaced")),
        0o755,
    )?;
    copy(
        &art.join("libpam_ryface.so"),
        &dest(&format!("{pam_moduledir}/pam_ryface.so")),
        0o755,
    )?;
    // The vendor file is a commented reference: the defaults are built into the binaries,
    // and an active copy here would override the enrolment calibration.
    let defaults = fs::read_to_string(data.join("config.toml")).map_err(|e| e.to_string())?;
    let mut reference = String::from(
        "# ryface defaults, for reference only: they are built into the binaries.\n\
         # Override in /etc/ryface/config.toml or /etc/ryface/config.d/*.toml.\n#\n",
    );
    for line in defaults.lines() {
        if !line.trim().is_empty() && !line.trim_start().starts_with('#') {
            reference.push_str("# ");
        }
        reference.push_str(line);
        reference.push('\n');
    }
    write(
        &dest(&format!("{prefix}/share/ryface/config.toml")),
        reference.as_bytes(),
        0o644,
    )?;
    copy(
        &data.join("dbus/org.ryface.Face1.conf"),
        &dest(&format!(
            "{prefix}/share/dbus-1/system.d/org.ryface.Face1.conf"
        )),
        0o644,
    )?;
    template(
        &data.join("dbus/org.ryface.Face1.service.in"),
        &dest(&format!(
            "{prefix}/share/dbus-1/system-services/org.ryface.Face1.service"
        )),
        &subst,
    )?;
    copy(
        &data.join("polkit/org.ryface.policy"),
        &dest(&format!(
            "{prefix}/share/polkit-1/actions/org.ryface.policy"
        )),
        0o644,
    )?;
    if with_systemd {
        template(
            &data.join("systemd/ryfaced.service.in"),
            &dest(&format!("{systemd_unitdir}/ryfaced.service")),
            &subst,
        )?;
        copy(
            &data.join("sysusers/ryface.conf"),
            &dest(&format!("{prefix}/lib/sysusers.d/ryface.conf")),
            0o644,
        )?;
        copy(
            &data.join("tmpfiles/ryface.conf"),
            &dest(&format!("{prefix}/lib/tmpfiles.d/ryface.conf")),
            0o644,
        )?;
    }
    if with_pam_configs {
        copy(
            &data.join("pam-configs/ryface"),
            &dest(&format!("{prefix}/share/pam-configs/ryface")),
            0o644,
        )?;
    }

    // Man pages and completions, generated by the binary just built.
    let ryface = art.join("ryface");
    run(Command::new(&ryface)
        .args(["man"])
        .arg(dest(&format!("{prefix}/share/man/man1"))))?;
    for (shell, path) in [
        ("zsh", format!("{prefix}/share/zsh/site-functions/_ryface")),
        (
            "bash",
            format!("{prefix}/share/bash-completion/completions/ryface"),
        ),
        (
            "fish",
            format!("{prefix}/share/fish/vendor_completions.d/ryface.fish"),
        ),
    ] {
        let out = Command::new(&ryface)
            .args(["completions", shell])
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!("ryface completions {shell} failed"));
        }
        write(&dest(&path), &out.stdout, 0o644)?;
    }

    println!(
        "installed (prefix {prefix}, PAM modules in {pam_moduledir}, systemd: {with_systemd})."
    );
    println!(
        "PAM configuration was not changed. Enable face login with `ryface pam enable <service>`"
    );
    println!("or your distribution's tool (pam-auth-update, authselect, pam-config).");
    Ok(())
}

/// Builds a Debian package from the release artifacts: `cargo xtask deb [--no-build]`.
/// Installing the package never edits PAM; removing it takes ryface out of PAM first.
fn deb(args: &[String]) -> Result<()> {
    let o = parse_opts(args, &["no-build"])?;
    let version = env!("CARGO_PKG_VERSION");
    let arch = String::from_utf8(
        Command::new("dpkg")
            .arg("--print-architecture")
            .output()
            .map_err(|e| format!("dpkg: {e}"))?
            .stdout,
    )
    .map_err(|e| e.to_string())?
    .trim()
    .to_string();
    let stage = root().join("target/deb/ryface");
    let _ = fs::remove_dir_all(&stage);
    let mut inst: Vec<String> = vec![
        "--prefix".into(),
        "/usr".into(),
        "--destdir".into(),
        stage.display().to_string(),
        "--systemd".into(),
        "yes".into(),
        "--pam-configs".into(),
        "yes".into(),
    ];
    if o.contains_key("no-build") {
        inst.push("--no-build".into());
    }
    install(&inst)?;
    let doc = stage.join("usr/share/doc/ryface");
    copy(&root().join("LICENSE-MIT"), &doc.join("LICENSE-MIT"), 0o644)?;
    copy(
        &root().join("LICENSE-APACHE"),
        &doc.join("LICENSE-APACHE"),
        0o644,
    )?;
    copy(
        &root().join("models/MODELS.md"),
        &doc.join("MODELS.md"),
        0o644,
    )?;
    let installed_kb: u64 = walk_size(&stage) / 1024;
    let control = format!(
        "Package: ryface\nVersion: {version}-1\nArchitecture: {arch}\nMaintainer: ryface contributors <noreply@github.com>\n\
Installed-Size: {installed_kb}\nDepends: libc6, libpam0g, libgcc-s1, dbus, polkitd | policykit-1\nSection: admin\nPriority: optional\n\
Homepage: https://github.com/rylos/ryface\nDescription: face authentication for Linux (Windows Hello-style)\n \
IR camera face login with liveness for sudo, polkit, lock screens and greeters,\n \
written in pure Rust with embedded models. PAM is not changed on install:\n \
enable it with `pam-auth-update --enable ryface`.\n"
    );
    let dir = stage.join("DEBIAN");
    write(&dir.join("control"), control.as_bytes(), 0o644)?;
    write(&dir.join("postinst"), POSTINST.as_bytes(), 0o755)?;
    write(&dir.join("prerm"), PRERM.as_bytes(), 0o755)?;
    write(&dir.join("postrm"), POSTRM.as_bytes(), 0o755)?;
    let out = root().join(format!("target/deb/ryface_{version}-1_{arch}.deb"));
    run(Command::new("dpkg-deb")
        .args(["--root-owner-group", "--build"])
        .arg(&stage)
        .arg(&out))?;
    println!("{}", out.display());
    Ok(())
}

const POSTINST: &str = "#!/bin/sh\nset -e\nif [ \"$1\" = configure ]; then\n  if command -v systemd-sysusers >/dev/null 2>&1; then systemd-sysusers ryface.conf;\n  elif ! getent passwd ryface >/dev/null; then adduser --system --group --home /var/lib/ryface --no-create-home ryface; adduser ryface video; fi\n  mkdir -p /var/lib/ryface && chown ryface:ryface /var/lib/ryface && chmod 0700 /var/lib/ryface\n  if [ -d /run/systemd/system ]; then systemctl daemon-reload || true; fi\n  if command -v busctl >/dev/null 2>&1; then busctl call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig >/dev/null 2>&1 || true; fi\n  echo 'ryface installed; PAM unchanged. Run `ryface setup`.'\nfi\nexit 0\n";
const PRERM: &str = "#!/bin/sh\nset -e\nif [ \"$1\" = remove ] || [ \"$1\" = deconfigure ]; then\n  pam-auth-update --package --remove ryface || true\n  /usr/bin/ryface --quiet pam disable --all || true\nfi\nexit 0\n";
const POSTRM: &str = "#!/bin/sh\nset -e\nif [ \"$1\" = purge ]; then rm -rf /var/lib/ryface /etc/ryface/config.d/90-ryface-cli.toml; fi\nexit 0\n";

fn walk_size(p: &Path) -> u64 {
    let Ok(rd) = fs::read_dir(p) else { return 0 };
    rd.flatten()
        .map(|e| {
            let m = e.metadata();
            match m {
                Ok(m) if m.is_dir() => walk_size(&e.path()),
                Ok(m) => m.len(),
                Err(_) => 0,
            }
        })
        .sum()
}

fn run(cmd: &mut Command) -> Result<()> {
    let st = cmd.status().map_err(|e| format!("{cmd:?}: {e}"))?;
    st.success()
        .then_some(())
        .ok_or_else(|| format!("{cmd:?} failed: {st}"))
}

fn copy(src: &Path, dst: &Path, mode: u32) -> Result<()> {
    let bytes = fs::read(src).map_err(|e| format!("{}: {e}", src.display()))?;
    write(dst, &bytes, mode)
}

fn template(src: &Path, dst: &Path, subst: &dyn Fn(String) -> String) -> Result<()> {
    let s = fs::read_to_string(src).map_err(|e| format!("{}: {e}", src.display()))?;
    write(dst, subst(s).as_bytes(), 0o644)
}

fn write(dst: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(p) = dst.parent() {
        fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    fs::write(dst, bytes).map_err(|e| format!("{}: {e}", dst.display()))?;
    fs::set_permissions(dst, fs::Permissions::from_mode(mode))
        .map_err(|e| format!("{}: {e}", dst.display()))?;
    println!("  {}", dst.display());
    Ok(())
}

/// Shared libraries each artifact may depend on (decision D-PORT: libc, libpam, and the
/// unwinder; nothing that a distro update can break).
const BASE_LIBS: &[&str] = &[
    "libc.so.6",
    "libm.so.6",
    "libgcc_s.so.1",
    "libc.musl-x86_64.so.1",
    "libc.musl-aarch64.so.1",
];

fn check_deps(args: &[String]) -> Result<()> {
    let o = parse_opts(args, &[])?;
    let target = o.get("target").map(String::as_str);
    let art = artifact_dir(target);
    let mut bad = Vec::new();
    for (file, extra) in [
        ("ryface", &[][..]),
        ("ryfaced", &[][..]),
        ("libpam_ryface.so", &["libpam.so.0"][..]),
    ] {
        let path = art.join(file);
        // The PAM module is not built for musl targets by default (no musl libpam on
        // glibc hosts); skip it there when absent.
        if !path.exists()
            && file.starts_with("libpam")
            && target.is_some_and(|t| t.contains("musl"))
        {
            println!(
                "{file}: not built for {}, skipped",
                target.unwrap_or_default()
            );
            continue;
        }
        let out = Command::new("readelf")
            .args(["-d", "-W"])
            .arg(&path)
            .output()
            .map_err(|e| format!("readelf: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "readelf failed on {} (built with --release?)",
                path.display()
            ));
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let needed: Vec<String> = text
            .lines()
            .filter(|l| l.contains("(NEEDED)"))
            .filter_map(|l| l.split('[').nth(1)?.split(']').next().map(str::to_string))
            .collect();
        let ok = |lib: &str| {
            BASE_LIBS.contains(&lib) || extra.contains(&lib) || lib.starts_with("ld-linux")
        };
        println!(
            "{file}: {}",
            if needed.is_empty() {
                "static".to_string()
            } else {
                needed.join(", ")
            }
        );
        bad.extend(
            needed
                .iter()
                .filter(|l| !ok(l))
                .map(|l| format!("{file} needs {l}")),
        );
    }
    if bad.is_empty() {
        println!("dependency check passed");
        Ok(())
    } else {
        Err(format!("forbidden dependencies:\n  {}", bad.join("\n  ")))
    }
}
