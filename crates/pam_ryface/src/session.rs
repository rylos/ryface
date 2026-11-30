//! Local/remote session detection. ryface refuses remote sessions by design: a camera
//! next to the machine says nothing about a user connected over the network.

/// What the module knows about the session asking for authentication.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionInfo {
    /// `PAM_RHOST`.
    pub remote_host: Option<String>,
    /// `PAM_TTY`.
    pub tty: Option<String>,
    /// `SSH_CONNECTION` or `SSH_CLIENT` present in the calling process (sudo inside SSH).
    pub ssh_env: bool,
}

const LOCAL_HOSTS: &[&str] = &["", "localhost", "127.0.0.1", "::1"];

/// True when the session must be treated as remote. Errs on the side of "remote".
pub fn is_remote(s: &SessionInfo) -> bool {
    if s.ssh_env {
        return true;
    }
    if let Some(h) = &s.remote_host {
        if !LOCAL_HOSTS.contains(&h.trim()) {
            return true;
        }
    }
    if let Some(t) = &s.tty {
        if t.starts_with("ssh") {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_sessions() {
        assert!(!is_remote(&SessionInfo::default()));
        let s = SessionInfo {
            remote_host: Some("localhost".into()),
            tty: Some("/dev/pts/3".into()),
            ssh_env: false,
        };
        assert!(!is_remote(&s));
        let s = SessionInfo {
            tty: Some(":0".into()),
            ..Default::default()
        };
        assert!(!is_remote(&s));
    }

    #[test]
    fn remote_sessions() {
        let s = SessionInfo {
            remote_host: Some("192.168.0.10".into()),
            ..Default::default()
        };
        assert!(is_remote(&s));
        let s = SessionInfo {
            tty: Some("ssh".into()),
            ..Default::default()
        };
        assert!(is_remote(&s));
        let s = SessionInfo {
            ssh_env: true,
            ..Default::default()
        };
        assert!(is_remote(&s));
    }
}
