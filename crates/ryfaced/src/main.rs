//! `ryfaced`, the ryface daemon: owns the camera and serves `org.ryface.Face1` on the
//! system bus. Started by D-Bus activation, exits after `daemon.idle_timeout` seconds without requests.

mod iface;
mod sandbox;
mod state;
mod system;
mod users;

use ryface_core::config::{Config, Sources};
use ryface_core::store::Store;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

const STATEDIR: &str = match option_env!("RYFACE_STATEDIR") {
    Some(d) => d,
    None => "/var/lib/ryface",
};

fn usage() -> ExitCode {
    eprintln!("usage: ryfaced [--session] [--state-dir DIR] [--no-idle-exit] | --version");
    ExitCode::from(ryface_proto::ExitCode::Usage.code())
}

fn main() -> ExitCode {
    let mut session = false;
    let mut state_dir = std::path::PathBuf::from(STATEDIR);
    let mut idle_exit = true;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--version" | "-V" => {
                println!("ryfaced {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            "--session" => {
                session = true;
                // development only: no polkit on the session bus (see system::polkit_check)
                // SAFETY: single-threaded at this point.
                unsafe { std::env::set_var("RYFACED_SESSION_BUS", "1") };
            }
            "--no-idle-exit" => idle_exit = false,
            "--state-dir" => match args.next() {
                Some(d) => state_dir = d.into(),
                None => return usage(),
            },
            _ => return usage(),
        }
    }
    let sources = Sources {
        calibration: state_dir.join("calibration.toml"),
        ..Default::default()
    };
    let cfg = match Config::load(&sources) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("ryfaced: {e}");
            return ExitCode::from(ryface_proto::ExitCode::Usage.code());
        }
    };
    // Before any thread exists (Landlock applies to the calling thread and its children).
    let sandbox = if std::env::var_os("RYFACED_NO_SANDBOX").is_some() {
        "sandbox disabled by RYFACED_NO_SANDBOX".to_string()
    } else {
        sandbox::apply(&state_dir)
    };
    let st = Arc::new(state::State::new(cfg, sources, Store::new(state_dir)));
    st.touch();
    let conn = {
        let builder = if session {
            zbus::blocking::connection::Builder::session()
        } else {
            zbus::blocking::connection::Builder::system()
        };
        builder
            .and_then(|b| b.name(ryface_proto::BUS_NAME))
            .and_then(|b| b.serve_at(ryface_proto::OBJECT_PATH, iface::Face1 { st: st.clone() }))
            .and_then(|b| b.build())
    };
    let _conn = match conn {
        Ok(c) => c,
        Err(e) => {
            eprintln!("ryfaced: cannot serve {} : {e}", ryface_proto::BUS_NAME);
            return ExitCode::from(ryface_proto::ExitCode::Internal.code());
        }
    };
    eprintln!(
        "ryfaced {} ready on the {} bus ({sandbox})",
        env!("CARGO_PKG_VERSION"),
        if session { "session" } else { "system" }
    );
    // Load the models (and pre-build the detector plan) now so the first verification
    // does not pay for it.
    let warm = st.clone();
    std::thread::spawn(move || match warm.engine() {
        Ok(engine) => warm.warm_detector(&engine),
        Err(e) => eprintln!("ryfaced: models: {e}"),
    });
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let busy = st.active_ops.load(std::sync::atomic::Ordering::SeqCst) > 0;
        let limit = Duration::from_secs(st.cfg().daemon.idle_timeout.into());
        if idle_exit && !busy && st.idle_for() >= limit {
            eprintln!("ryfaced: idle, exiting");
            return ExitCode::SUCCESS;
        }
    }
}
