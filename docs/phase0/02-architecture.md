# ryface — Phase 0: architecture

## 1. Components

```
┌────────────── clients ───────────────┐        ┌──────────── ryfaced (system service) ────────────┐
│ pam_ryface.so  (sudo, polkit, login, │        │  D-Bus  org.ryface.Face1   (+ optional           │
│                 greeters, lockscreens)│ D-Bus │         net.reactivated.Fprint shim, phase 2)    │
│ ryface CLI/TUI (enroll, test, setup) │◄──────►│  Session manager: one camera session at a time,  │
│ lock screens with native support     │        │  queue, cancel, timeouts, lockout counters       │
│ (hyprlock/Noctalia via D-Bus, ph. 2) │        │  Pipeline: capture → quality → detect → align →  │
└──────────────────────────────────────┘        │            liveness → embed → match → decide     │
                                                │  Store: /var/lib/ryface (encrypted templates)    │
                                                │  Camera layer: V4L2, IR emitter, sources         │
                                                └───────────────────────────────────────────────────┘
```

Cargo workspace:

| Crate | Kind | Role |
|---|---|---|
| `ryface-camera` | lib | V4L2 capture (GREY/Y10/Y16/YUYV/MJPG), device discovery and IR node detection, emitter control (UVC XU), frame sources (raw sensors like OV7251: unpack 10-bit, select lit frames, rotate) |
| `ryface-vision` | lib | image ops (resize, affine align, CLAHE), quality metrics (brightness, blur, pose), tract model runners |
| `ryface-models` | lib + build | embedded ONNX models (`include_bytes!` + SHA-256 check at build), model metadata and versioning |
| `ryface-core` | lib | pipeline, matcher, liveness fusion, template format, crypto of the store |
| `ryface-proto` | lib | D-Bus interface definitions and shared types (zbus) |
| `ryfaced` | bin | the daemon |
| `pam_ryface` | cdylib | the PAM module (tiny: no models, no camera code) |
| `ryface` | bin | CLI + TUI: `setup`, `enroll`, `list`, `remove`, `test`, `preview`, `doctor`, `bench`, `import-howdy`, `pam` |

Dependency rule: `pam_ryface` depends only on `ryface-proto` + `nonstick` + blocking zbus.
`ldd pam_ryface.so` must show only libc, libpam, libgcc_s. `ldd ryfaced` only libc
(TPM library loaded with `dlopen` when the feature is enabled). Checked in CI.

## 2. The authentication pipeline

1. **Request** (from PAM or a native client): `Verify(user, context)` where context carries
   service name, TTY/seat, whether the session is remote. Remote → immediate `Unavailable`.
2. **Camera session**: open the configured device(s), enable emitter, discard warm-up frames
   (configurable, auto-calibrated per camera at setup), stream at native rate.
   Warm camera mode (opt-in, D-WARM): keep the device open for N seconds after a lock-screen
   event so the next unlock is instant.
3. **Frame quality gate**: reject dark/overexposed frames (Howdy's `dark_threshold`, but
   adaptive), motion blur (Laplacian variance), unlit frames on alternating emitters.
4. **Detect** faces (YuNet) → pick the largest/most central face. Policy
   `multiple_faces = largest | reject` (default `largest`; `reject` refuses when a second face
   of similar size is in the frame, e.g. someone looking over the shoulder).
5. **Align** using the 5 landmarks to a canonical 112×112 crop; pose estimate from landmarks
   (reject extreme yaw/pitch).
6. **Liveness** (see 04-security): per-frame and temporal signals fused into a score.
7. **Embed** (recognizer) → L2-normalised vector.
8. **Match** against the user's templates: cosine similarity vs per-template-set threshold;
   require **k matching frames out of n** (default 2 of the first 5 good frames) to cut
   single-frame false accepts.
