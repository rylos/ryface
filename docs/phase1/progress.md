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
- MSRV stays 1.85 (Debian 13's rustc): no let-chains in the code.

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

## Next

Pipeline on live IR frames, daemon, enrolment.
