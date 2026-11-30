# ryface

Face authentication for Linux, written in Rust. A Windows Hello–style replacement for
[Howdy](https://github.com/boltgolt/howdy): a small daemon owns the IR camera, a thin PAM
module asks it "is this the user?", and every login point (greeters, lock screens, sudo,
polkit, run0, keyrings) gets the same fast, spoof-resistant face unlock.

Goals in one line: **no Python, no dlib, no OpenCV, no system ML libraries**: one Rust
binary with the models embedded, so a distro update can never break the login again. Standard interfaces only: it works
on any Linux distribution (glibc or musl, systemd or not) without unusual system changes.

Status: **phase 1, milestone M0 done** (workspace, CLI contract, safe PAM module skeleton,
standard system files, CI). Face recognition is not implemented yet: the PAM module always
steps aside (`PAM_AUTHINFO_UNAVAIL`), so installing it cannot change how anyone logs in.
Progress: [docs/phase1/progress.md](docs/phase1/progress.md).

## Build and install

```sh
cargo build --release
cargo xtask check-deps                       # only libc, libpam, libgcc_s allowed
sudo cargo xtask install --prefix /usr       # or --destdir for packaging; never edits PAM
```

Static CLI and daemon for any distribution:
`cargo build --release --target x86_64-unknown-linux-musl -p ryface -p ryfaced`.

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
