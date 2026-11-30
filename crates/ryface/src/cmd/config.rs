//! `ryface config`

use crate::cli::ConfigAction;
use crate::{Failure, Output};
use ryface_core::config::{Config, Sources};
use ryface_proto::ExitCode;

pub fn run(out: &Output, action: ConfigAction) -> Result<(), Failure> {
    let sources = Sources::default();
    match action {
        ConfigAction::Show => {
            let cfg = super::load_config()?;
            if out.json {
                out.json_doc(&serde_json::json!({"v": 1, "kind": "config", "files": sources.files(), "config": cfg}));
            } else {
                for f in sources.files() {
                    println!("# from {}", f.display());
                }
                print!(
                    "{}",
                    toml::to_string_pretty(&cfg)
                        .map_err(|e| Failure::new(ExitCode::Internal, e.to_string()))?
                );
            }
            Ok(())
        }
        ConfigAction::Validate => {
            Config::load(&sources).map_err(|e| Failure::new(ExitCode::Usage, e.to_string()))?;
            if out.json {
                out.json_doc(
                    &serde_json::json!({"v": 1, "kind": "config_valid", "files": sources.files()}),
                );
            } else if !out.quiet {
                println!(
                    "configuration valid ({} file(s) besides the built-in defaults)",
                    sources.files().len()
                );
            }
            Ok(())
        }
        ConfigAction::Get { key } => {
            let cfg = super::load_config()?;
            let v = serde_json::to_value(&cfg)
                .map_err(|e| Failure::new(ExitCode::Internal, e.to_string()))?;
            let found = key
                .split('.')
                .try_fold(&v, |acc, k| acc.get(k))
                .ok_or_else(|| Failure::new(ExitCode::Usage, format!("unknown key {key}")))?;
            if out.json {
                out.json_doc(&serde_json::json!({"v": 1, "kind": "config_value", "key": key, "value": found}));
            } else {
                match found {
                    serde_json::Value::String(s) => println!("{s}"),
                    other => println!("{other}"),
                }
            }
            Ok(())
        }
        ConfigAction::Set { .. } | ConfigAction::Edit => Err(Failure::new(
            ExitCode::NotImplemented,
            "`config set` and `config edit` arrive with the daemon (M3); edit /etc/ryface/config.toml and run `ryface config validate`",
        )),
    }
}
