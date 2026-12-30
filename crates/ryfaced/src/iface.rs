//! The `org.ryface.Face1` D-Bus interface.

use crate::state::{State, VerifyReply};
use crate::system;
use crate::users;
use ryface_proto::Unavailable;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use zbus::fdo::Error as E;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::OwnedValue;

pub struct Face1 {
    pub st: Arc<State>,
}

/// Who is calling and on behalf of which user.
struct Call {
    caller: u32,
    target: users::User,
}

async fn authorize(
    conn: &zbus::Connection,
    hdr: &zbus::message::Header<'_>,
    user: &str,
) -> zbus::fdo::Result<Call> {
    let sender = hdr
        .sender()
        .ok_or_else(|| E::AccessDenied("no sender".into()))?
        .to_string();
    let caller = system::caller_uid(conn, &sender).await?;
    let target = if user.is_empty() {
        users::by_uid(caller).ok_or_else(|| E::InvalidArgs(format!("unknown uid {caller}")))?
    } else {
        users::by_name(user).ok_or_else(|| E::InvalidArgs(format!("unknown user {user}")))?
    };
    Ok(Call { caller, target })
}

fn json<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "{}".into())
}

async fn unblock<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    blocking::unblock(f).await
}

#[zbus::interface(name = "org.ryface.Face1")]
impl Face1 {
    /// One verification attempt. Callers: root (PAM in sudo, greeters, polkit helper) for any
    /// user, or a user for themselves (lock screens run as the user).
    /// Options: `service` (s), `remote` (b), `timeout_ms` (u).
    /// Returns the decision (`match`, `no_match`, `spoof`, `unavailable`) and JSON details.
    async fn verify(
        &self,
        user: String,
        options: HashMap<String, OwnedValue>,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<(String, String)> {
        let call = authorize(conn, &hdr, &user).await?;
        if call.caller != 0 && call.caller != call.target.uid {
            return Err(E::AccessDenied("only root may verify other users".into()));
        }
        let reply = |r: VerifyReply| -> zbus::fdo::Result<(String, String)> {
            let d = serde_json::to_value(r.result)
                .ok()
                .and_then(|v| v.as_str().map(String::from))
                .unwrap_or_default();
            Ok((d, json(&r)))
        };
        if system::opt_bool(&options, "remote").unwrap_or(false) {
            return reply(VerifyReply::unavailable(
                Unavailable::RemoteSession,
                "remote session",
            ));
        }
        if let Some(service) = system::opt_str(&options, "service") {
            use ryface_core::config::ServicePolicy;
            match self.st.cfg().service_policy(&service) {
                ServicePolicy::Deny => {
                    return reply(VerifyReply::unavailable(
                        Unavailable::DisabledForService,
                        service,
                    ));
                }
                ServicePolicy::UnlockOnly if !system::has_session(call.target.uid).await => {
                    return reply(VerifyReply::unavailable(
                        Unavailable::DisabledForService,
                        format!("{service}: unlock-only and no session open"),
                    ));
                }
                _ => {}
            }
        }
        let max = self.st.cfg().auth.timeout_ms;
        let timeout = system::opt_u32(&options, "timeout_ms")
            .unwrap_or(max)
            .clamp(500, max.max(500));
        let st = self.st.clone();
        let uid = call.target.uid;
        let r = unblock(move || st.verify(uid, Duration::from_millis(timeout as u64))).await;
        eprintln!(
            "verify user={} caller={} result={:?} reason={} score={:?} live={:?} attention={:?} {}ms",
            call.target.name,
            call.caller,
            r.result,
            r.reason,
            r.best_score,
            r.liveness.map(|l| l.live),
            r.attention.map(|a| a.state),
            r.duration_ms
        );
        reply(r)
    }

    /// Captures a new face model; `calibrate` forces the quality calibration, which also
    /// runs by itself the first time or when the camera changed. Root for anyone; a user for themselves after polkit
    /// `org.ryface.enroll-self` (password re-authentication). Returns the model id.
    async fn enroll(
        &self,
        user: String,
        label: String,
        calibrate: bool,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<String> {
        let call = authorize(conn, &hdr, &user).await?;
        self.require_manage(conn, &hdr, &call, "org.ryface.enroll-self")
            .await?;
        let label = if label.trim().is_empty() {
            "default".to_string()
        } else {
            label.trim().chars().take(64).collect()
        };
        let st = self.st.clone();
        let uid = call.target.uid;
        let name = call.target.name.clone();
        let emitter = emitter.to_owned();
        let res = unblock(move || {
            st.enroll(uid, &label, calibrate, &|hint, pose, done, total| {
                let _ = async_io::block_on(Face1::enroll_progress(
                    &emitter, &name, hint, done, total, pose,
                ));
            })
        })
        .await;
        match res {
            Ok(set) => {
                eprintln!(
                    "enroll user={} id={} samples={}",
                    call.target.name,
                    set.id,
                    set.embeddings.len()
                );
                Ok(set.id)
            }
            Err(e) => Err(E::Failed(e)),
        }
    }

    /// True if the user has a face model; lets PAM stay silent for users without one.
    /// Root for anyone, a user for themselves.
    async fn enrolled(
        &self,
        user: String,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<bool> {
        let call = authorize(conn, &hdr, &user).await?;
        if call.caller != 0 && call.caller != call.target.uid {
            return Err(E::AccessDenied("only root may query other users".into()));
        }
        Ok(self
            .st
            .store
            .load(call.target.uid)
            .map(|t| t.embeddings_for(ryface_models::SFACE.id).next().is_some())
            .unwrap_or(false))
    }

    /// Enrolled face models of a user, as JSON: `[{"id","label","created","model","camera","samples"}]`.
    async fn list_templates(
        &self,
        user: String,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<String> {
        let call = authorize(conn, &hdr, &user).await?;
        if call.caller != 0 && call.caller != call.target.uid {
            return Err(E::AccessDenied("only root may list other users".into()));
        }
        let t = self
            .st
            .store
            .load(call.target.uid)
            .map_err(|e| E::Failed(e.to_string()))?;
        let list: Vec<serde_json::Value> = t
            .sets
            .iter()
            .map(|s| serde_json::json!({"id": s.id, "label": s.label, "created": s.created, "model": s.model, "camera": s.camera, "samples": s.embeddings.len()}))
            .collect();
        Ok(json(&list))
    }

    /// Removes one face model (`id`), or all of them when `id` is empty.
    async fn remove_templates(
        &self,
        user: String,
        id: String,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<u32> {
        let call = authorize(conn, &hdr, &user).await?;
        self.require_manage(conn, &hdr, &call, "org.ryface.enroll-self")
            .await?;
        let mut t = self
            .st
            .store
            .load(call.target.uid)
            .map_err(|e| E::Failed(e.to_string()))?;
        let before = t.sets.len();
        if id.is_empty() {
            t.sets.clear();
        } else {
            t.sets.retain(|s| s.id != id);
        }
        let removed = (before - t.sets.len()) as u32;
        if !id.is_empty() && removed == 0 {
            return Err(E::InvalidArgs(format!("no face model {id}")));
        }
        self.st
            .store
            .save(&t)
            .map_err(|e| E::Failed(e.to_string()))?;
        eprintln!(
            "remove user={} id={:?} removed={removed}",
            call.target.name, id
        );
        Ok(removed)
    }

    /// Live frames for `ryface test`: returns a socket carrying newline-terminated JSON
    /// events; `frame` events are followed by `image.bytes` raw pixel bytes. Root, or a
    /// user for themselves with polkit `org.ryface.preview`.
    async fn test(
        &self,
        user: String,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<zbus::zvariant::OwnedFd> {
        let call = authorize(conn, &hdr, &user).await?;
        if call.caller != 0 {
            if call.caller != call.target.uid {
                return Err(E::AccessDenied("only root may test other users".into()));
            }
            let sender = hdr.sender().map(|s| s.to_string()).unwrap_or_default();
            if !system::polkit_check(conn, &sender, "org.ryface.preview").await {
                return Err(E::AccessDenied("not authorized to show the camera".into()));
            }
        }
        let (ours, theirs) =
            std::os::unix::net::UnixStream::pair().map_err(|e| E::Failed(e.to_string()))?;
        let st = self.st.clone();
        let uid = call.target.uid;
        std::thread::spawn(move || st.test_stream(uid, ours));
        Ok(std::os::fd::OwnedFd::from(theirs).into())
    }

    /// Daemon status as JSON.
    async fn status(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<String> {
        let call = authorize(conn, &hdr, "").await?;
        let cams = ryface_camera::list();
        let selected = self
            .st
            .cfg()
            .camera
            .device
            .parse::<ryface_camera::Selector>()
            .ok()
            .and_then(|s| s.resolve(&cams, self.st.cfg().camera.fallback_rgb).cloned());
        let enrolled = self
            .st
            .store
            .load(call.target.uid)
            .map(|t| t.sets.len())
            .unwrap_or(0);
        let selected_is_ir = selected
            .as_ref()
            .is_none_or(|c| c.kind == ryface_camera::NodeKind::Ir);
        Ok(json(&serde_json::json!({
            "v": 1,
            "version": env!("CARGO_PKG_VERSION"),
            "models": ryface_models::ALL.iter().map(|m| serde_json::json!({"id": m.id, "license": m.license})).collect::<Vec<_>>(),
            "camera": selected.map(|c| serde_json::json!({"path": c.path, "stable_name": c.stable_name(), "card": c.card, "kind": c.kind})),
            "threshold": self.st.threshold(),
            "quality": self.st.cfg().quality,
            "calibration": self.st.cfg().calibration.clone(),
            "liveness": self.st.liveness_thresholds(),
            "attention_mode": self.st.attention_mode(),
            "attention": self.st.attention_thresholds(selected_is_ir),
            "timeout_ms": self.st.cfg().auth.timeout_ms,
            "user": call.target.name,
            "enrolled_models": enrolled,
            "locked_out": self.st.locked_out(call.target.uid),
        })))
    }

    /// Progress of an enrolment: hint for the user, samples captured, samples needed, and
    /// the pose asked for: `center`, `left`, `right`, `up`, `down` (the user's own left and
    /// right), `hold` (liveness check) or `ok` (sample taken).
    #[zbus(signal)]
    async fn enroll_progress(
        emitter: &SignalEmitter<'_>,
        user: &str,
        hint: &str,
        done: u32,
        total: u32,
        pose: &str,
    ) -> zbus::Result<()>;
}

impl Face1 {
    /// Root may manage anyone; a user may manage themselves after polkit.
    async fn require_manage(
        &self,
        conn: &zbus::Connection,
        hdr: &zbus::message::Header<'_>,
        call: &Call,
        action: &str,
    ) -> zbus::fdo::Result<()> {
        if call.caller == 0 {
            return Ok(());
        }
        if call.caller != call.target.uid {
            return Err(E::AccessDenied(
                "only root may change other users' face models".into(),
            ));
        }
        let sender = hdr.sender().map(|s| s.to_string()).unwrap_or_default();
        if system::polkit_check(conn, &sender, action).await {
            Ok(())
        } else {
            Err(E::AccessDenied("polkit did not authorize this (authentication failed, cancelled, or no polkit agent; see `journalctl -u ryfaced`)".into()))
        }
    }
}
