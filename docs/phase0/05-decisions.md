# ryface — Phase 0 decisions

Status: **proposed** = recommendation waiting for the maintainer; **taken** = chosen by the
maintainer; **adopted** = applied in phase 1 after the maintainer's "go ahead", open to revision.

| ID | Topic | Options | Recommendation | Status |
|---|---|---|---|---|
| D-ARCH | Process model | A PAM module does everything (Howdy) · B system daemon owns the camera, thin PAM client (fprintd model) | **B**: survives the polkit sandbox, allows warm camera, parallel native clients, one place for lockout and audit | proposed |
| D-INFER | Inference engine | tract (pure Rust) · ort/ONNX Runtime (C++, GPU) · candle/burn (hand-written graphs) | **tract** by default; `ort` behind a cargo feature only if benchmarks show tract too slow (they should not: models are tiny). No GPU path in phase 1 (CUDA is exactly what breaks today) | proposed |
| D-DETECT | Face detector | YuNet · SCRFD · dlib HOG/MMOD port | **YuNet** (permissive, tiny, 5 landmarks) | proposed |
| D-RECOG | Recognizer | SFace · AuraFace · dlib ResNet (ONNX) · InsightFace | **SFace** (Apache-2.0, 128-d, 38 MB) with **YuNet** (MIT) detection: reproduces OpenCV's reference within ±0.03 cosine. dlib ResNet dropped: no ONNX export exists and converting needs a dlib-format deserializer plus dlib's own 5-point alignment, for the sole benefit of importing Howdy models, which a 10-second re-enrolment replaces (`import-howdy` will explain this). AuraFace too large to embed (~250 MB); InsightFace excluded (non-commercial) | adopted 2026-11-30 (M2) |
| D-LIVE | Liveness phase 1 | none · physics checks · physics + MiniFASNet | **physics (emitter diff, RGB/IR) + temporal**, MiniFASNet on RGB when present; IR model in phase 2 | proposed |
| D-PAMCRATE | PAM binding | nonstick · pamsm · pam-bindings · own FFI | **nonstick** 0.1.2 (safe, module side, PAM items and conversation); its export macro does not catch panics, so `pam_ryface` wraps every hook in `catch_unwind` and steps aside on panic; fallback own minimal FFI if it gets in the way | adopted 2026-11-30 (M0) |
| D-PARALLEL | Password + face at the same time | serial only · grosshack-style parallel option · native clients only | serial default (`prompt=never`), **parallel as opt-in**, native D-Bus clients in phase 2 | proposed |
| D-FPCOMPAT | fprintd-compatible D-Bus interface | no · own interface only · shim `net.reactivated.Fprint` | **phase 2 shim** in a separate optional package (`ryface-fprint-compat`); refuses to start if a real fprintd owns the name unless multiplex mode is configured (pc-work has a Goodix reader) | proposed |
| D-STORE | Template encryption | none · host key file · TPM-sealed key | host key (ChaCha20-Poly1305) in phase 1, TPM sealing optional in phase 2 | proposed |
| D-SECRET | Release secrets (KWallet, rbw, keyrings) on face match | never · TPM-sealed opt-in | **opt-in in phase 2**, off by default, never disk encryption by default | proposed |
| D-WARM | Keep camera warm around lock events | no · opt-in | opt-in, 10 s window after lock/idle events | proposed |
| D-ADAPT | Adaptive template update | no · opt-in rolling set | opt-in rolling "recent" set, originals never replaced | proposed |
| D-PRESENCE | Lock on leave / wake on approach | no · opt-in | phase 2 opt-in | proposed |
| D-PASSKEY | Passkey user verification | no · design for credentialsd | phase 3, interface kept generic now | proposed |
| D-PORT | Portability | distro-specific integration · standard interfaces only | **standard interfaces only, works on every distro without strange system changes**: no PAM edits on install, distro PAM tools first, no sandbox drop-ins/sudoers/patches/udev/kernel modules, no downloads, vendor config in `/usr`, systemd optional (self-sandbox with Landlock+seccomp), musl static CLI/daemon, CI matrix on 8 distros. See 07-portability | **taken** 2026-11-30 (Marco) |
| D-DISTRO | Packages in phase 1 | Arch + Debian · all major | phase 1 packages for **Arch (AUR) and Debian/Ubuntu (.deb)** plus a generic tarball for everything else; the CI matrix (07-portability § 4) proves the others from day one; Fedora/openSUSE/Alpine/NixOS packages follow | proposed |
| D-PKG | Packaging | AUR PKGBUILD · .deb · Flatpak | AUR (`ryface`, `ryface-bin`) + .deb built in CI and attached to GitHub releases (own apt repo later); no Flatpak (system component) | proposed |
| D-LIC | License | MIT/Apache-2.0 · GPL-3.0 · AGPL-3.0 | **MIT OR Apache-2.0**: system component, distro inclusion, Howdy is MIT, models are permissive | **taken** 2026-11-30 (Marco) |
| D-REPO | Repository visibility | public from day one · private until usable | **public from day one** on GitHub (`rylos/ryface`) | **taken** 2026-11-30 (Marco) |
| D-LANG | Repo/UI language | English · Italian | English primary (code, docs, messages), Italian translation of human-readable output | proposed |
| D-GUI | First-party interface | GUI · terminal only | **terminal only**, with a professional, stable CLI (`--json`/NDJSON, schemas, stable exit codes, completions, man pages) and a documented D-Bus API + `ryface-client` crate so third parties can build GUIs. `ryface test` shows the live camera and the match like `howdy test`, rendered in the terminal (kitty/sixel/half-blocks). See 02-architecture § 8 | **taken** 2026-11-30 (Marco) |
| D-COMPUTE | CPU or GPU | CPU only · optional GPU · GPU required | **CPU only**; internal `Backend` trait leaves room for an optional GPU feature that is never required for the PAM path. See 02-architecture § 9 | proposed |
| D-RBW | rbw / polkit-based unlocks | best effort · required | **required in phase 1**: rbw system unlock (polkit `net.rbw.unlock`), Bitwarden/1Password via polkit must work as with Howdy today, without sandbox drop-ins | **taken** 2026-11-30 (Marco) |
| D-NAME | Name | ryface | ryface: binaries `ryfaced`, `ryface`, `pam_ryface.so`, D-Bus `org.ryface.Face1` | proposed |
| D-OV7251 | Surface OV7251 IR camera | keep Python bridge + v4l2loopback · native raw source in ryface-camera | **native source** (unpack 10-bit, lit-frame selection, rotation) — removes the bridge and the loopback-device exception (T11) | proposed |
| D-RGB | RGB-only cameras | refuse · allow weak | allow with `fallback_rgb = true`, warned, `liveness = strict` forced, sudo/polkit off by default | proposed |
| D-NOPHOTO | A photo must never unlock | best effort · hard requirement | **hard requirement, like Windows Hello**: IR node required by default, liveness cannot be switched off for PAM (only `ryface test` may show scores without it), every decision needs the IR liveness checks to pass; M5 acceptance = 0 accepts over ≥ 50 printed-photo and ≥ 50 phone/monitor attempts, repeated at every recognizer or threshold change | **taken** 2026-11-30 (Marco) |

## Answered questions (2026-11-30)

| ID | Answer |
|---|---|
| Q-SCOPE | "Logins that can be managed" meant ryface itself: every login point in 03-integrations. rynas is out of scope. |
| Q-RBW | rbw already works with Howdy through polkit and must work with ryface (D-RBW). TPM secret release (D-SECRET) stays a separate phase 2 opt-in. |
| Q-LIC | MIT OR Apache-2.0, public repository from day one (D-LIC, D-REPO). |
| Q-GUI | Terminal only, professional CLI and stable API for third-party GUIs, `ryface test` with live camera and match (D-GUI). |
| Q-GPU | CPU only (D-COMPUTE). |
