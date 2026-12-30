//! Daemon state and the blocking camera operations.

use ryface_camera::Camera;
use ryface_core::config::Config;
use ryface_core::liveness::Thresholds;
use ryface_core::quality::Limits;
use ryface_core::session::frame_image;
use ryface_core::store::{self, Store, TemplateSet};
use ryface_core::{Engine, Tracker, Verifier, VerifyParams};
use ryface_proto::{Decision, Unavailable};
use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Configuration, file stamps it was loaded from, time of the last check.
type CachedConfig = (
    Arc<Config>,
    Vec<(std::path::PathBuf, Option<SystemTime>)>,
    Instant,
);

fn config_stamp(s: &ryface_core::config::Sources) -> Vec<(std::path::PathBuf, Option<SystemTime>)> {
    let mut files = vec![s.vendor.clone(), s.calibration.clone(), s.admin.clone()];
    if let Ok(rd) = std::fs::read_dir(&s.dropin_dir) {
        let mut d: Vec<_> = rd.flatten().map(|e| e.path()).collect();
        d.sort();
        files.extend(d);
    }
    files
        .into_iter()
        .map(|f| {
            let m = std::fs::metadata(&f).and_then(|m| m.modified()).ok();
            (f, m)
        })
        .collect()
}

/// True when a laptop lid reports "closed" (ACPI button interface).
pub fn lid_closed() -> bool {
    std::fs::read_dir("/proc/acpi/button/lid")
        .map(|rd| {
            rd.flatten().any(|e| {
                std::fs::read_to_string(e.path().join("state")).is_ok_and(|s| s.contains("closed"))
            })
        })
        .unwrap_or(false)
}

/// Failed attempts before face authentication is suspended for a user.
const LOCKOUT_WINDOW: Duration = Duration::from_secs(300);

pub struct State {
    cfg: Mutex<CachedConfig>,
    sources: ryface_core::config::Sources,
    pub store: Store,
    engine: Mutex<Option<Arc<Engine>>>,
    camera: Mutex<()>,
    /// Asks a running `Test` stream to give the camera back.
    preempt: AtomicBool,
    failures: Mutex<HashMap<u32, (u32, Instant)>>,
    started: Instant,
    last_activity_ms: AtomicU64,
    pub active_ops: std::sync::atomic::AtomicUsize,
}

/// Result of a verification as sent over D-Bus.
#[derive(Debug, serde::Serialize)]
pub struct VerifyReply {
    pub result: Decision,
    pub unavailable: Option<Unavailable>,
    pub reason: String,
    pub best_score: Option<f32>,
    pub threshold: f32,
    pub liveness: Option<ryface_core::liveness::Verdict>,
    pub attention: Option<ryface_core::attention::Sample>,
    pub frames: usize,
    pub duration_ms: u64,
}

impl VerifyReply {
    pub fn unavailable(u: Unavailable, reason: impl Into<String>) -> Self {
        Self {
            result: Decision::Unavailable,
            unavailable: Some(u),
            reason: reason.into(),
            best_score: None,
            threshold: 0.0,
            liveness: None,
            attention: None,
            frames: 0,
            duration_ms: 0,
        }
    }
}

/// Guard counting an operation in progress (keeps the daemon from exiting idle).
pub struct Busy<'a>(&'a State);
impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.active_ops.fetch_sub(1, Ordering::SeqCst);
        self.0.touch();
    }
}

