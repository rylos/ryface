//! `ryface`, the command-line interface.

mod cli;

use clap::{CommandFactory, Parser};
use cli::{Cli, Command};
use ryface_proto::{ExitCode, JsonError};
use std::io::Write;
use std::path::Path;

/// A command failure: exit code plus human message.
#[derive(Debug)]
struct Failure {
    code: ExitCode,
    message: String,
}

impl Failure {
    fn new(code: ExitCode, message: impl Into<String>) -> Self {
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
    match cli.command {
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
        let cli = Cli::try_parse_from(["ryface", "--json", "test", "--once"]).expect("parse");
        let f = run(cli).expect_err("not implemented");
        assert_eq!(f.code, ExitCode::NotImplemented);
    }
}
