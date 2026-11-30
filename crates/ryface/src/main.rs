//! `ryface`, the command-line interface.

mod cli;
mod client;
mod cmd;
mod polkit_agent;
mod term;

use clap::{CommandFactory, Parser};
use cli::{Cli, Command};
use ryface_proto::{ExitCode, JsonError};
use std::io::Write;
use std::path::Path;

/// Output settings shared by every command.
#[derive(Debug, Clone, Copy)]
pub struct Output {
    pub json: bool,
    pub quiet: bool,
}

impl Output {
    /// Prints one JSON document on stdout.
    pub fn json_doc(&self, v: &serde_json::Value) {
        let mut o = std::io::stdout().lock();
        let _ = serde_json::to_writer(&mut o, v);
        let _ = writeln!(o);
    }

    /// Prints one NDJSON line and flushes; false when stdout is closed.
    pub fn json_line(&self, v: &serde_json::Value) -> bool {
        let mut o = std::io::stdout().lock();
        serde_json::to_writer(&mut o, v).is_ok() && writeln!(o).is_ok() && o.flush().is_ok()
    }
}

/// A command failure: exit code plus human message.
#[derive(Debug)]
pub struct Failure {
    code: ExitCode,
    message: String,
}

impl Failure {
    pub fn new(code: ExitCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

fn main() -> std::process::ExitCode {
    let cli = match Cli::try_parse() {
        Ok(c) => c,
        Err(e) => {
            let _ = e.print();
            let code = if e.use_stderr() {
                ExitCode::Usage
            } else {
                ExitCode::Ok // --help, --version
            };
            return std::process::ExitCode::from(code.code());
        }
    };
    let json = cli.global.json;
    match run(cli) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(f) => {
            report(json, &f);
            std::process::ExitCode::from(f.code.code())
        }
    }
}

fn report(json: bool, f: &Failure) {
    let mut err = std::io::stderr().lock();
    if json {
        let doc = JsonError::new(f.code, &f.message);
        let _ = serde_json::to_writer(&mut err, &doc);
        let _ = writeln!(err);
    } else {
        let _ = writeln!(err, "ryface: {}", f.message);
    }
}

fn run(cli: Cli) -> Result<(), Failure> {
    let out = Output {
        json: cli.global.json,
        quiet: cli.global.quiet,
    };
    match cli.command {
        Command::Devices => cmd::devices::run(&out),
        Command::Config { action } => cmd::config::run(&out, action),
        Command::Preview { device, render } => {
            cmd::preview::run(&out, device.device.as_deref(), render)
        }
        Command::Status => cmd::manage::status(&out),
        Command::Pam { action } => cmd::pam::run(&out, action),
        Command::Doctor => cmd::doctor::doctor(&out),
        Command::Setup => cmd::doctor::setup(&out),
        Command::ImportHowdy { .. } => Err(Failure::new(
            ExitCode::Unavailable,
            "Howdy models are dlib embeddings and cannot be converted to ryface's recognizer; \
             enrol again with `ryface enroll` (about 15 seconds)",
        )),
        Command::List { user } => cmd::manage::list(&out, &user.user),
        Command::Remove { user, id } => cmd::manage::remove(&out, &user.user, Some(&id), true),
        Command::Clear { user } => cmd::manage::remove(&out, &user.user, None, cli.global.yes),
        Command::Enroll {
            user,
            label,
            calibrate,
            ..
        } => cmd::manage::enroll(&out, &user.user, label.as_deref(), calibrate),
        Command::Test {
            user, render, once, ..
        } => cmd::test::run(&out, &user.user, render, once),
        Command::Completions { shell } => {
            let mut cmd = Cli::command();
            clap_complete::generate(shell, &mut cmd, "ryface", &mut std::io::stdout());
            Ok(())
        }
        Command::Man { dir } => write_man_pages(&dir),
        other => Err(Failure::new(
            ExitCode::NotImplemented,
            format!(
                "`{}` is not implemented yet in ryface {}",
                command_name(&other),
                env!("CARGO_PKG_VERSION")
            ),
        )),
    }
}

fn command_name(c: &Command) -> &'static str {
    match c {
        Command::Setup => "setup",
        Command::Enroll { .. } => "enroll",
        Command::Test { .. } => "test",
        Command::Preview { .. } => "preview",
        Command::List { .. } => "list",
        Command::Remove { .. } => "remove",
        Command::Clear { .. } => "clear",
        Command::Devices => "devices",
        Command::Status => "status",
        Command::Config { .. } => "config",
        Command::Pam { .. } => "pam",
        Command::Doctor => "doctor",
        Command::Bench { .. } => "bench",
        Command::ImportHowdy { .. } => "import-howdy",
        Command::Completions { .. } => "completions",
        Command::Man { .. } => "man",
    }
}

fn write_man_pages(dir: &Path) -> Result<(), Failure> {
    let io =
        |e: std::io::Error| Failure::new(ExitCode::Internal, format!("{}: {e}", dir.display()));
    std::fs::create_dir_all(dir).map_err(io)?;
    let cmd = Cli::command();
    clap_mangen::generate_to(cmd, dir).map_err(io)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn unimplemented_commands_use_stable_code() {
        let cli = Cli::try_parse_from(["ryface", "--json", "bench"]).expect("parse");
        let f = run(cli).expect_err("not implemented");
        assert_eq!(f.code, ExitCode::NotImplemented);
    }
}