9. **Decide**: `Match`, `NoMatch` (timeout), `Spoof`, `Unavailable` (no camera, lid closed,
   no enrolment, lockout), `Cancelled`. Emit progress signals during the attempt
   (`LookingForFace`, `FaceTooFar`, `TooDark`, `HoldStill`) so UIs can show feedback.
10. **Adaptive update** (opt-in, D-ADAPT): a high-confidence match, or a near-miss followed by a
    successful password within 10 s, adds the sample to a rolling "recent" set (max N, never
    replacing the enrolled originals).

Timeout default 4 s (Howdy config on pc-work), cancellable at any time (password typed,
lock screen dismissed).

## 3. D-Bus interface (draft) — `org.ryface.Face1` on the system bus

Object `/org/ryface/Face1`:

| Method / signal | Caller | Notes |
|---|---|---|
| `Verify(user: s, options: a{sv}) → (result: s, details: a{sv})` | root / PAM | blocking with progress signals on a per-request object; options: timeout, service, remote flag |
| `Cancel(request: o)` | same caller | |
| `ListTemplates(user: s) → a(sst)` | user itself or root | id, label, created |
| `Enroll(user: s, label: s) → o` | user itself (polkit `org.ryface.enroll-self`, password re-auth) or root | returns a request object streaming progress and guidance ("turn left a bit") |
| `RemoveTemplate(user: s, id: s)` | user itself or root | |
| `Preview(device: s) → h` | polkit `org.ryface.preview` | passes a pipe FD with downscaled frames + overlay data for the TUI; disabled during a Verify |
| `GetStatus() → a{sv}` | anyone | cameras, emitter state, models, versions, lockout state of caller |
| signal `Progress(request: o, state: s, hint: s)` | | |

Caller identity from `GetConnectionUnixUser`/pidfd, never from arguments. Verify results are
only useful to a privileged process that trusts the bus (sudo, polkit helper, greeter); a
local attacker calling `Verify` for root gains nothing except a probe, which counts against
the lockout (§ 04-security).

## 4. PAM module behaviour

```
auth  sufficient  pam_ryface.so  [timeout=4] [max_tries=1] [prompt=auto|always|never] [allow_rgb]
```

- Returns `PAM_AUTHINFO_UNAVAIL` immediately (no delay, no faillock hit) when: daemon not
  running, no enrolment for the user, remote session (`PAM_RHOST` set, `SSH_CONNECTION`,
  non-local seat), lid closed, ryface disabled for this service.
- Sends `PAM_TEXT_INFO` "Looking for your face…" and progress hints through the conversation.
- **Never consumes a password**: `prompt=never` (default) does not prompt at all, so a failed
  face attempt cannot feed `pam_faillock`. This kills the "type a char + Enter" workaround.
- Optional **parallel mode** (`parallel=yes`, D-PARALLEL): starts the face verify, then issues
  the password prompt; if the face matches first, the prompt is answered by the module's own
  `PAM_TEXT_INFO` "Face recognised, press Enter" (pam-fprint-grosshack style) and the
  empty Enter returns success. Useful for apps that cannot talk D-Bus. Off by default because
  some conversations mis-handle it.
- Logs one line per decision (journald, else syslog): user, service, result, duration, liveness score.

## 5. Storage and template format

- `/var/lib/ryface/users/<uid>/templates.bin` owned by `ryface:ryface` 0600.
- Content: versioned (`format`, `model_id`, `model_version`, embedding dimension), list of
  template sets `{id, label, created, embeddings[], quality, camera_id}`. No images unless the
  user opts in to "keep enrolment snapshots" (useful to re-embed when models change).
- Encryption at rest: AEAD (ChaCha20-Poly1305, pure Rust) with a host key in
  `/var/lib/ryface/host.key` (0600), or sealed with the TPM (D-STORE).
- **Model upgrades**: a template is bound to its `model_id`. When the recognizer changes, either
  re-embed from kept snapshots or ask the user to re-enroll (`ryface doctor` says so).
