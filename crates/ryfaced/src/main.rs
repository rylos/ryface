//! `ryfaced`, the ryface daemon.
//!
//! Milestone M3 implements the `org.ryface.Face1` D-Bus service, the camera session
//! manager, the template store and self-sandboxing (Landlock, seccomp, no-new-privs),
//! see `docs/phase0/02-architecture.md` § 6 and `docs/phase0/07-portability.md`.

use std::process::ExitCode;

fn main() -> ExitCode {
    let arg = std::env::args().nth(1);
    match arg.as_deref() {
        Some("--version" | "-V") => {
            println!("ryfaced {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!(
                "ryfaced {}: the daemon is not implemented yet (milestone M3); \
                 refusing to claim {}",
                env!("CARGO_PKG_VERSION"),
                ryface_proto::BUS_NAME
            );
            ExitCode::from(ryface_proto::ExitCode::NotImplemented.code())
        }
    }
}
