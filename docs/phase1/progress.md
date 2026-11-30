# ryface — Phase 1 progress

Milestones and acceptance criteria: [../phase0/06-roadmap.md](../phase0/06-roadmap.md).

## M0 — workspace, CI, packaging skeleton (done 2026-11-30)

- Cargo workspace (edition 2024, MSRV 1.85 at the time, now 1.91, `MIT OR Apache-2.0`): `ryface-proto`,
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

## M1 — camera layer (done 2026-11-30, OV7251 pending)

- `ryface-camera`: hand-written V4L2/uvcvideo ABI (`sys.rs`, struct sizes and ioctl numbers
  checked at compile time) on top of `libc` only; the `v4l` crate was rejected because it
  needs bindgen/libclang at build time and still uses bitflags 1.
- Discovery from `/sys/class/video4linux`, IR/RGB classification by format, stable names.
  pc-work has two identical cameras that both report serial `0001`, so udev's single
  `/dev/v4l/by-id` name points at whichever enumerated last: ambiguous by-id names are
  dropped and `by-path:` is used.
- Capture with mmap buffers and poll; decoding of GREY, Y10/Y12/Y16, YUYV and MJPEG
  (`zune-jpeg`, pure Rust); rotation; IR emitter control via UVC XU (same unit/selector/
  control values as linux-enable-ir-emitter).
- Lit/unlit detection by alternating brightness steps. pc-work's IR node pulses the emitter
  every other frame by itself (no XU configuration needed): ratio ~1.55 in a dark room,
  ~1.3 in daylight, ~1.04 with nobody in front, so the detector uses sign alternation plus
  a noise floor instead of a ratio.
- Measured on pc-work (`/dev/video2`, GREY 480×360): device open + format + stream start
  ~230 ms, first frame at ~320 ms, steady 30 fps.
- Configuration loader in `ryface-core::config`: built-in defaults (embedded
  `data/config.toml`), vendor file, `/etc/ryface/config.toml`, `config.d/*.toml`, unknown
  keys rejected with the file name in the error.
- CLI: `ryface devices` (human + `--json`), `ryface config show|get|validate`,
  `ryface preview` with kitty/sixel/half-block rendering written in-house
  (`crates/ryface/src/term`), `--json` NDJSON frame metadata. Preview opens the camera
  directly until the daemon exists (M3).
