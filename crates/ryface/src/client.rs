//! Blocking client of the `org.ryface.Face1` daemon.

use crate::Failure;
use ryface_proto::{BUS_NAME, ExitCode, INTERFACE, OBJECT_PATH};
use std::time::Duration;

pub struct Client {
    conn: zbus::blocking::Connection,
}

fn map_err(e: zbus::Error) -> Failure {
    match &e {
        zbus::Error::MethodError(name, msg, _) => {
            let msg = msg.clone().unwrap_or_default();
            let code = match name.as_str() {
                "org.freedesktop.DBus.Error.AccessDenied" => ExitCode::PermissionDenied,
                "org.freedesktop.DBus.Error.InvalidArgs" => ExitCode::Usage,
                "org.freedesktop.DBus.Error.ServiceUnknown"
                | "org.freedesktop.DBus.Error.NameHasNoOwner" => ExitCode::DaemonUnreachable,
                "org.freedesktop.DBus.Error.NoReply" | "org.freedesktop.DBus.Error.Timeout" => {
                    ExitCode::Internal
                }
                _ => ExitCode::Unavailable,
            };
            let text = if code == ExitCode::DaemonUnreachable {
                "the ryfaced daemon is not installed or not running".to_string()
            } else if msg.is_empty() {
                name.to_string()
            } else {
                msg
            };
            Failure::new(code, text)
        }
        _ => Failure::new(
            ExitCode::DaemonUnreachable,
            format!("cannot reach the ryfaced daemon: {e}"),
        ),
    }
}

impl Client {
    /// Connects to the system bus (`RYFACE_BUS=session` for development).
    pub fn connect(timeout: Duration) -> Result<Self, Failure> {
        let session = std::env::var("RYFACE_BUS").is_ok_and(|v| v == "session");
        let b = if session {
            zbus::blocking::connection::Builder::session()
        } else {
            zbus::blocking::connection::Builder::system()
        };
        let conn = b
            .and_then(|b| b.method_timeout(timeout).build())
            .map_err(|e| {
                Failure::new(
                    ExitCode::DaemonUnreachable,
                    format!("cannot connect to D-Bus: {e}"),
                )
            })?;
        Ok(Self { conn })
    }

    fn call<B: serde::Serialize + zbus::zvariant::DynamicType, R>(
        &self,
        method: &str,
        body: &B,
    ) -> Result<R, Failure>
    where
        R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
    {
        let m = self
            .conn
            .call_method(Some(BUS_NAME), OBJECT_PATH, Some(INTERFACE), method, body)
            .map_err(map_err)?;
        m.body()
            .deserialize::<R>()
            .map_err(|e| Failure::new(ExitCode::Internal, format!("bad reply to {method}: {e}")))
    }

    pub fn status(&self) -> Result<serde_json::Value, Failure> {
        let s: String = self.call("Status", &())?;
        parse(&s)
    }

    pub fn list(&self, user: &str) -> Result<serde_json::Value, Failure> {
        let s: String = self.call("ListTemplates", &(user,))?;
        parse(&s)
    }

    pub fn remove(&self, user: &str, id: &str) -> Result<u32, Failure> {
        self.call("RemoveTemplates", &(user, id))
    }

    /// Enrols, calling `progress(hint, pose, done, total)` for each progress signal.
    pub fn enroll(
        &self,
        user: &str,
        label: &str,
        calibrate: bool,
        progress: impl Fn(&str, &str, u32, u32) + Send + 'static,
    ) -> Result<String, Failure> {
        let proxy = zbus::blocking::Proxy::new(&self.conn, BUS_NAME, OBJECT_PATH, INTERFACE)
            .map_err(map_err)?;
        let signals = proxy.receive_signal("EnrollProgress").map_err(map_err)?;
        std::thread::spawn(move || {
            for m in signals {
                let body = m.body();
                if let Ok((_u, hint, done, total, pose)) =
                    body.deserialize::<(String, String, u32, u32, String)>()
                {
                    progress(&hint, &pose, done, total);
                } else if let Ok((_u, hint, done, total)) =
                    body.deserialize::<(String, String, u32, u32)>()
                {
                    // daemon older than 0.8.3
                    progress(&hint, "", done, total);
                }
            }
        });
        self.call("Enroll", &(user, label, calibrate))
    }

    /// Opens the live test stream.
    pub fn test(&self, user: &str) -> Result<std::os::unix::net::UnixStream, Failure> {
        let fd: zbus::zvariant::OwnedFd = self.call("Test", &(user,))?;
        let fd: std::os::fd::OwnedFd = fd.into();
        Ok(std::os::unix::net::UnixStream::from(fd))
    }
}

fn parse(s: &str) -> Result<serde_json::Value, Failure> {
    serde_json::from_str(s)
        .map_err(|e| Failure::new(ExitCode::Internal, format!("bad JSON from daemon: {e}")))
}
