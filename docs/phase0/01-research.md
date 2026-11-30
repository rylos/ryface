# ryface — Phase 0: research

Research done 2026-11-30. Items marked **verify** must be confirmed in phase 1 before relying on them.

## 1. Howdy today

- Upstream is alive again: **v3.0.1 (2026-11-14) and v3.0.2 (2026-11-17)** after five years
  on 2.6.1. 3.0 brings a C++ PAM module (replacing the Python one), polkit login-loop fixes,
  model migration fixes. Last push 2026-11-25 (Python 3.15 fix), ~194 open issues.
- **The recognition core is unchanged**: `compare.py` still imports `dlib`, `cv2`, `numpy`;
  dlib HOG or CNN (MMOD) detector, 68-point shape predictor, dlib ResNet 128-d embedding,
  Euclidean distance with a `certainty` threshold (×10). Models stored per user in JSON.
- Even with the C++ PAM module, the module **spawns Python** (`compare.py`) as root, which
  opens the camera in-process. So the polkit sandbox problem and the dependency stack remain.
- Anti-spoofing: none beyond "use an IR camera" and a dark-frame threshold.
- Useful ideas to keep: `dark_threshold` frame rejection, per-user multiple models with
  labels, snapshot on failure (opt-in), rubberstamps (post-match challenges), disable when
  lid closed / on SSH.

## 2. Windows Hello (the reference experience)

- **Face sensors must be IR** with mandatory anti-spoofing; a newer Microsoft revision is
  reported to also want the colour camera (**verify**; reports say it broke unlock in the dark).
- **Published targets:** face FAR < 0.001 % (1 in 100 000), TAR > 95 %, real-world FRR with
  anti-spoofing < 10 %. Microsoft also gives a formula for how many comparisons are needed to
  claim a FAR at a confidence level: ryface's `bench` tool should implement it.
- **Biometrics unlock a key, they are not the secret.** Hello's PIN/biometric gesture unlocks a
  TPM-bound private key; templates and keys never leave the device.
- **Enhanced Sign-in Security (ESS):** the matcher and templates run in a VBS-isolated
  enclave, the sensor has a factory certificate and a secure channel, and the TPM channel is
  bound at boot. With ESS on, only certified sensors work. Linux has no equivalent today; the
  closest affordable approximations are: daemon isolation (separate user, systemd sandbox),
  templates encrypted with a TPM-sealed key, and measured-boot binding (PCR policy) — see 04-security.
- Other Hello behaviours worth copying: "improve recognition" (re-enroll with glasses etc.),
  fallback to PIN after repeated face failures, **Dynamic Lock / presence sensing**
  (lock when you walk away, wake on approach), the same gesture for apps (Hello as passkey
  provider / platform authenticator).

## 3. The fprintd model (the right architecture for Linux)

- fprintd is a **system D-Bus daemon** that owns the reader; `pam_fprintd` is a thin client.
  This avoids device contention and survives sandboxes: the polkit helper cannot open
  `/dev/video*` but can reach the system bus.
- **PAM is serial by design.** Parallel password + biometric is done by the *application*
  running two PAM conversations (GDM does this) or by talking to the daemon directly:
  hyprlock has `fingerprint:enabled` and talks to fprintd **over D-Bus**, in parallel with PAM.
- Implication for ryface: (a) daemon owns the camera; (b) PAM module is a D-Bus client;
  (c) an **fprintd-compatible D-Bus interface** would make every app with fprintd support
  (hyprlock, GDM, KDE) light up with face unlock with zero patches (D-FPCOMPAT).

## 4. polkit ≥ 127

- Authentication runs in the socket-activated `polkit-agent-helper@.service` with
  `PrivateDevices=yes`, a strict `DevicePolicy` and `ProtectHome`. Upstream's man page says a
  PAM module that works with sudo but not polkit "probably hits this sandbox".
- Howdy needs a drop-in that weakens the sandbox (`PrivateDevices=no`, `MemoryDenyWriteExecute=no`
  for dlib-cuda...). With a daemon, **no drop-in is needed**.
- KDE report (Ubuntu 26.04, polkit 127): `pam_fprintd` holds the stack for its whole timeout
  before a typed password is evaluated. ryface's PAM module must keep a short, configurable
  timeout and return immediately when no face is enrolled / no camera present.

## 5. Rust building blocks

| Need | Candidate | Pure Rust? | Note |
|---|---|---|---|
| Camera (V4L2) | `v4l` crate (ioctl bindings, without the `libv4l` feature) | yes (kernel ioctl only) | GREY, YUYV, MJPG, Y10/Y16; DMABUF/mmap streaming |
| MJPEG decode | `zune-jpeg` | yes | only for RGB nodes |
| IR emitter | linux-enable-ir-emitter **7.0.0 (2026-11-07) is now Rust** | yes | reuse as a crate or reuse its config format for UVC XU commands (**verify** API) |
| Inference | **`tract-onnx`** (Sonos) | yes | runs CNN ONNX models on CPU, SIMD, no system libs; slower than ONNX Runtime but our models are tiny |
| Inference (alt) | `ort` 2.x (ONNX Runtime) | no (C++ runtime, can be static or downloaded) | GPU/NPU execution providers; also has `ort-tract` backend |
| Inference (alt) | `candle`, `burn` | yes | would require re-implementing model graphs in Rust; more work, more control |
| Image ops | own code + `fast_image_resize` | yes | affine warp for alignment, CLAHE for IR |
| D-Bus | `zbus` 5 | yes | async daemon, blocking client in PAM module |
| PAM module | `nonstick` (recommended by `pam-sys2` maintainer), `pamsm`, `pam-bindings` | links libpam | libpam ABI stable for ~20 years |
| TPM 2.0 | `tss-esapi` | no (links tpm2-tss) | load on demand / optional feature; or call `systemd-creds` |
| Config | `serde` + `toml` | yes | |
| TUI | `ratatui` | yes | enrollment with half-block terminal preview of the camera |
| Logging | `tracing` + journald | yes | |
| WebAuthn | `libwebauthn` (Linux Credentials project) | yes | phase 3 passkeys |

