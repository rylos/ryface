# ryface

Face authentication for Linux, written in Rust. A Windows Hello–style replacement for
[Howdy](https://github.com/boltgolt/howdy): a small daemon owns the IR camera, a thin PAM
module asks it "is this the user, and is it a real face?", and every login point
(sudo, polkit dialogs, run0, lock screens, greeters, console) gets the same fast,
spoof-resistant face unlock. Your password always keeps working.

- **Nothing to break.** No Python, dlib, OpenCV, CUDA or system ML libraries: one Rust
  daemon with the models embedded (pinned by SHA-256). A distribution update cannot break
  your login the way `python-dlib` + `libjxl` updates break Howdy.
- **A photo never unlocks.** IR camera required by default. The daemon uses the camera's
  emitter: on a real face the lit/unlit ratio shows 3-D relief (the nose returns far more
  IR than the cheeks), on a print it is flat because the printed texture cancels out, and
  screens emit no IR at all. Liveness cannot be switched off for logins.
- **Works where Howdy struggles.** The camera lives in the daemon, so authentication also
  works inside polkit's sandboxed helper (no `PrivateDevices=no` drop-in), never feeds
  `pam_faillock` (no password is consumed), and refuses SSH sessions by design.
- **Standard everywhere.** Standard interfaces only (V4L2, PAM, D-Bus, polkit, logind or
  elogind). Installing never edits PAM; the daemon sandboxes itself (Landlock + seccomp)
  with or without systemd. CI installs it on Arch, Debian, Ubuntu, Fedora, openSUSE,
  Alpine and Void.
- **A real CLI.** Every command has `--json`, stable exit codes, completions and man pages;
  the D-Bus API is documented, so GUIs can be built on top.

Status: **phase 1, usable on the maintainer's machines; not yet released.**
Progress and measurements: [docs/phase1/progress.md](docs/phase1/progress.md).

## Install

Arch Linux (development version):

```sh
git clone https://github.com/rylos/ryface && cd ryface/packaging/arch-git && makepkg -si
```

Debian/Ubuntu: `cargo xtask deb` builds `target/deb/ryface_<version>_<arch>.deb`
(also attached to each CI run). Anything else:

```sh
cargo build --release
sudo cargo xtask install --prefix /usr     # or --destdir for packaging; never edits PAM
```

Rust 1.91 or newer is needed to build. Runtime needs only libc, libpam, D-Bus and polkit.

## Set up

```sh
ryface devices                    # cameras found; the IR one is used
ryface enroll                     # follow the prompts: look straight, then turn slightly
ryface test                       # live view: face box, similarity, liveness, MATCH
sudo ryface pam enable sudo polkit-1           # sudo, run0, authentication dialogs
sudo ryface pam enable system-local-login      # lock screen and console login (Arch layout)
ryface doctor                     # checks everything, warns about Howdy leftovers
```

On Debian/Ubuntu `sudo ryface pam enable` uses `pam-auth-update`. Undo everything with
`sudo ryface pam disable --all`; removing the package does it for you.

Lock screens that only call PAM when you press Enter (Noctalia, swaylock) need an empty
Enter to start the camera; Noctalia: `allow_empty_password = true`.

## Commands

| Command | Purpose |
|---|---|
| `ryface setup` | guided first run |
| `ryface enroll [--label L] [--user U]` | add a face model (pose-guided, liveness checked) |
| `ryface test [--once] [--render kitty\|sixel\|blocks]` | live camera with match and liveness |
| `ryface list` / `remove <id>` / `clear` | manage face models |
| `ryface devices` / `preview` | cameras and a raw camera view |
| `ryface status` / `doctor` | daemon state / installation check |
| `ryface config show\|get\|set\|edit\|validate` | configuration |
| `ryface pam status\|enable\|disable` | PAM integration |

`--json` everywhere (NDJSON for streams); exit codes: 0 ok, 1 no match, 2 usage,
3 spoof, 4 unavailable, 5 daemon unreachable, 6 permission denied, 7 locked out,
10 internal, 11 not implemented.

## Configuration

Built-in defaults, overridden by `/usr/share/ryface/config.toml`,
`/etc/ryface/config.toml` and `/etc/ryface/config.d/*.toml`. See
[data/config.toml](data/config.toml). The daemon picks up changes within a second;
an invalid file is refused and the previous configuration stays in use.

## Specification

| Document | Content |
|---|---|
| [docs/phase0/00-context.md](docs/phase0/00-context.md) | Why: what breaks today with Howdy, goals, non-goals, target hardware |
| [docs/phase0/01-research.md](docs/phase0/01-research.md) | Howdy 3.0, Windows Hello, fprintd, polkit, Rust ecosystem, models and licenses, passkeys |
| [docs/phase0/02-architecture.md](docs/phase0/02-architecture.md) | Components, pipeline, D-Bus API, storage, PAM module, CLI contract for GUIs, CPU-only compute |
| [docs/phase0/03-integrations.md](docs/phase0/03-integrations.md) | Every login point and how ryface plugs into it, safe PAM management |
| [docs/phase0/04-security.md](docs/phase0/04-security.md) | Threat model, liveness, lockout, TPM, privacy |
| [docs/phase0/05-decisions.md](docs/phase0/05-decisions.md) | Decision register: options, recommendation, status |
| [docs/phase0/06-roadmap.md](docs/phase0/06-roadmap.md) | Phase 1 milestones and acceptance criteria, later phases |
| [docs/phase0/07-portability.md](docs/phase0/07-portability.md) | Standards and portability: every distro, no strange system changes |

## License

MIT OR Apache-2.0. Embedded models: YuNet (MIT) and SFace (Apache-2.0), see
[models/MODELS.md](models/MODELS.md).
