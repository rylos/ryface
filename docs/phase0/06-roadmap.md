# ryface — Phase 0: roadmap

## Phase 1 — implementation

Each milestone ends with something runnable on pc-work. Howdy stays installed until M6 and
is removed host by host only after a week without regressions.

| M | Scope | Acceptance |
|---|---|---|
| M0 | Workspace, CI (fmt, clippy, tests, `ldd` dependency check, reproducible model hashes, musl static build), license, install layout with `--prefix`/`DESTDIR` for packagers, distro container matrix skeleton (07-portability § 4) | `cargo build` produces `ryfaced`, `ryface`, `pam_ryface.so`; CI green |
| M1 | `ryface-camera`: discovery, IR node detection, GREY/YUYV/MJPG/Y10 capture, stable addressing by-id, emitter (UVC XU, linux-enable-ir-emitter config), OV7251 raw source; `ryface preview` in terminal | live IR preview of `/dev/video2` on pc-work in a plain terminal and over SSH; OV7251 works on nb-marco without the Python bridge |
| M2 | `ryface-vision` + `ryface-models`: YuNet, alignment, recognizers (dlib ResNet ONNX + SFace/AuraFace), tract runners; `ryface bench --collect` and evaluation | p50 inference < 50 ms per frame on Ryzen 1800X; dlib-ONNX embeddings match Python dlib within 1e-3 on test images; recognizer choice recorded in D-RECOG |
| M3 | `ryfaced`: D-Bus API (+ introspection XML), sessions, store (encrypted), enrolment, lockout, journald audit, systemd unit with hardening, D-Bus/polkit policy files; CLI contract: `--json`/NDJSON with schemas, exit codes, completions, man pages; `ryface test` live view (kitty/sixel/half-blocks) | `ryface enroll` + `ryface test` work as a normal user in foot, Konsole, over SSH and on a TTY; `ryface test --json` streams valid NDJSON against the schema; decision p50 < 400 ms from Verify to Match with a warm daemon |
| M4 | `pam_ryface` + `ryface pam`: sudo, polkit-1 (no sandbox drop-in), login/system-local-login (Noctalia), sddm, greetd; safe edit with test and rollback; `ryface import-howdy` | sudo, polkit dialogs and **rbw system unlock** by face on pc-work and pc-casa, with no `polkit-agent-helper@` drop-in (Howdy's drop-in removed); password always works with the camera covered; no faillock counts from face failures |
| M5 | Liveness v1 (emitter diff, RGB/IR consistency, temporal, MiniFASNet RGB), thresholds calibrated, `doctor` complete | printed photo and phone replay rejected in a documented test protocol (≥ 50 attempts each, 0 accepts); FRR on the maintainer < 5 % over 200 attempts |
| M6 | Packages (AUR, .deb, generic tarball), pam-auth-update/authselect/pam-config profiles, NixOS module draft, docs, migration guide from Howdy, rollout pc-work → pc-casa → nb-marco | Howdy and `python-dlib-cuda` removed from all three hosts; `pacman -Syu` no longer blocked; full CI distro matrix green, `/etc/pam.d` byte-identical after enable → disable on every distro |

## Phase 2

- fprintd-compatible shim (hyprlock, GDM, KDE parallel unlock with no patches).
- Native D-Bus support in Noctalia lock screen (face starts on lock, no Enter).
- TPM-sealed store key and opt-in secret release (KWallet, gnome-keyring, rbw).
- Presence: lock on leave, warm camera on approach.
- IR liveness model trained on collected data; blink/attention checks.
- Fedora / openSUSE packaging.

## Phase 3

- Passkey user verification with credentialsd / XDG portal.
- Third-party GUIs on top of the CLI/D-Bus contract (not first-party, D-GUI).
- Optional GPU backend behind a cargo feature only if a future model needs it (D-COMPUTE).

## Risks

| Risk | Impact | Mitigation |
|---|---|---|
| tract lacks an op used by a chosen model | blocks a recognizer | pick models by tract compatibility in M2; simplify the ONNX graph (onnxsim) at build time |
| RGB-trained recognizers weak on IR | higher FRR | measure in M2; fine-tune on IR later; dlib ResNet is proven on IR by Howdy |
| UVC emitter quirks per camera | camera works only after manual config | reuse linux-enable-ir-emitter's knowledge base; `doctor` guides |
| PAM integration differences across distros | lockouts | marker-based edits, tests before commit, distro tools (pam-auth-update/authselect) |
| Model licenses unclear | redistribution problems | verify each license in M2 against the upstream repo; keep a `MODELS.md` with provenance and hashes |
