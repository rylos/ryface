# Changelog

## 0.8.5 — 2026-12-20

- Dependencies updated: yanked `serde` and `pin-project-lite` releases and the `serde_json`
  advisories are gone.
- Built-in IR emitter command for cameras confirmed by users, sent when the
  configuration gives none (`camera.emitter = "none"` turns it off). First entry: the
  Microdia `0c45:6a15` of the Dell Precision 5570 (#1). `ryface doctor` shows which
  emitter command is in use.
- When the IR emitter does not light the face (lit and unlit frames look the same),
  `ryface enroll` says so and points to `camera.emitter_controls`, instead of the generic
  liveness message; `ryface test` shows the same hint next to the IR response.
- Logins on such a camera end with reason `no_emitter_alternation` instead of
  `liveness_failed`. Consecutive frames are compared even when the camera does not
  alternate, so a dark emitter still produced liveness samples (IR response ~1).
- README: "IR emitter does not light up" section. The default config no longer lists
  `uvc-xu` as a value of `camera.emitter` (only `auto` and `none` are accepted).

## 0.8.4 — 2026-12-03

- Camera: native support for IPU3 CIO2 IR sensors (Surface Pro 5/6, OV7251). ryface sets up
  the media-controller link and receiver format itself, so no `media-ctl` script or
  v4l2loopback bridge is needed. Multi-planar capture and the `ip3y` packed 10-bit format
  are supported; on these pipelines the RGB Bayer sensors are never picked by `auto`.
- Camera: frames are read freshest-first, in consecutive pairs. On slow CPUs the daemon
  used to read every other frame, so IR liveness never received an emitter-on/off pair.
- systemd: `ryfaced.service` may open `/dev/media*` (`DeviceAllow=char-media rw`).

## 0.8.3 — 2026-11-30

- `ryface enroll` draws a schematic face that turns toward the pose asked for (with an
  arrow, mirror view), so the user sees where to move the head without reading.
- D-Bus: `EnrollProgress` gains a fifth argument, `pose` (`center`, `left`, `right`,
  `up`, `down`, `hold`, `ok`), for GUIs that want to draw it too; `--json` progress
  lines carry it as `"pose"`.

## 0.8.2 — 2026-11-30

- `ryface test` and `preview` in sixel terminals (foot, mlterm, contour): 252 grey levels
  instead of 48 and smooth enlargement, so the picture looks as sharp as in kitty.
- The image format is chosen by asking the terminal (kitty graphics query and device
  attributes), so the best one it offers is used: kitty graphics, then sixel, then
  half-blocks. Environment variables are only a fallback for terminals that do not answer.

## 0.8.1 — 2026-11-30

- Camera: a `by-path:` selector works with any of the node's `/dev/v4l/by-path` links.
  udev gives USB cameras two names (`usb-0:…` and `usbv2-0:…`) and the one ryface showed
  could change after a reboot, leaving the camera "not found".

## 0.8.0 — 2026-11-30

First public release (beta). Replaces Howdy on the maintainer's machines.

- `ryfaced` daemon on the system bus (`org.ryface.Face1`), started by D-Bus on demand,
  exits after `daemon.idle_timeout` seconds without requests (default 30, like fprintd);
  the camera is open only during a request. Self-sandboxed with Landlock and seccomp.
- `pam_ryface.so`: thin client for sudo, polkit (run0, rbw-enhanced and other polkit
  users), lock screens, display managers and the console. Silent for users without a
  face model, refuses remote sessions, trusts only the real daemon.
- Neural recognition on the CPU: YuNet detection with landmarks, aligned SFace 128-d
  embeddings, run by tract (pure Rust), models embedded and pinned by SHA-256.
- IR liveness from emitter-lit and unlit frames (response, relief, curvature); cannot be
  disabled, thresholds can only be raised.
- Pose-guided enrolment with automatic calibration of distance, sharpness and brightness
  (`/var/lib/ryface/calibration.toml`); several models per user, any number of users,
  encrypted per-user storage.
- CLI: `setup`, `enroll`, `test` (live view in kitty, sixel or text), `list`, `remove`,
  `clear`, `devices`, `preview`, `status`, `doctor`, `config`, `pam`; `--json` and stable
  exit codes everywhere.
- Configuration in layers with live reload; `ryface pam enable|disable` with backups,
  `pam-auth-update` on Debian and Ubuntu.
- Packages: Arch (AUR `ryface`, `ryface-git`) and Debian/Ubuntu `.deb`; CI on Arch,
  Debian, Ubuntu, Fedora, openSUSE, Alpine and Void.