- Import: `ryface import-howdy` reads `/etc/howdy/models/<user>.dat` (or `/usr/lib/security/howdy/models`)
  when the dlib-ResNet recognizer is available (D-RECOG), so switching costs nothing.

## 6. Daemon process model

- Runs as the unprivileged user `ryface` (group `video`) and **sandboxes itself on every
  distro**: no-new-privs, Landlock filesystem allow-list, seccomp, `AF_UNIX` only. When
  systemd is the service manager the unit adds its own hardening on top (`ProtectSystem=strict`,
  `ProtectHome=yes`, `PrivateNetwork=yes`, `DeviceAllow=char-video4linux rw`,
  `MemoryDenyWriteExecute=yes`, `SystemCallFilter=@system-service`). systemd is never required
  (07-portability).
- D-Bus activated (works with dbus-daemon or dbus-broker, with or without systemd), stops
  after idle (configurable), so it costs nothing when unused.
- One camera session at a time; concurrent requests queue or join (two PAM stacks for the
  same user at the same seat can share a session).
- Models loaded lazily and kept in memory while the daemon lives (~20–40 MB).

## 7. Configuration

Vendor defaults in `/usr/share/ryface/config.toml`; optional admin overrides in
`/etc/ryface/config.toml` and `/etc/ryface/config.d/*.toml` (ryface runs with an empty `/etc`):

```toml
[camera]
device = "auto"            # auto picks the IR node; or "/dev/video2", or "by-id:usb-…-video-index2"
fallback_rgb = false       # use RGB when no IR node (weak, warns)
emitter = "auto"           # auto | uvc-xu | none
warmup_frames = "auto"

[auth]
timeout_ms = 4000
frames_required = 2
threshold = "standard"     # strict | standard | relaxed | <number>
liveness = "standard"      # off | standard | strict
lid_closed = "unavailable"

[services]                 # per PAM service policy
sudo = "allow"
polkit-1 = "allow"
sddm = "unlock-only"       # only when the user already has an active session (secrets rule, 04-security)
login = "allow"

[privacy]
snapshots_on_failure = false
keep_enrolment_images = false
```

Camera addressing uses stable `/dev/v4l/by-id` / by-path names, because `/dev/videoN` numbers
change between boots (pc-work has eight nodes for two cameras).

## 8. CLI — the public contract

ryface has **no GUI of its own** (D-GUI). The terminal is the only first-party interface, so
the CLI and the D-Bus API are designed as a stable, documented contract that anyone can
build a GUI on (Noctalia plugin, KCM, GNOME panel, Tauri app…) without parsing human text.

### 8.1 Commands

| Command | Purpose |
|---|---|
| `ryface setup` | interactive first run: detect cameras (IR first), test emitter, measure warm-up, enroll the first face, propose and safely apply PAM integration (03-integrations § 3) |
| `ryface enroll [--user U] [--label L]` | guided enrolment with live view, pose guidance (centre, slight left/right/up/down), quality bars |
| `ryface test [--user U] [--device D]` | **like `howdy test`**: live camera view with face box, landmarks, match score vs threshold, MATCH/NO MATCH, liveness signals, frame quality, fps and per-stage timings. Runs the real daemon pipeline, so what you see is what PAM gets |
| `ryface preview [--device D]` | camera only (IR and RGB side by side when both exist), no matching |
| `ryface list [--user U]` / `ryface remove <id>` / `ryface clear` | template management |
| `ryface devices` | cameras found, IR/RGB nodes, formats, stable ids, emitter state |
| `ryface status` | daemon, version, models, configured device, lockout state |
| `ryface config {get,set,show,edit,validate}` | config without hand-editing TOML; `validate` also used by package hooks |
| `ryface pam {status,enable,disable} [service…]` | managed, reversible PAM edits |
| `ryface doctor` | checks daemon, devices, permissions, PAM files, polkit, faillock, Howdy leftovers, models vs templates |
| `ryface bench` | genuine/impostor distributions from captured sessions; FAR/FRR per threshold with the Microsoft confidence formula |
| `ryface import-howdy` | migrate Howdy models |
| `ryface completions <shell>` / `ryface man` | zsh/bash/fish completions, man pages generated from the same definitions (clap) |

