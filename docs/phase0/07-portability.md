# ryface — Phase 0: standards and portability

Requirement (maintainer, 2026-11-30): **ryface must be as standard as possible and work on
every Linux distribution without "strange" changes to the system.**

## 1. Rules

| # | Rule | Consequence |
|---|---|---|
| P1 | **Use only standard interfaces** | Kernel V4L2, Linux-PAM API, D-Bus system bus, polkit actions, (e)logind, FHS/UAPI paths. Nothing distro-specific in the core code |
| P2 | **Installing the package changes nothing in the auth path** | Package install only drops files in vendor directories (`/usr/…`). PAM is never edited by install scripts; face login is turned on by the admin with the distro's own tool or `ryface pam enable` |
| P3 | **No sandbox weakening, no patches to other software** | No polkit or systemd drop-ins, no sudoers changes, no patches to lock screens or greeters, no `LD_PRELOAD`, no v4l2loopback, no kernel modules, no udev rules |
| P4 | **No downloads at install or run time** | Models are embedded in the binary (Howdy downloads dlib data in its post-install). Works offline and on immutable systems |
| P5 | **Vendor config in `/usr`, admin config in `/etc`, state in `/var`** | Defaults in `/usr/share/ryface/config.toml`, overrides in `/etc/ryface/config.toml` and `/etc/ryface/config.d/`. Runs with an empty `/etc` (UAPI "hermetic /usr", stateless and image-based systems) |
| P6 | **systemd is used when present, never required** | Works on systemd, OpenRC, runit, s6 and dinit distributions |
| P7 | **Uninstall leaves the system as it was** | `ryface pam disable --all` before removal (package hooks call it), state in `/var/lib/ryface` removed only on purge |
| P8 | **Default distro tools win over our own** | Where a distribution manages PAM with a tool, ryface ships a profile for that tool instead of editing files |

## 2. How each part stays standard

### Binaries and libraries

- `ryfaced` and `ryface`: Rust, statically linked against **musl** for the release
  tarball (runs on any distro, glibc or musl, any age); distro packages may build them
  dynamically against glibc as usual.
- `pam_ryface.so`: must be a normal shared object loaded by the system's libpam, so it is
  built per target: against glibc with a low baseline (glibc 2.28, like manylinux_2_28) for
  the generic tarball, against musl for Alpine/Void-musl, and natively by distro packages.
  On musl the module needs `RUSTFLAGS="-C target-feature=-crt-static"`: musl targets link
  statically by default and cargo then silently skips `cdylib` outputs (found by the Alpine CI job).
  Only libc and libpam are linked; checked in CI.
- No runtime dependencies besides libc, libpam and a D-Bus system bus. TPM support (phase 2)
  is loaded with `dlopen` when `libtss2-esys` is present and simply unavailable otherwise.

### Paths

| What | Path | Note |
|---|---|---|
| Binaries | `/usr/bin/ryface`, `/usr/lib/ryface/ryfaced` (or `libexec`) | configurable via `--prefix`/`--libexecdir` |
| PAM module | the distro's PAM module directory | discovered with `pkg-config --variable=libdir pam` + `/security` at build time: `/usr/lib/security` (Arch), `/usr/lib/x86_64-linux-gnu/security` (Debian/Ubuntu), `/usr/lib64/security` (Fedora/openSUSE), `/lib/security` (Alpine). PAM lines use the bare name `pam_ryface.so`, never an absolute path |
| Vendor config | `/usr/share/ryface/config.toml` | |
| Admin config | `/etc/ryface/config.toml`, `/etc/ryface/config.d/*.toml` | optional |
| State | `/var/lib/ryface/` | templates, host key |
| D-Bus policy | `/usr/share/dbus-1/system.d/org.ryface.Face1.conf` | vendor dir, not `/etc/dbus-1` |
| D-Bus activation | `/usr/share/dbus-1/system-services/org.ryface.Face1.service` | works with dbus-daemon and dbus-broker, with or without systemd (`SystemdService=` used when present) |
| polkit actions | `/usr/share/polkit-1/actions/org.ryface.policy` | only for enrol/preview; no `.rules` files |
| System user | `/usr/lib/sysusers.d/ryface.conf` (systemd) or `useradd -r` in the package script (others) | user `ryface`, supplementary group `video` (exists on every distro) |
| systemd unit | `/usr/lib/systemd/system/ryfaced.service` | optional, adds sandboxing |
| Man pages, completions | `/usr/share/man`, `/usr/share/{zsh,bash-completion,fish}/…` | |

### Service management without systemd

