//! Module arguments from the PAM configuration line.

/// Parsed module arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Maximum time for one attempt, in milliseconds.
    pub timeout_ms: u32,
    /// Send diagnostic text through the PAM conversation.
    pub debug: bool,
    /// No "Looking for your face…" / "not recognised" messages.
    pub quiet: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            timeout_ms: 4000,
            debug: false,
            quiet: false,
        }
    }
}

/// An argument that was ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseWarning {
    /// Not a known option.
    Unknown(String),
    /// Known option with an invalid value.
    InvalidValue(String),
}

/// Upper bound for `timeout`, so a typo cannot hang a login for minutes.
const MAX_TIMEOUT_MS: u32 = 30_000;

impl Options {
    /// Parses arguments; unknown or invalid ones are ignored and reported, never fatal,
    /// because a broken PAM line must not lock anyone out.
    pub fn parse<'a>(args: impl IntoIterator<Item = &'a [u8]>) -> (Self, Vec<ParseWarning>) {
        let mut o = Self::default();
        let mut warnings = Vec::new();
        for raw in args {
            let arg = String::from_utf8_lossy(raw);
            let (key, value) = match arg.split_once('=') {
                Some((k, v)) => (k, Some(v)),
                None => (arg.as_ref(), None),
            };
            match (key, value) {
                ("debug", None) => o.debug = true,
                ("quiet", None) => o.quiet = true,
                ("timeout", Some(v)) => match v.parse::<u32>() {
                    Ok(ms) if (1..=MAX_TIMEOUT_MS).contains(&ms) => o.timeout_ms = ms,
                    _ => warnings.push(ParseWarning::InvalidValue(arg.to_string())),
                },
                _ => warnings.push(ParseWarning::Unknown(arg.to_string())),
            }
        }
        (o, warnings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> (Options, Vec<ParseWarning>) {
        Options::parse(args.iter().map(|a| a.as_bytes()))
    }

    #[test]
    fn defaults() {
        assert_eq!(parse(&[]), (Options::default(), vec![]));
    }

    #[test]
    fn known_options() {
        let (o, w) = parse(&["timeout=2500", "debug"]);
        assert!(w.is_empty());
        assert_eq!(o.timeout_ms, 2500);
        assert!(o.debug);
    }

    #[test]
    fn bad_values_are_ignored() {
        let (o, w) = parse(&["timeout=0", "timeout=999999", "timeout=abc", "bogus"]);
        assert_eq!(o, Options::default());
        assert_eq!(w.len(), 4);
    }
}
