# ryface — Phase 1 progress

Milestones and acceptance criteria: [../phase0/06-roadmap.md](../phase0/06-roadmap.md).

## M0 — workspace, CI, packaging skeleton (done 2026-11-30)

- Cargo workspace (edition 2024, MSRV 1.85, `MIT OR Apache-2.0`): `ryface-proto`,
  `ryface-camera`, `ryface-vision`, `ryface-models`, `ryface-core` (placeholders with their
  milestone scope), `ryfaced`, `pam_ryface`, `ryface`, plus `xtask`.
- `ryface-proto`: D-Bus names, `Decision`, `Unavailable`, stable `ExitCode` (0–7, 10, 11)
  and the v1 JSON error envelope; tests pin numbers and names. Schema:
  `schema/cli/v1/error.json`.
- `ryface` CLI: every command of 02-architecture § 8 defined with clap (global `--json`,
  `--color`, `-q`, `-v`, `--non-interactive`, `-y`); `completions` and `man` work, the rest
  return exit 11 `not_implemented` (JSON on stderr with `--json`).
- `pam_ryface.so`: nonstick-based, refuses remote sessions (`PAM_RHOST`, `ssh` TTY,
  `SSH_CONNECTION` in the caller), otherwise "daemon unreachable"; always
  `PAM_AUTHINFO_UNAVAIL`, never prompts, panics caught; tolerant option parsing
  (`timeout=`, `debug`). Smoke-tested through real libpam with `pam_start_confdir` and a
  private config directory: loads, ignores a bad option, steps aside, `pam_deny` decides.
- Standard system files in `data/`: vendor config, D-Bus policy and activation file,
  polkit actions, optional hardened systemd unit, sysusers.d, tmpfiles.d, Debian
  `pam-configs` profile (`Default: no`).
- `cargo xtask install`: prefix/DESTDIR/libexecdir/PAM module dir detection, man pages
  and completions; verified that `/etc/pam.d` is byte-identical after install.
- `cargo xtask check-deps`: glibc build needs only libc, libgcc_s (+ libpam for the
  module); musl build of CLI and daemon is fully static (1.2 MB CLI).
- CI (`.github/workflows/ci.yml`): fmt, clippy `-D warnings`, tests, MSRV, cargo-deny,
  gnu + musl release builds with dependency check, install matrix on Arch, Debian 13,
  Ubuntu 26.04, Fedora, openSUSE Tumbleweed, Alpine, Void.

First green CI run on GitHub 2026-11-30 (run 46381998764), all 12 jobs. The Alpine job
caught that musl targets silently skip `cdylib` outputs: the PAM module is built there with
`-C target-feature=-crt-static`.

Still open from the portability matrix: Artix (OpenRC) and NixOS jobs; the libpam smoke
test as an automated job (planned with M4 as `cargo xtask pam-test`).

## Next: M1 — camera layer

V4L2 discovery and IR node detection on pc-work (`/dev/video2`, `/dev/video6`, GREY
480×360), stable by-id addressing, capture, emitter control, terminal preview.
