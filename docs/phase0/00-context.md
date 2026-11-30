# ryface — Phase 0: context

## 1. Why

Howdy works, but on the maintainer's machines it has broken again and again for reasons that
have nothing to do with face recognition:

| Date | Host | What broke | Root cause |
|---|---|---|---|
| 2026-07-11 | pc-casa | `ImportError: libjxl.so.0.11` | `python-dlib-cuda` (AUR) linked against the old libjxl soname |
| 2026-07-11 | pc-casa | `IndexError` in `howdy test` | numpy 2.x API change |
| 2026-11-20 | pc-casa, pc-work | `pacman -Syu` blocked | libjxl 0.12 → 0.13; dlib depends on the old soname, update needs `--assume-installed` + rebuild |
| 2026-11-20 | pc-work | `sudo howdy test` core dump | OpenCV highgui/Qt with `sudo` env_reset under Wayland |
| 2026-10-25 | pc-casa | Howdy never starts in polkit dialogs | polkit ≥ 127 runs `polkit-agent-helper@.service` with `PrivateDevices=yes`; the PAM module opens the camera itself, so it fails. fprintd is not affected because it talks D-Bus |
| 2026-09-08 | pc-work | Lock screen asks for the password first | PAM is serial; Noctalia only calls PAM on submit; workaround with a dummy char feeds `pam_faillock` |
| 2026-10-16 | nb-marco | IR camera OV7251 not usable directly | raw 10-bit, alternating lit/unlit frames, rotated: needs a Python bridge into v4l2loopback |
| 2026-11-25 | upstream | rubberstamps loader broken on Python 3.15 | `load_module()` removed |

Pattern: **the attack surface for breakage is the dependency stack** (Python, numpy, OpenCV,
dlib, CUDA, Qt, libjxl via OpenCV's image codecs), plus **the PAM module doing the camera
work in-process**, which collides with sandboxes and serial PAM conversations.

## 2. Goals

1. **Unbreakable by distro updates.** Pure Rust, models embedded, no runtime dependency on
   Python, OpenCV, dlib, CUDA, ONNX Runtime shared libraries or image codecs. The PAM module
   links only libc and libpam. The daemon links only libc (TPM support loaded on demand).
2. **Windows Hello–class experience.** Sub-second unlock (target p50 < 400 ms from request to
   decision on a Ryzen 1800X, CPU only), works in the dark (IR), never asks "press Enter first".
3. **Spoof-resistant by default.** IR-only matching, emitter on/off differential, RGB/IR
   cross-check when the device has both sensors, a learned liveness model; documented FAR target.
4. **Integrated everywhere** a local, physically present user authenticates: greeters
   (SDDM, Plasma Login Manager, GDM, greetd), lock screens (Noctalia, hyprlock, KDE, GNOME,
   swaylock), sudo/su/run0, polkit (including the sandboxed helper), TTY login, and later
   keyrings, password managers and passkeys.
5. **Standard and portable.** Works on every Linux distribution using only standard
   interfaces, with no unusual changes to the system (07-portability).
6. **Safe to install.** Setup never locks anyone out: password fallback is always kept,
   PAM edits are tested before they are committed and are reversible.
7. **Good tooling.** Enrollment and diagnostics that work over SSH, under sudo and under
   Wayland without a display (terminal preview), and a clear log of every decision.

## 3. Non-goals

- Remote authentication (SSH, RDP): a camera next to the server says nothing about the
  remote user. ryface refuses non-local sessions by design (see 04-security).
- Replacing passwords for decrypting data at rest on first login (LUKS, ecryptfs, KWallet
  first unlock) by default. Possible later only through an explicit TPM-bound opt-in (D-SECRET).
- Being a general face recognition library or a surveillance tool. Templates never leave
  the device by default.
- Supporting cameras with no usable signal (RGB-only is supported but flagged as weak).

## 4. Target hardware (maintainer's machines)

| Host | Camera | Notes |
|---|---|---|
| pc-work | 2× USB "HD Camera" (RGB MJPG/YUYV up to 1280×720 + IR `GREY` 480×360 on `/dev/video2` and `/dev/video6`) | Howdy today on `/dev/video2`, certainty 3.5; Goodix fingerprint via fprintd also present; Hyprland + Noctalia, SDDM |
| pc-casa | USB IR camera | Howdy + `python-dlib-cuda`; SDDM, polkit drop-in for Howdy |
| nb-marco (Surface Pro 5) | OV7251 IR via IPU3, raw 10-bit, alternating lit frames, 90° rotation | Python bridge → v4l2loopback `/dev/video42`; home on ecryptfs |

The design must cover the common Windows Hello USB/laptop cameras (UVC with an IR node and
an emitter that may need a UVC extension-unit command) and odd sensors like the OV7251.

## 5. Phase plan

- **Phase 0 (this):** research, architecture, integration matrix, security model, decision register.
- **Phase 1:** implementation of the core (camera → models → daemon → PAM → setup tool),
  replacing Howdy on pc-work, pc-casa and nb-marco. See 06-roadmap.
- **Phase 2+:** fprintd-compatible interface, TPM-bound secret release, presence lock, passkeys.
