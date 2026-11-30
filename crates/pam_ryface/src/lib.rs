//! `pam_ryface.so`: the PAM module of ryface.
//!
//! The module is deliberately thin: no camera code, no models. It decides locally
//! whether face authentication may be attempted at all (remote sessions are refused by
//! design) and otherwise asks the `ryfaced` daemon over the system bus.
//!
//! Safety properties, valid from the very first version:
//! - it never prompts for or consumes a password, so face failures never reach
//!   `pam_faillock`;
//! - whenever face authentication cannot be attempted it returns
//!   `PAM_AUTHINFO_UNAVAIL` immediately, so the rest of the stack (the password)
//!   runs as if the module were not there;
//! - a panic never crosses into the host process (sudo, a greeter, a lock screen).
//!
//! Until the daemon exists (milestone M3) every attempt ends as "daemon unreachable".
//!
//! Usage: `auth sufficient pam_ryface.so [timeout=4000] [debug]`

mod options;
mod session;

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

/// Result of the module's local decision, before any daemon call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Face authentication succeeded.
    Success,
    /// Face authentication was attempted and failed.
    Failure,
    /// Face authentication cannot be attempted.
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

/// The whole decision, independent of libpam so it can be unit-tested.
pub fn decide(_options: &Options, session: &SessionInfo) -> Outcome {
    if is_remote(session) {
        return Outcome::Unavailable(Unavailable::RemoteSession);
    }
    // M3: ask ryfaced (org.ryface.Face1.Verify) with options.timeout_ms.
    Outcome::Unavailable(Unavailable::DaemonUnreachable)
}

struct RyfaceModule;
nonstick::pam_export!(RyfaceModule);

impl<M: ModuleClient> PamModule<M> for RyfaceModule {
    fn authenticate(handle: &mut M, args: Vec<&CStr>, _flags: AuthnFlags) -> PamResult<()> {
        let result = catch_unwind(AssertUnwindSafe(|| {
            let (options, _warnings) = Options::parse(args.iter().map(|a| a.to_bytes()));
            let session = {
                let items = handle.items();
                SessionInfo {
                    remote_host: items.remote_host().ok().flatten().map(lossy),
                    tty: items.tty_name().ok().flatten().map(lossy),
                    ssh_env: std::env::var_os("SSH_CONNECTION").is_some()
                        || std::env::var_os("SSH_CLIENT").is_some(),
                }
            };
            let outcome = decide(&options, &session);
            if options.debug {
                handle.info_msg(format!("pam_ryface: {outcome:?}"));
            }
            outcome
        }));
        match result {
            Ok(outcome) => outcome.into_pam(),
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

fn lossy(s: std::ffi::OsString) -> String {
    s.to_string_lossy().into_owned()
}