impl State {
    pub fn new(cfg: Config, sources: ryface_core::config::Sources, store: Store) -> Self {
        let stamp = config_stamp(&sources);
        Self {
            cfg: Mutex::new((Arc::new(cfg), stamp, Instant::now())),
            sources,
            store,
            engine: Mutex::new(None),
            camera: Mutex::new(()),
            preempt: AtomicBool::new(false),
            failures: Mutex::new(HashMap::new()),
            started: Instant::now(),
            last_activity_ms: AtomicU64::new(0),
            active_ops: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Current configuration; re-read (at most once a second) when a configuration file
    /// appeared, disappeared or changed. An invalid new configuration is ignored with a
    /// log line, so a typo cannot disable the running daemon.
    pub fn cfg(&self) -> Arc<Config> {
        let mut g = self.cfg.lock().unwrap_or_else(|p| p.into_inner());
        if g.2.elapsed() >= Duration::from_secs(1) {
            g.2 = Instant::now();
            let stamp = config_stamp(&self.sources);
            if stamp != g.1 {
                g.1 = stamp;
                match Config::load(&self.sources) {
                    Ok(c) => {
                        eprintln!("ryfaced: configuration reloaded");
                        g.0 = Arc::new(c);
                    }
                    Err(e) => eprintln!("ryfaced: new configuration ignored: {e}"),
                }
            }
        }
        g.0.clone()
    }

    pub fn touch(&self) {
        self.last_activity_ms
            .store(self.started.elapsed().as_millis() as u64, Ordering::SeqCst);
    }

    pub fn idle_for(&self) -> Duration {
        let last = self.last_activity_ms.load(Ordering::SeqCst);
        self.started
            .elapsed()
            .saturating_sub(Duration::from_millis(last))
    }

    pub fn busy(&self) -> Busy<'_> {
        self.active_ops.fetch_add(1, Ordering::SeqCst);
        self.touch();
        Busy(self)
    }

    pub fn engine(&self) -> Result<Arc<Engine>, String> {
        let mut g = self.engine.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(e) = g.as_ref() {
            return Ok(e.clone());
        }
        let e = Arc::new(Engine::new().map_err(|e| e.to_string())?);
        *g = Some(e.clone());
        Ok(e)
    }

    fn camera_options(&self) -> Result<ryface_camera::OpenOptions, String> {
        let c = &self.cfg().camera;
        let emitter = if c.emitter == "none" {
            Vec::new()
        } else {
            c.emitter_controls
                .iter()
                .map(|x| ryface_camera::XuControl {
                    unit: x.unit,
                    selector: x.selector,
                    control: x.control.clone(),
                })
                .collect()
        };
        Ok(ryface_camera::OpenOptions {
            selector: c.device.parse()?,
            allow_rgb: c.fallback_rgb,
            emitter,
            known_emitter: c.emitter != "none",
            rotate: (c.rotate / 90) as u8,
            fps: 30,
        })
    }

    pub fn liveness_thresholds(&self) -> Thresholds {
        let cfg = self.cfg();
        ryface_core::liveness::effective(
            &cfg.liveness,
            cfg.auth.liveness == ryface_core::config::Liveness::Strict,
        )
    }

    pub fn attention_mode(&self) -> ryface_core::attention::AttentionMode {
        let cfg = self.cfg();
        ryface_core::attention::effective_mode(cfg.auth.attention, cfg.auth.liveness)
    }

    pub fn attention_thresholds(&self, is_ir: bool) -> ryface_core::attention::Thresholds {
        ryface_core::attention::effective(&self.cfg().attention, is_ir)
    }

    fn limits(&self) -> Limits {
        (&self.cfg().quality).into()
    }

    /// Measures the user's usual distance, focus and light for a few seconds and writes
    /// quality limits derived from them to `calibration.toml` in the state directory.
    /// Only the quality gate is calibrated; similarity and liveness thresholds never move
    /// below their secure defaults.
    fn calibrate(
        &self,
        cam: &mut Camera,
        engine: &Engine,
        camera_name: &str,
        progress: &dyn Fn(&str, &str, u32, u32),
        total: u32,
    ) -> Result<Limits, String> {
        const WANT: usize = 12;
        let permissive = Limits {
            min_eye_distance: 0.0,
            max_eye_distance_ratio: 1.0,
            min_brightness: 0.0,
            max_brightness: 255.0,
            min_sharpness: 0.0,
            max_yaw: 0.3,
            max_pitch: 0.5,
        };
        let mut tracker = Tracker::new();
        tracker.limits = permissive;
        let (mut eye, mut sharp, mut bright) = (Vec::new(), Vec::new(), Vec::new());
        let deadline = Instant::now() + Duration::from_secs(10);
        progress(
            "calibrating: sit as you usually do and look at the camera",
            "center",
            0,
            total,
        );
        while eye.len() < WANT {
            if Instant::now() >= deadline {
                if eye.len() >= 6 {
                    break;
                }
                return Err(
                    "calibration: no face seen; sit in front of the camera and try again".into(),
                );
            }
            let frame = match cam.next(Duration::from_secs(1)) {
                Ok((f, _)) => f,
                Err(ryface_camera::Error::Timeout(_)) => continue,
                Err(e) => return Err(e.to_string()),
            };
            let o = tracker.observe(engine, &frame, std::iter::empty());
            if let (Some(q), true) = (o.quality, o.light != ryface_core::session::Light::Unlit) {
                eye.push(q.eye_distance);
                sharp.push(q.sharpness);
                bright.push(q.brightness);
            }
        }
        let med = |v: &mut Vec<f32>| {
            v.sort_by(f32::total_cmp);
            v[v.len() / 2]
        };
        let (e, s, b) = (med(&mut eye), med(&mut sharp), med(&mut bright));
        let defaults = self.cfg().quality;
        let q = ryface_core::config::QualityConfig {
            // Accept a bit farther, blurrier and darker than what was measured.
            min_eye_distance: (e * 0.65).clamp(12.0, 40.0),
            min_sharpness: (s * 0.5).clamp(1.0, 12.0),
            min_brightness: (b * 0.4).clamp(8.0, 40.0),
            ..defaults
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let text = format!(
            "# Written by the ryface enrolment calibration. Values in /etc/ryface win over these.\n\
             # Re-run with `ryface enroll --calibrate`.\n\n\
             [quality]\nmin_eye_distance = {:.1}\nmin_sharpness = {:.2}\nmin_brightness = {:.1}\n\n\
             [calibration]\ncamera = {:?}\ndate = {now}\neye_distance = {e:.1}\nsharpness = {s:.2}\nbrightness = {b:.1}\nsamples = {}\n",
            q.min_eye_distance,
            q.min_sharpness,
            q.min_brightness,
            camera_name,
            eye.len()
        );
        let path = self.store.root().join("calibration.toml");
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, text)
            .and_then(|_| std::fs::rename(&tmp, &path))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        eprintln!(
            "calibration: eye {e:.1}px sharpness {s:.2} brightness {b:.1} -> min_eye {:.1} min_sharp {:.2} min_bright {:.1}",
            q.min_eye_distance, q.min_sharpness, q.min_brightness
        );
        Ok((&q).into())
    }

    pub fn threshold(&self) -> f32 {
        ryface_core::matcher::threshold_value(self.cfg().auth.threshold)
    }

    pub fn locked_out(&self, uid: u32) -> bool {
        let mut f = self.failures.lock().unwrap_or_else(|p| p.into_inner());
        match f.get(&uid) {
            Some((n, since)) if since.elapsed() < LOCKOUT_WINDOW => {
                *n >= self.cfg().auth.lockout_after
            }
            Some(_) => {
                f.remove(&uid);
                false
            }
            None => false,
        }
    }

    fn record(&self, uid: u32, success: bool) {
        let mut f = self.failures.lock().unwrap_or_else(|p| p.into_inner());
        if success {
            f.remove(&uid);
        } else {
            let e = f.entry(uid).or_insert((0, Instant::now()));
            if e.1.elapsed() >= LOCKOUT_WINDOW {
                *e = (0, Instant::now());
            }
            e.0 += 1;
        }
    }

    /// Takes the camera, preempting a `Test` stream if one holds it.
    fn take_camera(&self, wait: Duration) -> Option<std::sync::MutexGuard<'_, ()>> {
        let deadline = Instant::now() + wait;
        loop {
            match self.camera.try_lock() {
                Ok(g) => {
                    self.preempt.store(false, Ordering::SeqCst);
                    return Some(g);
                }
                Err(std::sync::TryLockError::Poisoned(p)) => return Some(p.into_inner()),
                Err(std::sync::TryLockError::WouldBlock) => {
                    self.preempt.store(true, Ordering::SeqCst);
                    if Instant::now() >= deadline {
                        return None;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
    }

    fn open_camera(&self) -> Result<Camera, VerifyReply> {
        let opts = self
            .camera_options()
            .map_err(|e| VerifyReply::unavailable(Unavailable::NoCamera, e))?;
        Camera::open(&opts)
            .map_err(|e| VerifyReply::unavailable(Unavailable::NoCamera, e.to_string()))
    }

    /// One verification attempt for `uid`.
    pub fn verify(&self, uid: u32, timeout: Duration) -> VerifyReply {
        let _busy = self.busy();
        if self.cfg().auth.lid_closed == ryface_core::config::LidPolicy::Unavailable && lid_closed()
        {
            return VerifyReply::unavailable(Unavailable::LidClosed, "lid closed");
        }
        if self.locked_out(uid) {
            return VerifyReply::unavailable(
                Unavailable::LockedOut,
                "too many failed attempts, use your password",
            );
        }
        let templates = match self.store.load(uid) {
            Ok(t) => t,
            Err(e) => return VerifyReply::unavailable(Unavailable::NotEnrolled, e.to_string()),
        };
        let model = ryface_models::SFACE.id;
        let entries = templates.entries_for(model);
        if entries.is_empty() {
            return VerifyReply::unavailable(Unavailable::NotEnrolled, "no face enrolled");
        }
        let engine = match self.engine() {
            Ok(e) => e,
            Err(e) => {
                return VerifyReply::unavailable(Unavailable::NoCamera, format!("models: {e}"));
            }
        };
        let Some(_cam_guard) = self.take_camera(Duration::from_secs(2)) else {
            return VerifyReply::unavailable(Unavailable::NoCamera, "camera busy");
        };
        let mut cam = match self.open_camera() {
            Ok(c) => c,
            Err(r) => return r,
        };
        let is_ir = cam.info.kind == ryface_camera::NodeKind::Ir;
        let attention_mode = self.attention_mode();
        let params = VerifyParams {
            timeout,
            threshold: self.threshold(),
            frames_required: self.cfg().auth.frames_required as usize,
            liveness: self.liveness_thresholds(),
            attention: attention_mode,
        };
        let mut tracker = Tracker::new();
        tracker.limits = self.limits();
        tracker.attention_mode = attention_mode;
        tracker.attention_thresholds = self.attention_thresholds(is_ir);
        tracker.attention_min_score = Some(params.threshold);
        let mut v = Verifier::new(params);
        let outcome = loop {
            if v.timed_out() {
                break v.finish();
            }
            let frame = match cam.next(Duration::from_secs(1)) {
                Ok((f, _)) => f,
                Err(ryface_camera::Error::Timeout(_)) => continue,
                Err(e) => return VerifyReply::unavailable(Unavailable::NoCamera, e.to_string()),
            };
            let o = tracker.observe_entries(&engine, &frame, &entries);
            if let Some(out) = v.push(&o) {
                break out;
            }
        };
        let ok = outcome.decision == Decision::Match;
        if matches!(
            outcome.decision,
            Decision::Match | Decision::NoMatch | Decision::Spoof
        ) {
            self.record(uid, ok);
        }
        VerifyReply {
            result: outcome.decision,
            unavailable: None,
            reason: outcome.reason.into(),
            best_score: outcome.best_score,
            threshold: params.threshold,
            liveness: outcome.liveness,
            attention: outcome.attention,
            frames: outcome.frames,
            duration_ms: outcome.duration_ms,
        }
    }

    /// Captures a new face model with guided poses: two frontal samples, then the head
    /// turned slightly left, right, up and down, so the user is recognised when not facing
    /// the camera squarely. Liveness must pass, so a photo cannot be enrolled. A side pose
    /// not reached within a few seconds is skipped (the frontal ones are mandatory).
    pub fn enroll(
        &self,
        uid: u32,
        label: &str,
        calibrate: bool,
        progress: &dyn Fn(&str, &str, u32, u32),
    ) -> Result<TemplateSet, String> {
        #[derive(Clone, Copy, PartialEq)]
        enum Pose {
            Center,
            Left,
            Right,
            Up,
            Down,
        }
        const PLAN: [Pose; 6] = [
            Pose::Center,
            Pose::Center,
            Pose::Left,
            Pose::Right,
            Pose::Up,
            Pose::Down,
        ];
        const SIDE_TIMEOUT: Duration = Duration::from_secs(7);
        let total = PLAN.len() as u32;
        let _busy = self.busy();
        let engine = self.engine()?;
        let _cam_guard = self
            .take_camera(Duration::from_secs(3))
            .ok_or("camera busy")?;
        let mut cam = self.open_camera().map_err(|r| r.reason)?;
        let camera_name = cam.info.stable_name();
        let is_ir = cam.info.kind == ryface_camera::NodeKind::Ir;
        let att_thresholds = self.attention_thresholds(is_ir);
        let mut tracker = Tracker::new();
        tracker.reject_multiple = true;
        // `always_measure_attention` toggles eye/gaze measurement on frontal poses only.
        tracker.attention_thresholds = att_thresholds;
        let needs_calibration = calibrate
            || self
                .cfg()
                .calibration
                .as_ref()
                .is_none_or(|c| c.camera != camera_name);
        tracker.limits = if needs_calibration {
            self.calibrate(&mut cam, &engine, &camera_name, progress, PLAN.len() as u32)?
        } else {
            self.limits()
        };
        let mut last_face = Instant::now() - Duration::from_secs(1);
        let thresholds = self.liveness_thresholds();
        let deadline = Instant::now() + Duration::from_secs(45);
        let mut embeddings: Vec<Vec<f32>> = Vec::new();
        let mut live = Vec::new();
        let mut center = (0f32, 0f32); // reference yaw/pitch from the frontal samples
        let mut gaze_acc = (0f32, 0f32, 0f32, 0u32); // sum(gaze_x, gaze_y, eyes_open), count
        let mut step = 0usize;
        let mut step_started = Instant::now();
        let mut last_take = Instant::now() - Duration::from_secs(1);
        let mut last_hint = String::new();
        let mut skipped = 0u32;
        loop {
            let live_ok = ryface_core::liveness::judge(&live, &thresholds).is_some_and(|v| v.live);
            if step >= PLAN.len() && live_ok {
                break;
            }
            if Instant::now() >= deadline {
                let why = match ryface_core::liveness::judge(&live, &thresholds) {
                    // Lit and unlit frames look the same on the face: no IR light reaches it.
                    Some(v) if v.response < thresholds.min_response => format!(
                        "the IR emitter does not light the face (IR response {:.2}, needs {:.2}): \
                         the camera probably needs an emitter command, see \"IR emitter does not \
                         light up\" in the README (camera.emitter_controls)",
                        v.response, thresholds.min_response
                    ),
                    Some(v) if !v.live => "the face did not pass the liveness check \
                         (photos and screens cannot be enrolled)"
                        .into(),
                    _ => "no usable face before the timeout".into(),
                };
                return Err(why);
            }
            // Skip a side pose that is not reached in time.
            if step >= 2 && step < PLAN.len() && step_started.elapsed() >= SIDE_TIMEOUT {
                step += 1;
                skipped += 1;
                step_started = Instant::now();
            }
            let frame = match cam.next(Duration::from_secs(1)) {
                Ok((f, _)) => f,
                Err(ryface_camera::Error::Timeout(_)) => continue,
                Err(e) => return Err(e.to_string()),
            };
            // Only measure eye openness and 3-D gaze while capturing the frontal samples.
            tracker.always_measure_attention = PLAN.get(step) == Some(&Pose::Center);
            let o = tracker.observe(&engine, &frame, std::iter::empty());
            if let (Some(l), true) = (o.liveness, o.quality.is_some()) {
                live.push(l);
            }
            // Emitter-off frames often show no face: do not flash "looking for your face".
            if o.faces > 0 {
                last_face = Instant::now();
            } else if last_face.elapsed() < Duration::from_millis(600) {
                continue;
            }
            let want = PLAN.get(step).copied();
            let instruction = match want {
                Some(Pose::Center) => "look straight at the camera",
                Some(Pose::Left) => "turn your head slightly to your left",
                Some(Pose::Right) => "turn your head slightly to your right",
                Some(Pose::Up) => "tilt your head slightly up",
                Some(Pose::Down) => "tilt your head slightly down",
                None => "hold still (checking liveness)",
            };
            // Machine-readable pose for clients that draw it (`ryface enroll` shows a face).
            let mut pose_name = match want {
                Some(Pose::Center) => "center",
                Some(Pose::Left) => "left",
                Some(Pose::Right) => "right",
                Some(Pose::Up) => "up",
                Some(Pose::Down) => "down",
                None => "hold",
            };
            let mut hint = match o.reject {
                Some(r) => format!("{} — {instruction}", r.hint()),
                None => instruction.to_string(),
            };
            let mut took = false;
            if let (Some(e), Some(q), Some(pose)) = (o.embedding, o.quality, want) {
                let (dy, dp) = (q.yaw - center.0, q.pitch - center.1);
                // Reject blinks during frontal enrolment without blocking users whose
                // natural resting eye openness sits slightly below `min_eyes_open`.
                let enroll_min_open = att_thresholds.min_eyes_open.min(0.16);
                let eyes_open_ok = pose != Pose::Center
                    || o.eyes.is_none_or(|er| er.min_openness() >= enroll_min_open);
                if pose == Pose::Center && !eyes_open_ok {
                    hint = format!("open your eyes — {instruction}");
                }
                let reached = eyes_open_ok
                    && match pose {
                        Pose::Center => q.yaw.abs() < 0.2 && q.pitch.abs() < 0.35,
                        Pose::Left => dy > 0.18,
                        Pose::Right => dy < -0.18,
                        Pose::Up => dp < -0.15,
                        Pose::Down => dp > 0.15,
                    };
                if reached && last_take.elapsed() >= Duration::from_millis(250) {
                    if pose == Pose::Center {
                        let n = embeddings.len() as f32;
                        center = (
                            (center.0 * n + q.yaw) / (n + 1.0),
                            (center.1 * n + q.pitch) / (n + 1.0),
                        );
                        if let (Some(er), Some(gr)) = (o.eyes, o.gaze)
                            && gr.yaw_deg.is_finite()
                            && gr.pitch_deg.is_finite()
                            && er.min_openness().is_finite()
                        {
                            gaze_acc.0 += gr.yaw_deg;
                            gaze_acc.1 += gr.pitch_deg;
                            gaze_acc.2 += er.min_openness();
                            gaze_acc.3 += 1;
                        }
                    }
                    embeddings.push(e);
                    last_take = Instant::now();
                    step += 1;
                    step_started = Instant::now();
                    took = true;
                    hint = "ok".into();
                    pose_name = "ok";
                }
            }
            if hint != last_hint || took {
                progress(&hint, pose_name, (step as u32).min(total), total);
                last_hint = hint;
            }
        }
        // Frontal samples must agree with each other (one person); side poses must still
        // look like the same person.
        let front = &embeddings[..2];
        if ryface_vision::cosine(&front[0], &front[1]) < 0.6 {
            return Err("the two frontal samples do not match each other; try again".into());
        }
        for e in &embeddings[2..] {
            let s = ryface_vision::cosine(e, &front[0]).max(ryface_vision::cosine(e, &front[1]));
            if s < 0.45 {
                return Err(format!(
                    "a turned-head sample does not match the frontal ones ({s:.2}); try again"
                ));
            }
        }
        let attention = (gaze_acc.3 > 0).then(|| {
            let n = gaze_acc.3 as f32;
            ryface_core::attention::Baseline {
                head_yaw: center.0,
                gaze_yaw_deg: gaze_acc.0 / n,
                gaze_pitch_deg: gaze_acc.1 / n,
                eyes_open: gaze_acc.2 / n,
            }
            .sanitised()
        });
        let set = TemplateSet {
            id: store::new_id(),
            label: label.to_string(),
            created: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            model: ryface_models::SFACE.id.into(),
            camera: camera_name,
            embeddings,
            attention,
        };
        let mut t = self.store.load(uid).map_err(|e| e.to_string())?;
        t.sets.push(set.clone());
        self.store.save(&t).map_err(|e| e.to_string())?;
        if skipped > 0 {
            eprintln!("enroll: {skipped} side pose(s) skipped");
        }
        Ok(set)
    }

    /// Streams live frames, observations and rolling decisions to `out` until the reader
    /// goes away or a verification needs the camera.
    pub fn test_stream(&self, uid: u32, mut out: std::os::unix::net::UnixStream) {
        let _busy = self.busy();
        let send = |out: &mut std::os::unix::net::UnixStream,
                    v: serde_json::Value,
                    img: Option<&[u8]>|
         -> bool {
            let mut line = v.to_string();
            line.push('\n');
            out.write_all(line.as_bytes()).is_ok() && img.is_none_or(|b| out.write_all(b).is_ok())
        };
        let engine = match self.engine() {
            Ok(e) => e,
            Err(e) => {
                send(
                    &mut out,
                    serde_json::json!({"v":1,"kind":"error","message":e}),
                    None,
                );
                return;
            }
        };
        let Some(_g) = self.take_camera(Duration::from_secs(3)) else {
            send(
                &mut out,
                serde_json::json!({"v":1,"kind":"error","message":"camera busy"}),
                None,
            );
            return;
        };
        let mut cam = match self.open_camera() {
            Ok(c) => c,
            Err(r) => {
                send(
                    &mut out,
                    serde_json::json!({"v":1,"kind":"error","message":r.reason}),
                    None,
                );
                return;
            }
        };
        let templates = self
            .store
            .load(uid)
            .unwrap_or_else(|_| store::UserTemplates::empty(uid));
        let entries = templates.entries_for(ryface_models::SFACE.id);
        let fmt = cam.format();
        let threshold = self.threshold();
        let is_ir = cam.info.kind == ryface_camera::NodeKind::Ir;
        let attention_mode = self.attention_mode();
        let attention_thresholds = self.attention_thresholds(is_ir);
        if !send(
            &mut out,
            serde_json::json!({"v":1,"kind":"camera","path":cam.info.path,"stable_name":cam.info.stable_name(),
                "width":fmt.width,"height":fmt.height,"enrolled":!entries.is_empty(),"threshold":threshold,
                "liveness":self.liveness_thresholds(),"attention_mode":attention_mode,"attention":attention_thresholds}),
            None,
        ) {
            return;
        }
        let params = VerifyParams {
            timeout: Duration::from_millis(self.cfg().auth.timeout_ms as u64),
            threshold,
            frames_required: self.cfg().auth.frames_required as usize,
            liveness: self.liveness_thresholds(),
            attention: attention_mode,
        };
        let mut tracker = Tracker::new();
        tracker.limits = self.limits();
        tracker.attention_mode = attention_mode;
        tracker.attention_thresholds = attention_thresholds;
        tracker.always_measure_attention = true;
        let mut verifier = Verifier::new(params);
        loop {
            if self.preempt.load(Ordering::SeqCst) {
                send(
                    &mut out,
                    serde_json::json!({"v":1,"kind":"preempted"}),
                    None,
                );
                return;
            }
            let frame = match cam.next(Duration::from_secs(1)) {
                Ok((f, _)) => f,
                Err(ryface_camera::Error::Timeout(_)) => continue,
                Err(e) => {
                    send(
                        &mut out,
                        serde_json::json!({"v":1,"kind":"error","message":e.to_string()}),
                        None,
                    );
                    return;
                }
            };
            let o = tracker.observe_entries(&engine, &frame, &entries);
            let img = frame_image(&frame);
            let header = serde_json::json!({"v":1,"kind":"frame","observation":o,
                "image":{"width":img.width,"height":img.height,"channels":img.channels,"bytes":img.data.len()}});
            if !send(&mut out, header, Some(&img.data)) {
                return;
            }
            self.touch();
            if !entries.is_empty() {
                let decided = verifier
                    .push(&o)
                    .or_else(|| verifier.timed_out().then(|| verifier.finish()));
                if let Some(d) = decided {
                    if !send(
                        &mut out,
                        serde_json::json!({"v":1,"kind":"decision","outcome":d}),
                        None,
                    ) {
                        return;
                    }
                    verifier = Verifier::new(params);
                }
            }
        }
    }
}
