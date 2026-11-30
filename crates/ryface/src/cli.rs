//! Command-line definition. This is a public contract (decision D-GUI): commands,
//! options and `--json` output may grow, but are not renamed within a major version.

use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

/// Face authentication for Linux.
#[derive(Debug, Parser)]
#[command(name = "ryface", version, about, long_about = None, propagate_version = true)]
pub struct Cli {
    #[command(flatten)]
    pub global: GlobalArgs,
    #[command(subcommand)]
    pub command: Command,
}

/// Options accepted by every command.
#[derive(Debug, Args)]
pub struct GlobalArgs {
    /// Machine-readable output: one JSON document, or NDJSON for streaming commands.
    #[arg(long, global = true)]
    pub json: bool,
    /// When to use colours (also honours NO_COLOR).
    #[arg(long, global = true, value_enum, default_value_t = ColorChoice::Auto)]
    pub color: ColorChoice,
    /// Only print errors.
    #[arg(long, short, global = true, conflicts_with = "verbose")]
    pub quiet: bool,
    /// More detail; repeat for more.
    #[arg(long, short, global = true, action = clap::ArgAction::Count)]
    pub verbose: u8,
    /// Never prompt; fail instead of asking (implied when stdin is not a terminal).
    #[arg(long, global = true)]
    pub non_interactive: bool,
    /// Answer yes to confirmations.
    #[arg(long, short = 'y', global = true)]
    pub yes: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ColorChoice {
    Auto,
    Always,
    Never,
}

/// How live camera images are drawn in the terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Render {
    Auto,
    Kitty,
    Sixel,
    Blocks,
}

#[derive(Debug, Args)]
pub struct UserArg {
    /// User to act on (default: the calling user; other users need root).
    #[arg(long, short)]
    pub user: Option<String>,
}

#[derive(Debug, Args)]
pub struct DeviceArg {
    /// Camera to use: "auto", a path such as /dev/video2, or "by-id:<name>".
    #[arg(long, short)]
    pub device: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Interactive first run: camera, emitter, first enrolment, PAM integration.
    Setup,
    /// Enrol a face for a user.
    Enroll {
        #[command(flatten)]
        user: UserArg,
        /// Label for this face model (e.g. "glasses").
        #[arg(long, short)]
        label: Option<String>,
        /// Measure distance, focus and light again before enrolling (it runs by itself the
        /// first time and when the camera changes).
        #[arg(long)]
        calibrate: bool,
        #[command(flatten)]
        device: DeviceArg,
        #[arg(long, value_enum, default_value_t = Render::Auto)]
        render: Render,
    },
    /// Live camera view with face box, score, threshold and MATCH/NO MATCH.
    Test {
        #[command(flatten)]
        user: UserArg,
        #[command(flatten)]
        device: DeviceArg,
        #[arg(long, value_enum, default_value_t = Render::Auto)]
        render: Render,
        /// Stop after the first decision instead of looping.
        #[arg(long)]
        once: bool,
    },
    /// Camera view only, no matching.
    Preview {
        #[command(flatten)]
        device: DeviceArg,
        #[arg(long, value_enum, default_value_t = Render::Auto)]
        render: Render,
    },
    /// List enrolled face models.
    List {
        #[command(flatten)]
        user: UserArg,
    },
    /// Remove one enrolled face model.
    Remove {
        #[command(flatten)]
        user: UserArg,
        /// Model id as shown by `ryface list`.
        id: String,
    },
    /// Remove every enrolled face model of a user.
    Clear {
        #[command(flatten)]
        user: UserArg,
    },
    /// Cameras found, IR/RGB nodes, formats, stable ids, emitter state.
    Devices,
    /// Daemon, versions, models, configured camera, lockout state.
    Status,
    /// Read or change the configuration.
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
    /// Manage PAM integration (uses the distribution's own tool when there is one).
    Pam {
        #[command(subcommand)]
        action: PamAction,
    },
    /// Check the installation and explain problems.
    Doctor,
    /// Measure genuine/impostor scores and FAR/FRR per threshold.
    Bench {
        /// Record sessions for later evaluation into this directory.
        #[arg(long)]
        collect: Option<PathBuf>,
    },
    /// Import face models enrolled with Howdy.
    ImportHowdy {
        #[command(flatten)]
        user: UserArg,
    },
    /// Print shell completions.
    Completions {
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },
    /// Write man pages into a directory.
    Man {
        /// Output directory.
        #[arg(default_value = ".")]
        dir: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
pub enum ConfigAction {
    /// Print one value.
    Get { key: String },
    /// Set one value in /etc/ryface/config.toml.
    Set { key: String, value: String },
    /// Print the effective configuration (vendor defaults + overrides).
    Show,
    /// Open the admin configuration in $EDITOR and validate it.
    Edit,
    /// Validate configuration files.
    Validate,
}

#[derive(Debug, Subcommand)]
pub enum PamAction {
    /// Show which PAM services use ryface.
    Status,
    /// Enable ryface for PAM services.
    Enable {
        /// Services such as sudo, polkit-1, system-local-login. Not needed on Debian/Ubuntu,
        /// where pam-auth-update enables ryface for every service using common-auth.
        services: Vec<String>,
    },
    /// Disable ryface for PAM services.
    Disable {
        services: Vec<String>,
        /// Disable everywhere and restore every file.
        #[arg(long, conflicts_with = "services")]
        all: bool,
    },
}
