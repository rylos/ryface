# ryface — Phase 0: integrations

## 1. Principles

1. **Password fallback always remains.** ryface is `sufficient`, never `required`, and
   always sits *above* the existing stack, never replacing it.
2. **Unavailable is instant.** No camera, no enrolment, remote session, lid closed → the
   module steps aside in microseconds.
3. **Native > PAM where the app supports it.** Apps that run their own parallel auth (hyprlock,
   GDM, KDE lock screen with fprintd) get face unlock through D-Bus without a serial PAM wait.
4. **Secrets rule.** Face proves presence, it is not a secret. Where the login decrypts
   something with the password (ecryptfs, KWallet/gnome-keyring first unlock, LUKS),
   ryface only *unlocks an already-unlocked session* unless TPM secret release is enabled
   (D-SECRET).

## 2. Matrix

| Surface | Mechanism | Phase | Notes |
|---|---|---|---|
| `sudo` | PAM `sudo` | 1 | most used; `prompt=never` so no faillock hits |
| `su`, `su-l`, `runuser` | PAM | 1 | `su` only for the target user's own face (root has no face unless enrolled) |
| `run0` (systemd) | polkit | 1 | covered by the polkit row |
| polkit dialogs (KDE, GNOME, Hyprland agents, rbw system unlock, Bitwarden/1Password "biometric" unlock, Timeshift…) | PAM `polkit-1` inside `polkit-agent-helper@.service` | 1 | works without sandbox drop-ins because the camera lives in ryfaced; on pc-work insert *above* the existing `pam_fprintd` line |
| Noctalia lock screen | PAM service `login` → `system-local-login` | 1 | today needs `allow_empty_password = true`; phase 2 native D-Bus client so the face starts on lock without Enter |
| hyprlock | PAM + `fingerprint:enabled` (fprintd D-Bus) | 1 / 2 | phase 2: fprintd-compatible shim makes it parallel with no patch |
| SDDM | PAM `sddm` | 1 | serial: SDDM shows password field, face runs first for `timeout`; respects secrets rule (KWallet via pam_kwallet needs the password at first login) |
| Plasma Login Manager | PAM | 1 | same as SDDM (pc-casa migration note) |
| GDM | PAM `gdm-password` / parallel stacks | 1 / 2 | GDM already runs parallel stacks for fingerprint; fprintd shim gives native face |
| greetd (tuigreet, noctalia-greeter, regreet) | PAM `greetd` | 1 | greetd + tuigreet already proven with Howdy on pc-casa |
| KDE screen locker | PAM `kde` + fprintd | 1 / 2 | |
| GNOME Shell lock | PAM + fprintd | 2 | via shim |
| swaylock / gtklock | PAM | 1 | serial; swaylock-effects etc. |
| TTY `login` | PAM `login` | 1 | |
| vlock | PAM `vlock` | 1 | |
| SSH, RDP, VNC (`sshd`, `system-remote-login`, `tigervnc`) | — | never | refused by design (04-security) |
| KWallet / gnome-keyring unlock | TPM-sealed secret released on match | 2 | opt-in (D-SECRET) |
| rbw (Bitwarden CLI, system unlock) | polkit action `net.rbw.unlock` → PAM `polkit-1` | **1, required** | works today with Howdy on pc-casa (wiki "howdy con polkit"); must keep working with ryface, without the `polkit-agent-helper@` drop-in. Acceptance test in M4 |
| Bitwarden desktop / 1Password "biometric" unlock | polkit | 1 | same path as rbw |
| ecryptfs/LUKS/systemd-homed home | password only at first login; face for lock screen | 1 | built-in `unlock-only` policy (active session check via (e)logind or utmp) replaces the nb-marco `sp5-home-mounted` pam_exec script |
| Browser / app passkeys | user-verification gesture for credentialsd | 3 | D-PASSKEY |
| Presence: lock on leave, wake on approach | ryfaced presence mode → `loginctl lock-session` / idle inhibitor | 2 | opt-in, low frame-rate, IR emitter off when possible |

## 3. Safe PAM management (`ryface pam`)

Lockout protection is the most important property of the installer.

0. **Installing the package never touches PAM** (07-portability P2). Face login is enabled
   explicitly by the admin.
1. Use the distribution's own tool when there is one: `pam-auth-update` profile (Debian/Ubuntu),
   `authselect` feature (Fedora/RHEL), `pam-config` (openSUSE), NixOS module. Only on
   distributions without a tool (Arch, Alpine, Void, Gentoo…) does `ryface pam enable` edit
   files, and only on explicit request. Details in 07-portability § 2.
2. Edits are **marker-delimited** (`# BEGIN ryface` / `# END ryface`), one line, inserted
   above the first `auth` line of the chosen file (or above `pam_fprintd` when present, with a
   choice of order).
3. Before committing: backup to `/var/lib/ryface/pam-backup/<file>.<timestamp>`, validate the
   module path, then run the stack with a test conversation (built-in, no `pamtester`
   dependency) as the invoking user, with face covered: the password must still work.
4. Prefer *service-specific* files (`sudo`, `polkit-1`) over shared ones, so
   `system-local-login`/`common-auth` is touched only if the admin picks "everywhere". Never
   create a file in `/etc/pam.d` that shadows a vendor file in `/usr/lib/pam.d` without saying
   so: if the service only exists in `/usr/lib/pam.d`, `ryface pam` explains the options and
   lets the admin choose.
5. `ryface pam disable --all` restores every file; an uninstall hook does the same.
6. `ryface doctor` warns about known traps: `pam_faillock` deny count, `allow_empty_password`
   still needed or not, polkit drop-ins left from Howdy, Howdy still in the stack.