- **Start**: D-Bus activation launches `ryfaced` on the first call on any distro. With
  systemd the activation goes through `ryfaced.service`; without systemd dbus-daemon
  starts it directly (`User=ryface` in the `.service` activation file) — no init script
  needed. OpenRC/runit service files are shipped as optional examples for people who want
  it always running.
- **Sandbox**: when systemd is the service manager the unit adds `ProtectSystem=strict` etc.
  Independently of the init system the daemon **sandboxes itself**: starts as `ryface`
  (never root), `PR_SET_NO_NEW_PRIVS`, **Landlock** (pure-Rust `landlock` crate) restricting
  the filesystem to `/dev/video*`, `/var/lib/ryface`, `/etc/ryface`, `/usr/share/ryface`,
  **seccomp** allow-list (pure-Rust filter), no network sockets except `AF_UNIX`.
  Unsupported kernels (old, no Landlock) degrade gracefully with a warning in `doctor`.
- **Logging**: to journald natively when available, else syslog (`/dev/log`), else stderr;
  same structured fields everywhere.
- **Session checks** (remote session refusal, seat, lid): logind *or* elogind over D-Bus
  (same API); without either, fall back to PAM items (`PAM_RHOST`, `PAM_TTY`) and
  `/proc/acpi/button/lid` / input events. Never fail open.

### PAM integration per distribution family

| Family | Tool | What ryface ships / does |
|---|---|---|
| Debian, Ubuntu, Mint | `pam-auth-update` | `/usr/share/pam-configs/ryface` profile (priority above `unix`, `Default: no`); enabled with `pam-auth-update --enable ryface` |
| Fedora, RHEL, Alma, Rocky | `authselect` | documented custom profile (`authselect create-profile … --base-on local`) with a `with-ryface` feature; `ryface pam enable` drives `authselect` and never edits generated files |
| openSUSE | `pam-config` | `pam-config --add --ryface` support via a module definition, or documented manual line |
| NixOS | NixOS options | a NixOS module (`security.pam.services.<name>.ryface.enable`) upstreamed to nixpkgs; no imperative edits |
| Arch, Alpine, Void, Gentoo, Slackware, others | none | `ryface pam enable <service>` edits `/etc/pam.d/<service>` only on explicit request, marker-delimited, tested, reversible; or the admin adds one line by hand (documented) |

In every case the line is the same: `auth sufficient pam_ryface.so`, placed before the
password module. ryface never touches `account`, `session` or `password` stacks.

### Immutable and image-based systems

Fedora Atomic (Silverblue/Kinoite), openSUSE Aeon/MicroOS, SteamOS, NixOS: everything ryface
needs in `/usr` comes from the package (layered or built into the image); runtime state is
in `/var`, configuration optional in `/etc`. PAM via the distro mechanism above.

## 3. What this removes from the earlier draft

| Earlier idea | Replaced by |
|---|---|
| Creating `/etc/pam.d/polkit-1` as an override | `ryface pam enable polkit-1` uses the distro tool; on tool-less distros it adds the marker line to the existing file only if the admin asks; never shadows a vendor file silently |
| systemd hardening as the only sandbox | self-sandboxing (Landlock + seccomp + unprivileged user) everywhere, systemd unit as an extra layer |
| journald-only logging, logind-only checks | journald/syslog/stderr; logind/elogind/PAM-item fallback |
| `sp5-home-mounted` style scripts via `pam_exec` | built-in `unlock-only` policy (checks an active session for the user through (e)logind or `utmp`) |
| v4l2loopback bridge for OV7251 | native raw source in `ryface-camera` (already D-OV7251) |
| fprintd-compatible shim taking `net.reactivated.Fprint` | stays phase 2, **separate optional package**, refuses to start if a real fprintd owns the name unless multiplex mode is configured |

## 4. Verification: distro test matrix in CI

Each release is built and tested in containers (no camera: a `file:` frame source plays
recorded IR sessions through the real pipeline):

| Distro | libc / init | PAM tool |
|---|---|---|
| Arch Linux | glibc / systemd | manual |
| Debian 13, Ubuntu 26.04 LTS | glibc / systemd | pam-auth-update |
| Fedora (current) | glibc / systemd | authselect |
| openSUSE Tumbleweed | glibc / systemd | pam-config |
| Alpine (current) | musl / OpenRC | manual |
| Void Linux | glibc + musl / runit | manual |
| Artix (OpenRC) | glibc / OpenRC + elogind | manual |
| NixOS | glibc / systemd | NixOS module |

Test per distro: install package → nothing changed in `/etc/pam.d` → `ryface pam enable sudo`
→ PAM conversation test with the `file:` source (match, no match, spoof, unavailable) →
password still works with ryface stopped → `ryface pam disable --all` → `/etc/pam.d`
byte-identical to before.