Benchmark expectation (**verify** in M2): YuNet (~75k params) + a ~1–4 GFLOP recognizer on a
112×112 crop: a few ms to tens of ms on tract with AVX2. Howdy's whole decision takes ~1.3 s on
pc-casa with CUDA, dominated by Python start-up and camera warm-up.

## 6. Models and licenses

The model license matters as much as the code license.

| Role | Model | License | Note |
|---|---|---|---|
| Detection + 5 landmarks | **YuNet** (OpenCV Zoo) | MIT (some sources say Apache-2.0; both permissive, **verify** in repo) | tiny, fast, gives eyes/nose/mouth for alignment |
| Detection | SCRFD / RetinaFace (InsightFace) | **non-commercial research only** | avoid |
| Recognition | **SFace** (OpenCV Zoo) | Apache-2.0 (**verify**) | 128-d, 112×112 |
| Recognition | **AuraFace** (fal.ai) | Apache-2.0 | ArcFace-style 512-d trained on commercially usable data (**verify** accuracy) |
| Recognition | **dlib ResNet v1** converted to ONNX | dlib model released public domain / CC0 (**verify**) | 128-d, the same space Howdy uses → **import of existing Howdy enrolments** |
| Recognition | InsightFace buffalo_l / antelopev2 | **non-commercial** | avoid, even though best accuracy |
| Liveness (RGB) | MiniFASNet V1SE/V2 (Silent-Face, Minivision) | Apache-2.0 | ~1–2 MB ONNX, INT8 available; trained on RGB, weak vs 3D masks |
| Liveness (IR) | none permissively licensed found | — | phase 2: train a small IR model on data we collect, or rely on physics-based checks (emitter diff, RGB/IR cross-check) |

Recognition on IR with RGB-trained embeddings works in practice (Howdy does it with dlib);
the recognizer choice should be settled by measurement on our own IR captures (M2).

## 7. Passkeys on Linux

- The **Linux Credentials** effort (`credentialsd` D-Bus service + reference UI + Firefox
  extension, `libwebauthn` in Rust, a proposed XDG portal) aims to give Linux a platform
  authenticator. As of late 2026 still in development; browsers on Linux only offer security
  keys and phones.
- ryface's chance: be the **user-verification gesture** for a Linux platform authenticator
  (like Hello is for Windows) once credentialsd stabilises. Phase 3, design for it now
  (D-PASSKEY).

## 8. Login surfaces inventory (pc-work today)

`/etc/pam.d`: `sddm`, `sddm-greeter`, `system-local-login`, `login`, `sudo`, `su`, `su-l`,
`polkit-1` (with `pam_fprintd max-tries=2 timeout=15`), `runuser`, `vlock`, `sshd`,
`system-remote-login`, `tigervnc`. Lock screen: Noctalia (service `login`). See
03-integrations for the full matrix.

## Sources

- Howdy repo, releases v3.0.1/v3.0.2 and `howdy/src/compare.py`: https://github.com/boltgolt/howdy
- Windows Hello biometric requirements: https://learn.microsoft.com/windows-hardware/design/device-experiences/windows-hello-biometric-requirements
- Windows Hello face authentication: https://learn.microsoft.com/windows-hardware/design/device-experiences/windows-hello-face-authentication
- Windows Hello Enhanced Sign-in Security: https://learn.microsoft.com/windows-hardware/design/device-experiences/windows-hello-enhanced-sign-in-security
- How Windows Hello for Business works: https://learn.microsoft.com/windows/security/identity-protection/hello-for-business/how-it-works
- Tom's Hardware on the colour-camera requirement: https://www.tomshardware.com/software/windows/microsoft-has-broken-windows-hello-facial-recognition-it-no-longer-works-in-the-dark
- pam_fprintd(8): https://man.archlinux.org/man/extra/fprintd/pam_fprintd.8.en
- hyprlock wiki (fingerprint via fprintd D-Bus): https://wiki.hypr.land/Hypr-Ecosystem/hyprlock/
- polkit-agent-helper(8): https://man.archlinux.org/man/polkit-agent-helper.8.en
- KDE discussion on polkit 127 + fprintd: https://discuss.kde.org/t/polkit-authentication-not-usable-with-password-only-fingerprint/46150
- linux-enable-ir-emitter: https://github.com/EmixamPP/linux-enable-ir-emitter
- ort: https://github.com/pykeio/ort — tract: https://github.com/sonos/tract
- nonstick: https://docs.rs/crate/nonstick/latest — pamsm: https://docs.rs/crate/pamsm/latest
- InsightFace model license: https://github.com/deepinsight/insightface
- face-antispoof-onnx (MiniFASNet ONNX): https://github.com/suriAI/face-antispoof-onnx
- Credentials for Linux (FOSDEM 2026): https://fosdem.org/2026/schedule/event/credentials-for-linux-bringing-passkeys-to-linux
- libwebauthn: https://docs.rs/crate/libwebauthn/latest
- Internal wiki notes: "howdy", "Surface Pro 5 — IR Camera OV7251", "noctalia-greeter", "Login manager su pc-casa", "rbw + rofi-rbw"
