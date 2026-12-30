<h1 align="center">ryface</h1>

<h3 align="center">Windows Hello–style face login for Linux, in pure Rust.</h3>

<p align="center">
A fast replacement, with IR liveness, for <a href="https://github.com/boltgolt/howdy">Howdy</a>:
sudo, polkit, run0, lock screens, greeters and the console unlock with your face.<br>
Deep neural networks, <b>CPU only: no GPU, no CUDA, no drivers</b>. Unlocks in under a second.<br>
No Python, no dlib, no OpenCV. One daemon, one PAM module.
</p>

<p align="center">
  <a href="https://github.com/rylos/ryface/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/rylos/ryface?label=release"></a>
  <a href="https://aur.archlinux.org/packages/ryface"><img alt="AUR" src="https://img.shields.io/aur/version/ryface?label=AUR"></a>
  <a href="https://github.com/rylos/ryface/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/rylos/ryface/actions/workflows/ci.yml/badge.svg"></a>
  <a href="#license"><img alt="License: MIT OR Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue"></a>
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2024-orange">
  <img alt="CPU only, no GPU" src="https://img.shields.io/badge/CPU%20only-no%20GPU-success">
  <img alt="Linux" src="https://img.shields.io/badge/Linux-any%20distro-333">
</p>

<p align="center">
  <a href="#install"><b>Install</b></a> ·
  <a href="#why-ryface"><b>Why</b></a> ·
  <a href="#neural-face-recognition"><b>Neural recognition</b></a> ·
  <a href="#coming-from-howdy"><b>From Howdy</b></a> ·
  <a href="#how-it-works"><b>How it works</b></a> ·
  <a href="#security"><b>Security</b></a> ·
  <a href="docs/"><b>Docs</b></a>
</p>

Look at the IR camera, and `sudo`, the polkit dialog or the lock screen opens in well
under a second. When it does not recognise you, your password works as always.

ryface runs daily on the maintainer's machines, where it has replaced Howdy for sudo,
polkit, the lock screen and the display manager.

