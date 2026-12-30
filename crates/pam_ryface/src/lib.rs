//! `pam_ryface.so`: the PAM module of ryface.
//!
//! The module is deliberately thin: no camera code, no models. It refuses remote sessions
//! by design and otherwise asks the `ryfaced` daemon over the system bus. The daemon owns
//! the camera, so the module also works inside the sandboxed polkit agent helper.
//!
//! Safety properties:
//! - it never prompts for or consumes a password, so face failures never reach
//!   `pam_faillock`;
//! - whenever face authentication cannot be attempted it returns `PAM_AUTHINFO_UNAVAIL`
//!   at once, so the rest of the stack (the password) runs as if the module were absent;
//! - only an answer from the real daemon (root or the `ryface` user) is trusted;
//! - a panic never crosses into the host process (sudo, a greeter, a lock screen).
//!
//! Usage: `auth sufficient pam_ryface.so [timeout=4000] [quiet] [debug]`

mod daemon;
mod options;
mod session;

pub use daemon::Answer;
pub use options::{Options, ParseWarning};
pub use session::{SessionInfo, is_remote};

use nonstick::items::Items;
use nonstick::{
    AuthnFlags, BaseFlags, ConversationAdapter, CredAction, ErrorCode, ModuleClient, PamModule,
    Result as PamResult,
};
use ryface_proto::Unavailable;
use std::ffi::CStr;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Result of the module's decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Success,
    Failure,
    Unavailable(Unavailable),
}

impl Outcome {
    fn into_pam(self) -> PamResult<()> {
        match self {
            Outcome::Success => Ok(()),
            Outcome::Failure => Err(ErrorCode::AuthenticationError),
            Outcome::Unavailable(_) => Err(ErrorCode::AuthInfoUnavailable),
        }
    }
}

/// Local checks done before calling the daemon.
pub fn precheck(session: &SessionInfo, user: Option<&str>) -> Option<Outcome> {
    if is_remote(session) {
        return Some(Outcome::Unavailable(Unavailable::RemoteSession));
    }
    if user.is_none_or(str::is_empty) {
        return Some(Outcome::Unavailable(Unavailable::NotEnrolled));
    }
    None
}

pub fn outcome(a: &Answer) -> Outcome {
    match a {
        Answer::Match => Outcome::Success,
        Answer::NoMatch | Answer::Inattentive(_) | Answer::Spoof => Outcome::Failure,
        Answer::Unavailable(u) => Outcome::Unavailable(*u),
    }
}

struct RyfaceModule;
nonstick::pam_export!(RyfaceModule);

fn lossy(s: std::ffi::OsString) -> String {
    s.to_string_lossy().into_owned()
}

impl<M: ModuleClient> PamModule<M> for RyfaceModule {
    fn authenticate(handle: &mut M, args: Vec<&CStr>, _flags: AuthnFlags) -> PamResult<()> {
        let result = catch_unwind(AssertUnwindSafe(|| {
            let (options, _warnings) = Options::parse(args.iter().map(|a| a.to_bytes()));
            let (session, user, service) = {
                let items = handle.items();
                (
                    SessionInfo {
                        remote_host: items.remote_host().ok().flatten().map(lossy),
                        tty: items.tty_name().ok().flatten().map(lossy),
                        ssh_env: std::env::var_os("SSH_CONNECTION").is_some()
                            || std::env::var_os("SSH_CLIENT").is_some(),
                    },
                    items.user().ok().flatten().map(lossy),
                    items
                        .service()
                        .ok()
                        .flatten()
                        .map(lossy)
                        .unwrap_or_default(),
                )
            };
            if let Some(o) = precheck(&session, user.as_deref()) {
                if options.debug {
                    handle.info_msg(format!("pam_ryface: {o:?}"));
                }
                return o;
            }
            let user = user.unwrap_or_default();
            let Some(conn) = daemon::connect(options.timeout_ms) else {
                return Outcome::Unavailable(Unavailable::DaemonUnreachable);
            };
            if !daemon::enrolled(&conn, &user) {
                return Outcome::Unavailable(Unavailable::NotEnrolled);
            }
            if !options.quiet {
                handle.info_msg("Looking for your face…");
            }
            let answer = daemon::verify(&conn, &user, &service, options.timeout_ms);
            if options.debug {
                handle.info_msg(format!("pam_ryface: {answer:?}"));
            }
            if !options.quiet {
                match answer {
                    Answer::NoMatch => handle.info_msg("Face not recognised"),
                    Answer::Inattentive("eyes_closed") => {
                        handle.info_msg("Open your eyes and look at the camera")
                    }
                    Answer::Inattentive(_) => handle.info_msg("Look at the screen to unlock"),
                    Answer::Spoof => handle.info_msg("Face rejected by the liveness check"),
                    _ => {}
                }
            }
            outcome(&answer)
        }));
        match result {
            Ok(o) => o.into_pam(),
            // Never take the host process down; step aside instead.
            Err(_) => Err(ErrorCode::AuthInfoUnavailable),
        }
    }

    fn set_credentials(
        _handle: &mut M,
        _args: Vec<&CStr>,
        _action: CredAction,
        _flags: BaseFlags,
    ) -> PamResult<()> {
        // ryface establishes no credentials.
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_and_missing_user_step_aside() {
        let remote = SessionInfo {
            ssh_env: true,
            ..Default::default()
        };
        assert_eq!(
            precheck(&remote, Some("marco")),
            Some(Outcome::Unavailable(Unavailable::RemoteSession))
        );
        assert_eq!(
            precheck(&SessionInfo::default(), None),
            Some(Outcome::Unavailable(Unavailable::NotEnrolled))
        );
        assert_eq!(precheck(&SessionInfo::default(), Some("marco")), None);
    }

    #[test]
    fn answers_map_to_pam() {
        assert_eq!(outcome(&Answer::Match).into_pam(), Ok(()));
        for reason in ["eyes_closed", "looking_away", "head_turned"] {
            assert_eq!(
                outcome(&Answer::Inattentive(reason)).into_pam(),
                Err(ErrorCode::AuthenticationError)
            );
        }
        assert_eq!(
            outcome(&Answer::Spoof).into_pam(),
            Err(ErrorCode::AuthenticationError)
        );
        assert_eq!(
            outcome(&Answer::Unavailable(Unavailable::LockedOut)).into_pam(),
            Err(ErrorCode::AuthInfoUnavailable)
        );
    }
}