### 8.2 Live view in the terminal (`test`, `enroll`, `preview`)

- Renders the real camera image, not ASCII art: **kitty graphics protocol** or **sixel**
  when the terminal supports them (foot, kitty, ghostty, WezTerm, Konsole), **Unicode
  half-blocks** with 256/true colour as fallback (any terminal, SSH, TTY). Detected
  automatically, `--render kitty|sixel|blocks` to force.
- Overlay drawn into the image: face box (green = match, red = no match, amber = spoof
  suspected), 5 landmarks; side panel (ratatui) with score bar and threshold marker,
  liveness signals, brightness/blur, fps, timings, last decisions.
- Frames come from the daemon over a pipe FD (`Preview`), so no camera permissions, no
  `sudo`, no Qt/Wayland environment needed. This removes the `sudo howdy test` core dumps.
- Keys: `q` quit, `space` pause, `s` snapshot (opt-in), `i/r` switch IR/RGB, `t` cycle thresholds.

### 8.3 Machine interface (for GUIs and scripts)

- `--json` on every command: one JSON document; on streaming commands (`test`, `enroll`,
  `preview --meta`) **NDJSON**, one event per line (`frame`, `face`, `score`, `liveness`,
  `progress`, `decision`, `error`), each with `"v": 1`.
- JSON schemas versioned in the repo (`schema/cli/v1/*.json`), additions only within a major
  version; breaking changes bump `v` and keep the old one for a release cycle.
- **Stable exit codes**, documented: 0 ok/match, 1 no match, 2 usage error, 3 spoof
  rejected, 4 unavailable (no camera/enrolment/remote), 5 daemon not reachable,
  6 permission denied, 7 locked out, 10 internal, 11 not implemented (defined in
  `ryface-proto::ExitCode`, tested for stability).
- Never prompts when stdin is not a TTY or with `--non-interactive`; `--yes` for confirmations.
- Errors on stderr with a stable `code` field in JSON mode; human text localised (en, it),
  machine fields never translated.
- `NO_COLOR`, `--color`, `--quiet`, `--verbose`/`-v…` honoured.

### 8.4 The D-Bus API is the real API

- GUIs that need live frames or long-running operations talk to `org.ryface.Face1`
  directly; the CLI itself is just a client of it, so anything the CLI can do a GUI can do.
- Introspection XML and a reference doc versioned in the repo (`api/org.ryface.Face1.xml`),
  interface name carries the major version (`Face1` → `Face2`).
- A published Rust crate `ryface-client` (semver) wraps it; other languages generate
  bindings from the XML (gdbus-codegen, QtDBus, dbus-next).

## 9. Compute: CPU only

**Decision D-COMPUTE: CPU only in phase 1, no GPU path planned.**

- Howdy needed CUDA because dlib's CNN (MMOD) detector is heavy and runs on full frames.
  YuNet is ~75 k parameters and runs in a few ms on CPU; the recognizer runs on one 112×112
  crop per frame; total expected 10–50 ms per frame on a Ryzen 1800X (measured in M2).
  The camera (warm-up, 30 fps) is the bottleneck, not compute.
- A GPU path costs exactly what we want to remove: CUDA/ROCm/ONNX Runtime libraries,
  driver-version coupling (the NVIDIA module on these hosts is patched and rebuilt), hundreds
  of ms of context initialisation on each cold start, and device access inside the sandbox.
- Inference goes through an internal `Backend` trait (tract today). If a future model ever
  needs it, a GPU backend can be added behind a cargo feature (`ort` with CUDA/ROCm, or a
  wgpu/Vulkan backend via burn), off by default and never required for the PAM path.
- Threads: inference pinned to 2–4 threads, so an unlock never stalls the desktop.
