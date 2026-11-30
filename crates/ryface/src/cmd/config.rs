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
        ConfigAction::Set { key, value } => set(out, &sources, &key, &value),
        ConfigAction::Edit => edit(&sources),
    }
}

/// File written by `ryface config set` (one place, never the admin's own file).
const CLI_DROPIN: &str = "90-ryface-cli.toml";

fn require_root() -> Result<(), Failure> {
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } != 0 {
        return Err(Failure::new(
            ExitCode::PermissionDenied,
            "changing the configuration needs root: run with sudo",
        ));
    }
    Ok(())
}

/// Validates the configuration as it would be with `path` replaced by `text`.
fn validate_with(sources: &Sources, path: &std::path::Path, text: &str) -> Result<(), Failure> {
    let mut texts = vec![];
    let mut seen = false;
    for f in sources.files() {
        if f == path {
            texts.push((f.clone(), text.to_string()));
            seen = true;
        } else {
            let s = std::fs::read_to_string(&f)
                .map_err(|e| Failure::new(ExitCode::Internal, format!("{}: {e}", f.display())))?;
            texts.push((f, s));
        }
    }
    if !seen {
        texts.push((path.to_path_buf(), text.to_string()));
    }
    let mut all = vec![(
        std::path::PathBuf::from("<built-in>"),
        Config::defaults_text().to_string(),
    )];
    all.extend(texts);
    Config::from_tables(all)
        .map(|_| ())
        .map_err(|e| Failure::new(ExitCode::Usage, e.to_string()))
}

fn write_file(path: &std::path::Path, text: &str) -> Result<(), Failure> {
    let io =
        |e: std::io::Error| Failure::new(ExitCode::Internal, format!("{}: {e}", path.display()));
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(io)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text).map_err(io)?;
    std::fs::rename(&tmp, path).map_err(io)
}

fn set(out: &Output, sources: &Sources, key: &str, value: &str) -> Result<(), Failure> {
    require_root()?;
    let path = sources.dropin_dir.join(CLI_DROPIN);
    let mut table: toml::Table = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_default();
    // A TOML literal if it parses as one (numbers, booleans, arrays), else a string.
    let parsed: toml::Value = format!("v = {value}")
        .parse::<toml::Table>()
        .ok()
        .and_then(|mut t| t.remove("v"))
        .unwrap_or_else(|| toml::Value::String(value.to_string()));
    let parts: Vec<&str> = key.split('.').collect();
    if parts.len() < 2 || parts.iter().any(|p| p.is_empty()) {
        return Err(Failure::new(
            ExitCode::Usage,
            "use section.key, e.g. auth.timeout_ms",
        ));
    }
    let mut cur = &mut table;
    for p in &parts[..parts.len() - 1] {
        cur = cur
            .entry(p.to_string())
            .or_insert_with(|| toml::Value::Table(toml::Table::new()))
            .as_table_mut()
            .ok_or_else(|| Failure::new(ExitCode::Usage, format!("{p} is not a section")))?;
    }
    cur.insert(parts[parts.len() - 1].to_string(), parsed);
    let text = format!(
        "# Written by `ryface config set`. Edit with care or use the command again.\n{}",
        toml::to_string_pretty(&table)
            .map_err(|e| Failure::new(ExitCode::Internal, e.to_string()))?
    );
    validate_with(sources, &path, &text)?;
    write_file(&path, &text)?;
    if out.json {
        out.json_doc(&serde_json::json!({"v": 1, "kind": "config_set", "key": key, "file": path}));
    } else if !out.quiet {
        println!(
            "{key} set in {} (the daemon picks it up within a second)",
            path.display()
        );
    }
    Ok(())
}

fn edit(sources: &Sources) -> Result<(), Failure> {
    require_root()?;
    let path = sources.admin.clone();
    let current = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        "# ryface admin configuration: values here override the defaults\n# (see `ryface config show` for the effective configuration).\n".to_string()
    });
    let tmp = std::env::temp_dir().join(format!("ryface-config-{}.toml", std::process::id()));
    std::fs::write(&tmp, &current).map_err(|e| Failure::new(ExitCode::Internal, e.to_string()))?;
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_else(|_| "vi".into());
    loop {
        let st = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!("{editor} \"$1\""))
            .arg("sh")
            .arg(&tmp)
            .status();
        if !st.is_ok_and(|s| s.success()) {
            let _ = std::fs::remove_file(&tmp);
            return Err(Failure::new(
                ExitCode::Internal,
                format!("editor {editor} failed"),
            ));
        }
        let text = std::fs::read_to_string(&tmp)
            .map_err(|e| Failure::new(ExitCode::Internal, e.to_string()))?;
        match validate_with(sources, &path, &text) {
            Ok(()) => {
                write_file(&path, &text)?;
                let _ = std::fs::remove_file(&tmp);
                println!("saved {}", path.display());
                return Ok(());
            }
            Err(f) => {
                eprintln!(
                    "ryface: {}\nPress Enter to edit again, or Ctrl-C to discard.",
                    f.message
                );
                let mut s = String::new();
                if std::io::stdin().read_line(&mut s).is_err() {
                    return Err(f);
                }
            }
        }
    }
}
