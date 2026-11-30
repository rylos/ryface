# ryface — Phase 0: security model

## 1. What ryface claims

ryface answers one question: **"is the enrolled user physically in front of this computer
right now?"** It is a convenience factor equivalent to a fingerprint reader, not a secret.
It must be at least as hard to fool as a consumer fingerprint reader and clearly better than
Howdy.

## 2. Threats and mitigations

| # | Threat | Mitigation | Phase |
|---|---|---|---|
| T1 | Printed photo | IR only (paper photos print poorly in IR but not reliably); **emitter on/off differential**: a live face shows strong near-field illumination fall-off and specular eye glints between lit and unlit frames, a flat print shows a uniform change; liveness model | 1 |
| T2 | Phone / monitor replay | screens emit no IR: face visible in RGB but absent/black in IR ⇒ spoof (when both nodes exist); IR-only matching already defeats it | 1 |
| T3 | Video of the user on a screen in front of an RGB-only camera | RGB-only mode is opt-in, labelled weak, liveness `strict` forced, disabled for polkit/sudo by default | 1 |
| T4 | 3D mask / IR-printed photo | out of reach for consumer cameras without depth; temporal micro-motion + blink challenge (opt-in "rubberstamp") raises the bar | 2 |
| T5 | Twin / lookalike / family member | strict threshold option; `bench` shows the margin; Hello has the same limit | — |
| T6 | Sleeping/unconscious user | optional "attention" check: eyes open (landmark-based eye aspect ratio) required in `strict` | 2 |
| T7 | Remote attacker via SSH using the local camera | PAM refuses remote sessions (`PAM_RHOST`, `SSH_*`, seat check via logind/elogind, PAM-item fallback; never fails open) | 1 |
| T8 | Local unprivileged user brute-forcing Verify | caller-based rate limiting, lockout after N failures per target user (default 5 → face disabled for that user until a password success), journal audit | 1 |
| T9 | Template theft | templates are embeddings, not images; encrypted at rest (host key or TPM sealed); daemon user isolation; no network | 1 / 2 |
| T10 | Template replacement (attacker enrolls own face for victim) | only root or the user after password re-auth can enroll; store integrity via AEAD; enrolment events notified (journal + desktop notification) | 1 |
| T11 | Camera injection (v4l2loopback fake device) | bind config to stable USB id + serial; refuse loopback devices unless explicitly configured (nb-marco bridge case, replaced by native source in phase 1); warn when the device identity changes | 1 |
| T12 | Downgrade / tampered binary or models | models embedded and hash-checked at build; packages signed by distro/repo | 1 |
| T13 | faillock side effects (DoS on yourself) | `prompt=never`: face failures are never counted as password failures | 1 |
| T14 | Malicious D-Bus caller spoofing a reply | system bus unique names; PAM module verifies the reply comes from the well-known name owned by uid `ryface` | 1 |

## 3. Liveness design (phase 1)

**Hard requirement (D-NOPHOTO, 2026-11-30):** a photo, printed or on a screen, must never
unlock, exactly like Windows Hello. Liveness is not optional on the authentication path.


Fused score from independent signals; each is cheap:

1. **Emitter differential** — on cameras that alternate emitter frames (OV7251, many UVC IR
   cameras) or where the emitter can be toggled: ratio map lit/unlit over the face crop;
   live skin + 3D geometry produce a characteristic gradient (nose/forehead brighter than
   cheeks/ears), flat media do not.
2. **RGB/IR consistency** — when an RGB node of the same device exists: face found in both,
   positions consistent after calibration; IR texture not "screen-black".
3. **Learned classifier** — MiniFASNet on RGB (when available); IR classifier trained later
   (phase 2) from data collected with consent via `ryface bench --collect`.
4. **Temporal** — micro-motion and landmark jitter across frames; a perfectly static face for
   2 s is suspicious.

`liveness = standard` requires 1+2 when available, otherwise 1+4; `strict` requires all
available signals plus eyes open.

## 4. Matching thresholds and FAR

- Each recognizer ships calibrated thresholds for `strict` (target FAR ≤ 1/100 000, the
  Hello target), `standard` (≤ 1/50 000) and `relaxed` (≤ 1/10 000), measured on public
  benchmarks for the model **and** re-checked on our own IR captures with `ryface bench`.
- k-of-n frame voting lowers the per-attempt FAR roughly geometrically (frames are correlated,
  so measured, not assumed).
- The CLI shows the user's own genuine score margin after enrolment ("your face matches at
  0.71, threshold 0.42: good margin").

## 5. TPM and secrets (phase 2, D-SECRET / D-STORE)

- **Store key sealing:** the host template key sealed to the TPM (`tpmrm0`), optionally bound
  to PCR 7 (Secure Boot state) so templates cannot be decrypted on another machine or after
  disabling Secure Boot.
- **Secret release, Hello-style (opt-in):** a per-user secret (e.g. the KWallet password or
  a random key wrapped into KWallet/gnome-keyring/rbw) sealed to the TPM with a policy only
  ryfaced can satisfy, released to the PAM session (`PAM_AUTHTOK`) only after a face match.
  Security then equals *device possession (TPM) + face + Secure Boot state*, which is the
  Windows Hello model; it is weaker than a typed password against someone who has the laptop
  and your photo-proof face. Off by default, explained in the UI, never for disk encryption by default.

## 6. Privacy

- Never stores images unless the user opts in; snapshots on failure (Howdy feature) off by
  default and auto-pruned (max 20, 7 days) when on.
- No network access at all (seccomp/socket restriction in the daemon itself, plus `PrivateNetwork=yes` under systemd).
- Camera LED: ryface never suppresses it; the IR emitter blink is visible on most devices.
- `ryface forget-me` removes every template, snapshot and log line content for a user.