> [!IMPORTANT]
> Face login is a convenience, like a fingerprint reader, not a stronger password. The
> liveness check is designed to refuse photos and screens, but it has not yet been through
> a systematic attack test: see [Security](#security).

## Fast, on the CPU alone

No GPU, no CUDA, no vendor drivers, no ML runtime to install: the neural networks run on
the processor, through a pure-Rust inference engine. It works the same on a laptop with
integrated graphics, a desktop with any graphics card, or a machine with none.

| | |
|---|---|
| **Unlock** | **0.26–1.0 s** from camera on to decision, liveness check included |
| **Face detection** | **17 ms** per frame (YuNet), CPU |
| **Face embedding** | **41 ms** per frame (SFace), CPU |
| **Camera start** | first frame in **~320 ms**, then a steady 30 fps |
| **GPU** | **not used, not needed** |
| **Idle cost** | **zero**: the daemon is started on demand by D-Bus and exits after 30 s idle (`daemon.idle_timeout`) |
| **Dependencies at run time** | libc, libgcc, libpam, D-Bus, polkit. Nothing else |

Where the time goes in a typical unlock: the camera needs about a third of a second to wake
up and deliver its first frame; then each frame is detected, aligned and embedded in under
60 ms, and a decision needs a few matching frames, each checked for IR liveness with the
emitter on and off. Most of the wait is the camera, not the computation.

<sub>Measured on an AMD Ryzen 7 1800X (2017) with a 480×360 IR camera at 30 fps, release
build. While running, the daemon uses about 85 MB of its own memory, mostly the two neural
networks.</sub>

## Neural face recognition

ryface recognises faces the way modern phones and Windows Hello do: with deep
convolutional neural networks trained for faces, not with hand-written rules. Every
camera frame goes through four steps, all on the CPU, inside the daemon:

1. **Find the face.** [YuNet](https://link.springer.com/article/10.1007/s11633-023-1423-y),
   a tiny neural detector built for millisecond speed, finds every face in the frame and
   five landmarks on each: eyes, nose tip, mouth corners. It needs no frontal pose or even
   lighting, and it ignores faces in the background.
2. **Straighten it.** The five landmarks are mapped onto a reference face with a
   similarity transform (rotation, scale, shift), so a tilted or off-centre head becomes
   the same upright 112×112 crop every time.
3. **Turn it into numbers.** [SFace](https://arxiv.org/abs/2205.12010), a MobileFaceNet
   network trained with the *Sigmoid-Constrained Hypersphere Loss*, turns the crop into a
   **128-number face embedding**: a point on a sphere where pictures of the same person land
   close together and different people land far apart, whatever the expression, glasses or
   stubble. Its reference accuracy in the OpenCV Zoo evaluation is **99.40 %**.
4. **Compare and decide.** The embedding is compared with your enrolled ones by cosine
   similarity. A login needs at least two matching frames and a passed IR liveness check,
   so one lucky frame is never enough.

What this brings in practice:

- **Robust.** Glasses, a beard, a new haircut, a different angle or dim light do not stop
  it: the network learned what stays the same in a face. The pose-guided enrolment adds
  views from slightly left, right, up and down.
- **Works on IR.** Trained on ordinary photos, the embeddings still separate people well in
  infrared. Measured on the maintainer's IR camera: **0.88–0.95** similarity for the
  enrolled user, against a default threshold of 0.50.
- **Fast without a GPU.** 17 ms to detect, 41 ms to embed, on a 2017 desktop CPU. No CUDA,
  no driver, no GPU memory.
- **Built in, verified, private.** Both networks (about 39 MB) are compiled into the daemon,
  checked by SHA-256 at build time and run by [tract](https://github.com/sonos/tract), a
  pure-Rust inference engine. Nothing is downloaded at install or run time, and no picture
  or embedding ever leaves the machine.
- **Permissive licenses.** YuNet is MIT and SFace is Apache-2.0, so ryface stays usable by
  anyone, companies included. Models with non-commercial licenses (InsightFace and others)
  were left out on purpose.

## Why ryface

- **Neural recognition.** Deep networks find, align and identify your face, robust to
  glasses, beard, angle and dim light, in tens of milliseconds on the CPU
  ([details](#neural-face-recognition)).
- **Nothing to break.** No Python, dlib, OpenCV, CUDA or ML system libraries. The neural
  networks are embedded in the daemon and pinned by SHA-256, and inference is pure Rust
  ([tract](https://github.com/sonos/tract)). A distribution update can no longer break
  your login, which is what happens to Howdy when `python-dlib` or its dependencies change.
- **Built to refuse photos.** Like Windows Hello, ryface needs an IR camera and checks that
  the face is real. It compares frames with the IR emitter on and off: a real face shows 3-D
  relief (the nose sends back far more IR than the cheeks), a print is flat, and screens
  give off no IR at all. Liveness cannot be switched off for logins
  ([what has been tested](#security)).
- **Every login point.** sudo, run0, polkit dialogs (including [rbw-enhanced](https://github.com/rylos/rbw) and other password
  managers that unlock through polkit), lock screens, display managers and the console.
  The camera lives in the daemon, so it works even inside polkit's sandboxed helper:
  no `PrivateDevices=no` drop-in, no system hacks.
- **Safe with PAM.** Installing never edits PAM. `ryface pam enable` adds one marked line,
  keeps a backup, uses `pam-auth-update` on Debian and Ubuntu, and `pam disable --all` (or
  uninstalling) removes it. A failed face check never counts against `pam_faillock`, and
  SSH sessions are refused by design.
- **Sets itself up.** The first enrolment measures your camera, distance and light and sets
  the quality limits for you. You turn your head slightly during enrolment, so the model
  recognises you from more than one angle.
- **Locked down.** The daemon runs as its own system user, sandboxes itself with Landlock
  and seccomp (with or without systemd), and stores face models encrypted
  (ChaCha20-Poly1305), one file per user. Pictures never leave the machine.
- **Any distro.** Only standard interfaces: V4L2, PAM, D-Bus, polkit, logind or elogind.
  CI builds, installs and toggles PAM on Arch, Debian, Ubuntu, Fedora, openSUSE, Alpine
  (musl) and Void.
- **A real CLI to build on.** Every command takes `--json` and returns stable exit codes,
  and the D-Bus API is documented. Anyone can build a GUI on top.

## Coming from Howdy

| | Howdy | ryface |
|---|---|---|
| Language and stack | Python, dlib, OpenCV, optional CUDA | Rust, models embedded, CPU only |
| Face detection | dlib HOG by default (hand-made features), CNN only with CUDA to be fast | YuNet neural network, 17 ms on the CPU |
| Face recognition | dlib ResNet, 128-d (2017) | SFace MobileFaceNet, 128-d, landmark-aligned |
| Breaks after system updates | often (`python-dlib`, OpenCV, Python versions) | no system ML libraries to break |
| Photo or phone screen | depends on setup | IR liveness check, always on for logins |
| polkit sandbox (`polkit-agent-helper@`) | needs a systemd drop-in | works unchanged |
| PAM changes | by hand | `ryface pam enable` / `disable`, with backup |
| Camera choice | set by hand | IR camera found automatically |
| Thresholds | by hand | measured at first enrolment, can be changed |
| Machine-readable output | no | `--json` and stable exit codes |

To switch, install ryface, enrol, run `sudo ryface pam enable …` (the ryface line goes
above Howdy's), and check with `ryface doctor`. It points out the Howdy lines and the
polkit drop-in you can remove once you are happy. Howdy's dlib models cannot be imported:
enrolling again takes about 20 seconds.

## Install

**Arch Linux**, from the AUR: [`ryface`](https://aur.archlinux.org/packages/ryface) (release)
or [`ryface-git`](https://aur.archlinux.org/packages/ryface-git) (development version):

```sh
yay -S ryface            # or paru -S ryface, or git clone + makepkg -si
```

**Debian 13 and Ubuntu**, amd64: each [release](https://github.com/rylos/ryface/releases/latest)
has the `.deb`, built by GitHub Actions, with its `SHA256SUMS`:

```sh
curl -fLO https://github.com/rylos/ryface/releases/latest/download/ryface_<version>-1_amd64.deb
sudo apt install ./ryface_<version>-1_amd64.deb
```

**Any other distribution**, from source (Rust 1.91 or newer):

```sh
cargo build --release
sudo cargo xtask install --prefix /usr     # or --destdir for packaging
```

No package or install step ever edits PAM: that happens only when you run
`ryface pam enable`, and removing the package takes ryface out of PAM again.

## Set up

```sh
ryface devices                    # the cameras found; the IR one is used
ryface enroll                     # sit as usual, look at the camera, then turn slightly
ryface test                       # live view: face box, similarity, liveness, MATCH
sudo ryface pam enable sudo polkit-1           # sudo, run0, authentication dialogs
sudo ryface pam enable system-local-login      # lock screen and console login (Arch layout)
ryface doctor                     # checks everything, points out Howdy leftovers
```

`ryface setup` walks through the same steps interactively. Lock screens that only call PAM
once you press Enter (Noctalia, swaylock) need an empty Enter to start the camera; in
Noctalia set `allow_empty_password = true`.

### Which camera

With `device = "auto"` (the default) the daemon picks the first physical camera that only
offers greyscale formats. That is how IR cameras show up: colour webcams offer YUYV or MJPG,
and virtual cameras (v4l2loopback) are skipped. `ryface devices` shows what was found and
which one is used. To pin a camera:

```sh
sudo ryface config set camera.device by-path:pci-0000:02:00.0-usb-0:13.2:1.2-video-index0
```

Use a `by-path:` name when two identical cameras share the same serial number. `by-id:`
names and `/dev/videoN` paths work too.

Cameras known to work:

| Camera | IR format | Notes |
|---|---|---|
| Quanta "HD Camera" (USB) | GREY 480×360 | works as is |
| Microdia `0c45:6a15` (Dell Precision 5570) | GREY 640×360 | emitter command built in, reported by a user |
| OmniVision OV7251 (Surface Pro 5, IPU3) | 10-bit packed | set up by ryface, no `media-ctl` script |

Does yours work? [Open an issue](https://github.com/rylos/ryface/issues) with the output of
`ryface devices` and `ryface doctor`, and it can be added.

### IR emitter does not light up

Many Windows Hello cameras turn their IR emitter on only after a vendor command (a UVC
extension-unit control). Check with a phone camera while `ryface test` runs: phones see
IR, so the LEDs next to the lens should flash. If they stay dark, `ryface test` shows an
**IR response** near 1.0 and enrolment stops with "the IR emitter does not light the face".
For the cameras it knows, ryface sends the right command by itself, and `ryface doctor` shows
it. For any other, put the command in `/etc/ryface/config.toml` and ryface sends it each time
it opens the camera:

```toml
[camera]
emitter_controls = [ { unit = 14, selector = 6, control = [1, 3, 3, 0, 0, 0, 0, 0, 0] } ]
```

The values depend on the camera. They are the same `unit`, `selector` and `control` that
[linux-enable-ir-emitter](https://github.com/EmixamPP/linux-enable-ir-emitter) finds, and
`linux-enable-ir-emitter --grey-devices` lists the controls a camera offers with their
valid ranges. `camera.emitter = "none"` disables sending them. If you find
values that work, please [report them](https://github.com/rylos/ryface/issues): the next
release can include them for everyone with that camera.

### No IR camera

Without an IR camera ryface does not unlock anything: `ryface status` and `ryface doctor`
say so. The `fallback_rgb = true` setting lets a colour webcam be used for `ryface test` and
`ryface preview`, but the liveness check needs the IR emitter, so logins with a colour
webcam always fail.

### More faces, more users

- **Each user enrols themselves** with `ryface enroll`, confirming with their own password
  (polkit). Root can enrol anyone: `sudo ryface enroll -u alice`.
- **Each user is matched only against their own models**, stored encrypted in their own
  file. Your face does not unlock anyone else's account.
- **Several models per user**, for example with and without glasses:
  `ryface enroll --label glasses`. `ryface list` shows them, `ryface remove <id>` deletes
  one, `ryface clear` deletes them all.

### Password managers

Password managers that unlock through polkit open by face once `polkit-1` is enabled.
[rbw-enhanced](https://github.com/rylos/rbw), a Bitwarden client for the terminal, unlocks
the vault and opens its TUI this way:

```sh
sudo ryface pam enable polkit-1
rbw config set system_auth true   # unlock the vault through polkit
rbw config set tui_auth true      # also ask for the face to open rbw tui
```

No polkit sandbox drop-in is needed, unlike with Howdy.

## Commands

| Command | Purpose |
|---|---|
| `ryface setup` | guided first run |
| `ryface enroll [--label L] [-u USER] [--calibrate]` | add a face model (pose-guided, liveness checked) |
| `ryface test [--once] [--render kitty\|sixel\|blocks]` | live camera with match, liveness and quality |
| `ryface list` / `remove <id>` / `clear` | manage face models |
| `ryface devices` / `preview` | cameras, and a raw camera view |
| `ryface status` / `doctor` | daemon state / installation check |
| `ryface config show\|get\|set\|edit\|validate` | configuration |
| `ryface pam status\|enable\|disable` | PAM integration |

`--json` everywhere (NDJSON for streams). Exit codes: 0 ok, 1 no match, 2 usage, 3 spoof,
4 unavailable, 5 daemon unreachable, 6 permission denied, 7 locked out, 10 internal,
11 not implemented.

**Stable since 1.0.** Commands, `--json` output, exit codes, configuration keys and the
`org.ryface.Face1` D-Bus API only change in incompatible ways with a new major version. The
Rust crates are internal and carry no such promise.

## Configuration

Most people never touch it. Layers, each overriding the previous one: built-in defaults,
`/usr/share/ryface/config.toml` (commented reference), the measurements of the first
enrolment (`/var/lib/ryface/calibration.toml`), `/etc/ryface/config.toml` and
`/etc/ryface/config.d/*.toml`. `ryface config set` writes a validated drop-in. The daemon
picks up changes within a second, and an invalid file is refused while the previous
configuration stays in use.

Advanced users can tune `auth.threshold` (similarity), `auth.attention` (`off`,
`eyes-open` or `gaze`), `[quality]` (distance, light, sharpness, head angle),
`[liveness]` and `[attention]`. Similarity and liveness can be made stricter but never
weaker than the safe minimum: such a configuration is refused. `ryface enroll --calibrate`
measures again, for example after moving the camera. See [data/config.toml](data/config.toml).

## How it works

```
 sudo / polkit / greeter / lock screen
        │  PAM
        ▼
 pam_ryface.so ──D-Bus (system bus)──▶ ryfaced  (user "ryface", Landlock + seccomp)
   thin client                           │ IR camera (V4L2, emitter on/off frames)
   trusts only the real daemon           │ YuNet: face + landmarks
                                         │ SFace: 128-d face embedding
                                         │ liveness: IR relief, lit vs unlit
                                         │ optional attention: eyes open + 3-D gaze
                                         ▼
                              encrypted models in /var/lib/ryface
```

The same split as fprintd: the PAM module never touches the camera or the models, it asks
the daemon and gets back match, no match, spoof or unavailable. Unavailable (no camera,
lid closed, remote session, lockout) falls through to the password at once.

## Security

- **What it protects against.** Someone else's face, and flat images of yours: the lit/unlit
  comparison needs the 3-D relief of a real face.
- **What has been tested.** The maths of the check, with automated tests on flat and
  face-like samples, and daily use with real faces. **Not yet done:** the planned test
  with real printed photos and phone screens (at least 50 attempts each).
- **What it does not protect against.** A 3-D mask, or an identical twin. For those, and for
  anything that deserves a real secret, use the password.
- **Limits built in.** Five failed attempts lock face login for five minutes, remote sessions
  are refused, and similarity and liveness cannot be set below the safe minimum.

The full threat model is in [04-security](docs/phase0/04-security.md). `liveness = "strict"`
in `[auth]` asks for more evidence before unlocking (including open eyes), and
`attention = "gaze"` additionally requires head orientation and 3-D gaze toward the
screen. Found a way to fool it? Please
[open an issue](https://github.com/rylos/ryface/issues) asking for a private contact, without
the details.

## Documentation

| Document | Content |
|---|---|
| [CHANGELOG](CHANGELOG.md) | What changed in each release |
| [00-context](docs/phase0/00-context.md) | What breaks with Howdy today, goals, non-goals, target hardware |
| [01-research](docs/phase0/01-research.md) | Howdy 3.0, Windows Hello, fprintd, polkit, Rust ecosystem, models and licenses |
| [02-architecture](docs/phase0/02-architecture.md) | Components, pipeline, D-Bus API, storage, PAM module, CLI contract |
| [03-integrations](docs/phase0/03-integrations.md) | Every login point and how ryface plugs into it |
| [04-security](docs/phase0/04-security.md) | Threat model, liveness, lockout, privacy |
| [05-decisions](docs/phase0/05-decisions.md) | Decision register |
| [06-roadmap](docs/phase0/06-roadmap.md) | Milestones and acceptance criteria |
| [07-portability](docs/phase0/07-portability.md) | Standards and portability |
| [progress](docs/phase1/progress.md) | Implementation log and measurements |

## License

**MIT OR Apache-2.0**, at your option. Embedded models: YuNet (MIT) and SFace (Apache-2.0)
from the OpenCV Zoo, MediaPipe Iris Landmark (Apache-2.0), and Intel Open Model Zoo
`gaze-estimation-adas-0002` (Apache-2.0); see [models/MODELS.md](models/MODELS.md).

<sub>ryface is an independent project, not affiliated with Howdy, Microsoft or Windows Hello.
Windows Hello is a trademark of Microsoft Corporation, named here only for comparison.</sub>

<p align="center"><sub>Made in Italy 🇮🇹</sub></p>