- MSRV was meant to stay 1.85 (Debian 13's rustc); superseded in M2: tract 0.23 needs 1.91.

Pending: native OV7251 source for the Surface (nb-marco offline on 2026-11-30, cannot be
tested); the v4l2loopback bridge keeps working meanwhile since ryface reads any GREY node.

## M2 — models (in progress)

- Models in `models/` with `MODELS.md` (provenance, license, SHA-256); `ryface-models`
  embeds them and its build script refuses a file whose hash differs. Licenses verified
  upstream: YuNet MIT, SFace Apache-2.0.
- `ryface-vision`: YuNet detector and SFace embedder on tract (pure Rust, CPU), Umeyama
  similarity alignment to the ArcFace 112×112 template, bilinear warp.
- YuNet's 2023mar export records 640×640 shapes for every tensor: loaded with
  `with_ignore_value_info` so plans are built for the camera's resolution (cached per size).
- Checked against OpenCV 5.1 (`FaceDetectorYN` + `FaceRecognizerSF`) on six public-domain
  portraits: boxes within 0.5 px, cosine similarities within ±0.03; same person 0.80–0.84,
  different people ≤ 0.27 (SFace's documented threshold 0.363). Timings on the Ryzen 1800X:
  embedding 41 ms, detection ~200 ms on 960×1200 including plan creation.
- Decision D-RECOG settled: SFace + YuNet; dlib ResNet and Howdy import dropped.
- Decision D-NOPHOTO (Marco, 2026-11-30): a photo must never unlock; liveness `off` removed
  from the configuration.

## M3 — daemon, store, CLI (2026-11-30)

- MSRV raised to **1.91**: required by tract 0.23 (Debian 13's rustc 1.85 cannot build it;
  Debian packages will need a newer toolchain). zbus 5.19 is used (zbus 6 needs 1.89 and
  has no blocking API, which the PAM module needs).
- `ryface-core`: quality gate (size, exposure, sharpness, yaw/pitch from landmarks),
  emitter-based liveness (lit/unlit ratio map: response, relief, curvature; albedo cancels
  so a print looks flat), matcher, encrypted store (ChaCha20-Poly1305, host key 0600, uid
  bound as associated data, atomic writes), `Tracker` + `Verifier` (k-of-n frames and
  liveness, `spoof` when a matching face is flat).
- `ryfaced`: `org.ryface.Face1` with `Verify`, `Enroll` (+ `EnrollProgress` signal),
  `ListTemplates`, `RemoveTemplates`, `Test` (socket with JSON events and raw frames),
  `Status`; caller identity from the bus, polkit for self-service, logind/elogind for
  `unlock-only`, lockout after 5 failures for 5 minutes, idle exit after 60 s, models
  warmed at start. `--session` mode for development.
- Enrolment is pose-guided (Marco's request): two frontal samples, then head slightly
  left, right, up, down; side poses skipped after 7 s; liveness must pass, so a photo
  cannot be enrolled; samples must agree with each other.
- CLI: `status`, `list`, `remove`, `clear`, `enroll` (progress bar), `test` (live image
  with box, landmarks, similarity bar with threshold mark, liveness values coloured
  against their thresholds, rolling MATCH/NO MATCH; `--once` for scripts, `--json`).
- `pam_ryface`: real daemon call with timeout, trusts only replies from a connection
  owned by root or the `ryface` user, messages through the conversation (`quiet` to
  silence), never prompts.
- First live results on pc-work (session-bus daemon, scratch store): enrolment OK;
  three verifications MATCH with similarity 0.88–0.95 (threshold 0.50) and liveness
  response 4.9–5.3, relief 1.34–1.48, curvature 0.17–0.21 (thresholds 1.12/1.08/0.035),
  decided 0.26–1.0 s after the camera opened. Detection 17 ms, embedding 41 ms per frame.

## M4 — PAM, packaging, sandbox (2026-11-30)

- `ryface pam status|enable|disable`: marker-delimited block above the first `auth` line,
  backup in `/var/lib/ryface/pam-backup`, atomic write keeping owner and mode; Debian via
  `pam-auth-update` (profile shipped, `Default: no`); authselect systems get guidance
  instead of edits; vendor-only services (`/usr/lib/pam.d`) are never shadowed silently.
- PAM module: silent for users without a face model (`Enrolled` D-Bus method), messages
  "Looking for your face…" / "Face not recognised" / "Face rejected by the liveness check".
  Smoke-tested through real libpam (`pam_start_confdir`, private config dir) against the
  installed system daemon: owner check passes, remote sessions refused.
- Daemon: self-sandbox before any thread (Landlock fully enforced on 7.3: read-only
  filesystem except the state dir, device ioctls only under /dev, Unix sockets resolvable
  under /run; seccomp deny-list, AF_UNIX only) on top of the systemd unit hardening;
  configuration reloaded when a file changes (invalid ones refused); lid-closed check.
- CLI: `doctor`, `setup`, `config set|edit` (validated CLI drop-in
  `config.d/90-ryface-cli.toml`), terminal polkit agent (`pkttyagent`) like systemctl;
  polkit `preview`/`enroll-self` ask for the password outside the active session.
- Packaging: Arch `PKGBUILD` (release) and `ryface-git`, both with `pre_remove` that
  takes ryface out of PAM; `cargo xtask deb` with postinst (sysusers or adduser), prerm
  (pam-auth-update removal + `pam disable --all`), purge in postrm.
- CI: every distro job now checks `config validate`, `devices`, `pam status`, the
  documented exit code 5 without a bus, and a PAM enable → disable round trip that leaves
  `/etc/pam.d` byte-identical (pam-auth-update on Debian/Ubuntu). First fully green run:
  46398034711. Debian package job added (build, install, `pam enable`, remove).
- Installed on pc-work as `ryface-git` (pacman): user `ryface` (uid 962, group video),
  daemon D-Bus activated under systemd with Landlock + seccomp. PAM enabled for `sudo`,
  `polkit-1`, `system-local-login`, above Howdy (kept as fallback until the rollout).
  pc-work's `sudo` is NOPASSWD, so face login is exercised through polkit, `su` and the
  lock screen. Camera pinned with `ryface config set camera.device by-path:…` because the
  two identical cameras make by-id ambiguous.

- Calibration at first enrolment (2026-11-30): distance, sharpness and brightness measured
  on 12 samples and written to `/var/lib/ryface/calibration.toml`; `[quality]` and
  `[liveness]` configurable, similarity and liveness only above their floors. Enrolment on
  the system daemon done by Marco.

## M6 rollout on pc-work (2026-11-30)

- Howdy removed from `sudo`, `polkit-1`, `system-local-login`; `sddm` switched from Howdy to
  ryface (same position, after `pam_unix try_first_pass`). `kde` and `login` include
  `system-local-login`, run0 authorizes through polkit.
- `polkit-agent-helper@` drop-in (`PrivateDevices=no` …) removed; `howdy-git` and
  `python-dlib-cuda` uninstalled. Backups in `/var/lib/ryface/pam-backup/pre-howdy-removal-20261130/`.
- Verified by Marco: rbw-enhanced unlock through polkit (sandboxed helper, no drop-in):
  match, similarity 0.71, live, 315 ms. Noctalia lock screen: match, 0.73, live, 263 ms.

## Releases (2026-11-30)

- 0.8.0 (beta): first release, `.deb` on GitHub, AUR `ryface` and `ryface-git`; packages
  built and tested in CI (`aur.yml`, artifacts installed on pc-work and pc-casa).
- 0.8.1: any `/dev/v4l/by-path` alias selects the camera (pc-casa lost it after a reboot
  when udev's `usb-0`/`usbv2-0` order changed).
- 0.8.2: terminal image protocol chosen by asking the terminal (kitty graphics, sixel via
  DA1, half-blocks); sixel with 252 greys and bilinear enlargement. Confirmed by Marco in
  foot on pc-casa. Package `check()` limited to two jobs (OOM on CI runners).
- pc-casa: Howdy replaced like pc-work, enrolled, working.

## Next

- M5: photo and phone attack protocol (≥50 attempts each, 0 accepts).
- SDDM greeter check at next login; native OV7251 source for nb-marco.
