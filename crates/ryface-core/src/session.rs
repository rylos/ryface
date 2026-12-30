//! Frame-by-frame analysis shared by verification, enrolment and `ryface test`.

use crate::attention::{self, AttentionMode, AttentionState};
use crate::liveness::{self, Sample, Thresholds, Verdict};
use crate::quality::{self, Limits, Quality, Reject};
use ryface_camera::Frame;
use ryface_vision::{
    Detector, Embedder, EyesReading, Face, GazeEstimator, GazeReading, Image, IrisDetector,
    align_face,
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The loaded models. Attention models (`iris`, `gaze`) are initialised lazily on first
/// use so `auth.attention = "off"` pays zero extra RAM or startup latency.
#[derive(Debug)]
pub struct Engine {
    pub detector: Detector,
    pub embedder: Embedder,
    iris: Mutex<Option<Arc<IrisDetector>>>,
    gaze: Mutex<Option<Arc<GazeEstimator>>>,
}

impl Engine {
    pub fn new() -> ryface_vision::Result<Self> {
        Ok(Self {
            detector: Detector::new()?,
            embedder: Embedder::new()?,
            iris: Mutex::new(None),
            gaze: Mutex::new(None),
        })
    }

    pub fn iris(&self) -> ryface_vision::Result<Arc<IrisDetector>> {
        let mut g = self.iris.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(m) = g.as_ref() {
            return Ok(m.clone());
        }
        let m = Arc::new(IrisDetector::new()?);
        *g = Some(m.clone());
        Ok(m)
    }

    pub fn gaze(&self) -> ryface_vision::Result<Arc<GazeEstimator>> {
        let mut g = self.gaze.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(m) = g.as_ref() {
            return Ok(m.clone());
        }
        let m = Arc::new(GazeEstimator::new()?);
        *g = Some(m.clone());
        Ok(m)
    }
}

/// Emitter state of a frame, judged on the face region against the previous frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Light {
    Lit,
    Unlit,
    Unknown,
}

/// What was found in one frame.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Observation {
    pub sequence: u32,
    pub t_ms: u64,
    pub light: Light,
    pub faces: usize,
    pub face: Option<FaceBox>,
    pub reject: Option<Reject>,
    /// Quality of the chosen face when it passed the gate.
    pub quality: Option<Quality>,
    /// Measured quality of the largest face, also when it was rejected.
    pub metrics: Option<Quality>,
    /// Similarity to the enrolled templates, when matching.
    pub score: Option<f32>,
    pub liveness: Option<Sample>,
    /// Attention measurement (eyes open + 3-D gaze + head yaw), when evaluated.
    pub attention: Option<attention::Sample>,
    /// Raw eye landmarks reading (used during enrolment to record an attention baseline).
    #[serde(skip)]
    pub eyes: Option<EyesReading>,
    /// Raw 3-D gaze angle reading (used during enrolment to record an attention baseline).
    #[serde(skip)]
    pub gaze: Option<GazeReading>,
    #[serde(skip)]
    pub embedding: Option<Vec<f32>>,
    pub detect_ms: f32,
    pub embed_ms: f32,
    pub attention_ms: f32,
}

/// Face position for overlays.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct FaceBox {
    pub bbox: [f32; 4],
    pub landmarks: [[f32; 2]; 5],
}

impl From<&Face> for FaceBox {
    fn from(f: &Face) -> Self {
        Self {
            bbox: f.bbox,
            landmarks: f.landmarks,
        }
    }
}

/// Turns camera frames into observations; keeps the previous frame to pair lit and
/// unlit frames for liveness.
#[derive(Debug)]
pub struct Tracker {
    start: Instant,
    prev: Option<(u32, Image)>,
    pub limits: Limits,
    pub reject_multiple: bool,
    pub attention_mode: AttentionMode,
    pub attention_thresholds: attention::Thresholds,
    /// When set, run the attention model during verification only on frames scoring at
    /// least this threshold (keeps non-matching frames free of extra inference cost).
    pub attention_min_score: Option<f32>,
    /// Always run the attention model on usable lit frames (used by `ryface test` and
    /// `ryface enroll` so live eye/gaze readings are always visible).
    pub always_measure_attention: bool,
}

pub fn frame_image(f: &Frame) -> Image {
    match &f.rgb {
        Some(rgb) => Image {
            width: f.width,
            height: f.height,
            channels: 3,
            data: rgb.clone(),
        },
        None => Image {
            width: f.width,
            height: f.height,
            channels: 1,
            data: f.luma.clone(),
        },
    }
}

impl Tracker {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
            prev: None,
            limits: Limits::default(),
            reject_multiple: false,
            attention_mode: AttentionMode::Off,
            attention_thresholds: attention::effective(&crate::Config::defaults().attention, true),
            attention_min_score: None,
            always_measure_attention: false,
        }
    }

    /// Analyses one frame. `templates` empty = no matching (enrolment, preview).
    pub fn observe<'a>(
        &mut self,
        engine: &Engine,
        frame: &Frame,
        templates: impl IntoIterator<Item = &'a [f32]>,
    ) -> Observation {
        let entries: Vec<(&[f32], Option<attention::Baseline>)> =
            templates.into_iter().map(|e| (e, None)).collect();
        self.observe_entries(engine, frame, &entries)
    }

    /// Analyses one frame against templates paired with their optional enrolled attention
    /// baselines.
    pub fn observe_entries(
        &mut self,
        engine: &Engine,
        frame: &Frame,
        templates: &[(&[f32], Option<attention::Baseline>)],
    ) -> Observation {
        let img = frame_image(frame);
        let prev = self.prev.take();
        let mut obs = Observation {
            sequence: frame.sequence,
            t_ms: self.start.elapsed().as_millis() as u64,
            light: Light::Unknown,
            faces: 0,
            face: None,
            reject: None,
            quality: None,
            metrics: None,
            score: None,
            liveness: None,
            attention: None,
            eyes: None,
            gaze: None,
            embedding: None,
            detect_ms: 0.0,
            embed_ms: 0.0,
            attention_ms: 0.0,
        };
        let t = Instant::now();
        let faces = engine.detector.detect(&img).unwrap_or_default();
        obs.detect_ms = t.elapsed().as_secs_f32() * 1000.0;
        obs.faces = faces.len();
        // Pair with the previous frame when it is the immediate predecessor.
        let partner = prev.as_ref().filter(|(seq, p)| {
            seq.wrapping_add(1) == frame.sequence && p.width == img.width && p.height == img.height
        });
        // Use the largest face for the lit/unlit judgement even if quality fails later.
        let biggest = faces
            .iter()
            .max_by(|a, b| a.area().total_cmp(&b.area()))
            .copied();
        if let (Some(f), Some((_, p))) = (biggest, partner) {
            let [x, y, w, h] = f.bbox;
            let here = img.mean_in(x + w * 0.25, y + h * 0.25, w * 0.5, h * 0.5);
            let there = p.mean_in(x + w * 0.25, y + h * 0.25, w * 0.5, h * 0.5);
            let ratio = (here + 4.0) / (there + 4.0);
            obs.light = if ratio > 1.05 {
                Light::Lit
            } else if ratio < 1.0 / 1.05 {
                Light::Unlit
            } else {
                Light::Unknown
            };
            obs.liveness = Some(if obs.light == Light::Unlit {
                liveness::sample(p, &img, &f)
            } else {
                liveness::sample(&img, p, &f)
            });
        }
        match quality::assess(&img, &faces, &self.limits, self.reject_multiple) {
            Err((r, m)) => {
                obs.reject = Some(r);
                obs.metrics = m;
            }
            Ok((face, q)) => {
                obs.metrics = Some(q);
                obs.face = Some(FaceBox::from(&face));
                obs.quality = Some(q);
                // Unlit frames are poor for recognition: embed lit/unknown ones only.
                if obs.light != Light::Unlit {
                    let mut matched_baseline: Option<attention::Baseline> = None;
                    let t = Instant::now();
                    if let Ok(e) = engine.embedder.embed(&align_face(&img, &face.landmarks)) {
                        if let Some((s, base)) = crate::matcher::best_match(&e, templates) {
                            obs.score = Some(s);
                            matched_baseline = base;
                        }
                        obs.embedding = Some(e);
                    }
                    obs.embed_ms = t.elapsed().as_secs_f32() * 1000.0;

                    let score_qualifies = match self.attention_min_score {
                        Some(min_s) => obs.score.is_some_and(|s| s >= min_s),
                        None => true,
                    };
                    let run_attention = self.always_measure_attention
                        || (self.attention_mode != AttentionMode::Off && score_qualifies);
                    if run_attention {
                        let ta = Instant::now();
                        if let Ok(iris) = engine.iris()
                            && let Ok(eyes) = iris.inspect(&img, &face)
                        {
                            let base = matched_baseline
                                .map(attention::Baseline::sanitised)
                                .unwrap_or_default();
                            let eyes_ok =
                                eyes.min_openness() >= self.attention_thresholds.min_eyes_open;
                            let yaw_ok = (q.yaw - base.head_yaw).abs()
                                <= self.attention_thresholds.max_head_yaw;
                            // During verification, skip the gaze network if eyes are already
                            // closed or head is already turned away.
                            let need_gaze = self.always_measure_attention
                                || (self.attention_mode == AttentionMode::Gaze
                                    && eyes_ok
                                    && yaw_ok);
                            let gaze = if need_gaze {
                                engine.gaze().ok().and_then(|g| {
                                    g.estimate(
                                        &img,
                                        &face,
                                        q.yaw * attention::YAW_SCALE_DEG,
                                        q.pitch * attention::PITCH_SCALE_DEG,
                                    )
                                    .ok()
                                })
                            } else {
                                None
                            };
                            let sample = attention::evaluate(
                                self.attention_mode,
                                q.yaw,
                                &eyes,
                                gaze.as_ref(),
                                matched_baseline.as_ref(),
                                &self.attention_thresholds,
                            );
                            obs.attention = Some(sample);
                            obs.eyes = Some(eyes);
                            obs.gaze = gaze;
                        }
                        obs.attention_ms = ta.elapsed().as_secs_f32() * 1000.0;
                    }
                }
            }
        }
        if obs.face.is_none() {
            obs.face = biggest.as_ref().map(FaceBox::from);
        }
        self.prev = Some((frame.sequence, img));
        obs
    }
}

impl Default for Tracker {
    fn default() -> Self {
        Self::new()
    }
}

/// Parameters of one verification attempt.
#[derive(Debug, Clone, Copy)]
pub struct VerifyParams {
    pub timeout: Duration,
    pub threshold: f32,
    pub frames_required: usize,
    pub liveness: Thresholds,
    pub attention: AttentionMode,
}

/// Result of a verification attempt.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Outcome {
    pub decision: ryface_proto::Decision,
    /// Machine-readable reason for non-matches.
    pub reason: &'static str,
    pub best_score: Option<f32>,
    pub matched_frames: usize,
    pub frames: usize,
    pub liveness: Option<Verdict>,
    pub attention: Option<attention::Sample>,
    pub duration_ms: u64,
}

/// Accumulates observations into a decision.
#[derive(Debug)]
pub struct Verifier {
    params: VerifyParams,
    start: Instant,
    /// Matching frames that also passed attention (when enabled).
    matched: usize,
    /// Frames that matched identity regardless of attention (used for spoof detection
    /// and distinguishing inattention from a stranger).
    matched_identity: usize,
    frames: usize,
    best: Option<f32>,
    live_samples: Vec<Sample>,
    last_attention: Option<attention::Sample>,
    inattentive_reason: Option<&'static str>,
}

impl Verifier {
    pub fn new(params: VerifyParams) -> Self {
        Self {
            params,
            start: Instant::now(),
            matched: 0,
            matched_identity: 0,
            frames: 0,
            best: None,
            live_samples: Vec::new(),
            last_attention: None,
            inattentive_reason: None,
        }
    }

    fn outcome(&self, decision: ryface_proto::Decision, reason: &'static str) -> Outcome {
        Outcome {
            decision,
            reason,
            best_score: self.best,
            matched_frames: self.matched,
            frames: self.frames,
            liveness: liveness::judge(&self.live_samples, &self.params.liveness),
            attention: self.last_attention,
            duration_ms: self.start.elapsed().as_millis() as u64,
        }
    }

    /// Feeds one observation; returns a final outcome when decided.
    pub fn push(&mut self, o: &Observation) -> Option<Outcome> {
        use ryface_proto::Decision;
        self.frames += 1;
        if let Some(s) = o.score {
            self.best = Some(self.best.map_or(s, |b| b.max(s)));
            if s >= self.params.threshold {
                self.matched_identity += 1;
                if let Some(a) = o.attention {
                    self.last_attention = Some(a);
                }
                if self.params.attention == AttentionMode::Off {
                    self.matched += 1;
                } else {
                    match o.attention.map(|a| a.state) {
                        Some(AttentionState::Ok) => {
                            self.matched += 1;
                        }
                        Some(state) => {
                            // Inattentive frame restarts the consecutive attentive streak so
                            // scattered jitter frames while looking away cannot accumulate.
                            self.matched = 0;
                            self.inattentive_reason = Some(state.reason());
                        }
                        None => {
                            // Fail closed when attention was required but not measured
                            // (e.g. landmark runner error), without reporting a
                            // misleading `eyes_closed` hint.
                            self.matched = 0;
                        }
                    }
                }
            }
        }
        if self.params.attention == AttentionMode::Gaze && o.reject == Some(Reject::NotFrontal) {
            // Head turned beyond the quality gate breaks an attentive streak just like
            // `AttentionState::HeadTurned` does.
            self.matched = 0;
        }
        // Liveness only from frames whose face passed the quality gate.
        if let (Some(l), true) = (o.liveness, o.quality.is_some()) {
            self.live_samples.push(l);
        }
        if self.matched >= self.params.frames_required
            && let Some(v) = liveness::judge(&self.live_samples, &self.params.liveness)
            && v.live
        {
            return Some(self.outcome(Decision::Match, "match"));
        }
        // Matched face but flat or non-emitting surface after extra samples — reject as spoof
        // even if eyes appear closed on a printed photo.
        if self.matched_identity >= self.params.frames_required
            && let Some(v) = liveness::judge(&self.live_samples, &self.params.liveness)
            && !v.live
            && v.samples >= self.params.liveness.min_samples + 2
        {
            return Some(self.outcome(Decision::Spoof, self.liveness_reason()));
        }
        None
    }

    /// Why liveness failed. Consecutive frames are compared whether or not the camera
    /// alternates, so a camera whose emitter never lights still yields samples, with an IR
    /// response near 1: that is reported as `no_emitter_alternation`, like no samples at all.
    fn liveness_reason(&self) -> &'static str {
        match liveness::judge(&self.live_samples, &self.params.liveness) {
            Some(v) if v.response >= self.params.liveness.min_response => "liveness_failed",
            _ => "no_emitter_alternation",
        }
    }

    pub fn timed_out(&self) -> bool {
        self.start.elapsed() >= self.params.timeout
    }

    /// Final outcome at timeout.
    pub fn finish(&self) -> Outcome {
        use ryface_proto::Decision;
        if self.matched >= self.params.frames_required {
            let reason = self.liveness_reason();
            return self.outcome(Decision::Spoof, reason);
        }
        // Only classify as spoof or attention failure once identity reached
        // `frames_required`, so a single accidental frame above threshold cannot
        // act as an identity oracle or downgrade a non-live attempt.
        if self.matched_identity >= self.params.frames_required {
            let live =
                liveness::judge(&self.live_samples, &self.params.liveness).is_some_and(|v| v.live);
            if !live {
                let reason = self.liveness_reason();
                return self.outcome(Decision::Spoof, reason);
            }
            if let Some(reason) = self.inattentive_reason {
                return self.outcome(Decision::NoMatch, reason);
            }
        }
        let reason = if self.best.is_some() {
            "no_match"
        } else {
            "no_usable_face"
        };
        self.outcome(Decision::NoMatch, reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obs_att(
        score: Option<f32>,
        live: Option<Sample>,
        att: Option<AttentionState>,
    ) -> Observation {
        Observation {
            sequence: 0,
            t_ms: 0,
            light: Light::Lit,
            faces: 1,
            face: None,
            reject: None,
            metrics: None,
            quality: Some(Quality {
                eye_distance: 60.0,
                brightness: 100.0,
                sharpness: 30.0,
                yaw: 0.0,
                pitch: 0.0,
            }),
            score,
            liveness: live,
            attention: att.map(|state| attention::Sample {
                state,
                eyes_open: if state == AttentionState::EyesClosed {
                    0.12
                } else {
                    0.34
                },
                left_open: 0.34,
                right_open: 0.34,
                gaze_yaw_deg: Some(0.0),
                gaze_pitch_deg: Some(0.0),
                head_yaw: 0.0,
            }),
            eyes: None,
            gaze: None,
            embedding: None,
            detect_ms: 0.0,
            embed_ms: 0.0,
            attention_ms: 0.0,
        }
    }

    fn obs(score: Option<f32>, live: Option<Sample>) -> Observation {
        obs_att(score, live, None)
    }

    fn params() -> VerifyParams {
        VerifyParams {
            timeout: Duration::from_secs(4),
            threshold: 0.5,
            frames_required: 2,
            liveness: Thresholds::standard(),
            attention: AttentionMode::Off,
        }
    }

    fn gaze_params() -> VerifyParams {
        VerifyParams {
            attention: AttentionMode::Gaze,
            ..params()
        }
    }

    const LIVE: Sample = Sample {
        response: 1.5,
        relief: 1.3,
        curvature: 0.08,
    };
    const FLAT: Sample = Sample {
        response: 1.5,
        relief: 1.0,
        curvature: 0.01,
    };

    #[test]
    fn match_needs_score_and_liveness() {
        let mut v = Verifier::new(params());
        assert!(v.push(&obs(Some(0.7), Some(LIVE))).is_none());
        let out = v.push(&obs(Some(0.72), Some(LIVE))).expect("decided");
        assert_eq!(out.decision, ryface_proto::Decision::Match);
    }

    #[test]
    fn photo_is_rejected_as_spoof() {
        let mut v = Verifier::new(params());
        let mut out = None;
        for _ in 0..8 {
            if let Some(o) = v.push(&obs(Some(0.8), Some(FLAT))) {
                out = Some(o);
                break;
            }
        }
        assert_eq!(
            out.expect("decided").decision,
            ryface_proto::Decision::Spoof
        );
    }

    #[test]
    fn dark_emitter_is_reported_as_such() {
        // Steady camera, emitter never lit: lit and unlit frames look the same.
        let dark = Sample {
            response: 1.02,
            relief: 1.0,
            curvature: 0.05,
        };
        let decide = |s: Sample| {
            let mut v = Verifier::new(params());
            (0..8)
                .find_map(|_| v.push(&obs(Some(0.9), Some(s))))
                .expect("decided")
        };
        let out = decide(dark);
        assert_eq!(out.decision, ryface_proto::Decision::Spoof);
        assert_eq!(out.reason, "no_emitter_alternation");
        assert_eq!(decide(FLAT).reason, "liveness_failed");
    }

    #[test]
    fn no_liveness_no_match() {
        let mut v = Verifier::new(params());
        for _ in 0..5 {
            assert!(v.push(&obs(Some(0.9), None)).is_none());
        }
        let out = v.finish();
        assert_eq!(out.decision, ryface_proto::Decision::Spoof);
        assert_eq!(out.reason, "no_emitter_alternation");
    }

    #[test]
    fn stranger_is_no_match() {
        let mut v = Verifier::new(params());
        for _ in 0..5 {
            assert!(v.push(&obs(Some(0.2), Some(LIVE))).is_none());
        }
        assert_eq!(v.finish().decision, ryface_proto::Decision::NoMatch);
    }

    #[test]
    fn closed_eyes_block_match_and_report_reason() {
        let mut v = Verifier::new(gaze_params());
        for _ in 0..5 {
            assert!(
                v.push(&obs_att(
                    Some(0.85),
                    Some(LIVE),
                    Some(AttentionState::EyesClosed)
                ))
                .is_none()
            );
        }
        let out = v.finish();
        assert_eq!(out.decision, ryface_proto::Decision::NoMatch);
        assert_eq!(out.reason, "eyes_closed");
    }

    #[test]
    fn single_frame_match_does_not_report_attention_reason() {
        // Below `frames_required` (2), a single lucky frame must report `no_match` rather
        // than leaking an attention failure reason (identity oracle).
        let mut v = Verifier::new(gaze_params());
        assert!(
            v.push(&obs_att(
                Some(0.60),
                Some(LIVE),
                Some(AttentionState::EyesClosed)
            ))
            .is_none()
        );
        assert!(v.push(&obs(Some(0.20), Some(LIVE))).is_none());
        let out = v.finish();
        assert_eq!(out.decision, ryface_proto::Decision::NoMatch);
        assert_eq!(out.reason, "no_match");
    }

    #[test]
    fn missing_attention_fails_closed_without_match() {
        let mut v = Verifier::new(gaze_params());
        for _ in 0..5 {
            assert!(v.push(&obs_att(Some(0.95), Some(LIVE), None)).is_none());
        }
        let out = v.finish();
        assert_eq!(out.decision, ryface_proto::Decision::NoMatch);
        assert_eq!(out.reason, "no_match");
    }

    #[test]
    fn not_frontal_resets_gaze_streak() {
        let mut v = Verifier::new(gaze_params());
        assert!(
            v.push(&obs_att(Some(0.85), Some(LIVE), Some(AttentionState::Ok)))
                .is_none()
        );
        let mut turned = obs(None, None);
        turned.quality = None;
        turned.reject = Some(Reject::NotFrontal);
        assert!(v.push(&turned).is_none());
        // Needs two fresh consecutive attentive frames after turning away.
        assert!(
            v.push(&obs_att(Some(0.85), Some(LIVE), Some(AttentionState::Ok)))
                .is_none()
        );
        let out = v
            .push(&obs_att(Some(0.85), Some(LIVE), Some(AttentionState::Ok)))
            .expect("decided");
        assert_eq!(out.decision, ryface_proto::Decision::Match);
    }

    #[test]
    fn blink_restarts_run_then_recovers() {
        let mut v = Verifier::new(gaze_params());
        assert!(
            v.push(&obs_att(Some(0.85), Some(LIVE), Some(AttentionState::Ok)))
                .is_none()
        );
        // Blink resets the attentive streak.
        assert!(
            v.push(&obs_att(
                Some(0.85),
                Some(LIVE),
                Some(AttentionState::EyesClosed)
            ))
            .is_none()
        );
        // One open frame is not enough yet (needs 2 after reset).
        assert!(
            v.push(&obs_att(Some(0.85), Some(LIVE), Some(AttentionState::Ok)))
                .is_none()
        );
        let out = v
            .push(&obs_att(Some(0.85), Some(LIVE), Some(AttentionState::Ok)))
            .expect("decided");
        assert_eq!(out.decision, ryface_proto::Decision::Match);
    }

    #[test]
    fn looking_away_resets_streak_then_recovers() {
        let mut v = Verifier::new(gaze_params());
        assert!(
            v.push(&obs_att(Some(0.85), Some(LIVE), Some(AttentionState::Ok)))
                .is_none()
        );
        // Looking away restarts the streak so occasional boundary frames cannot accumulate.
        assert!(
            v.push(&obs_att(
                Some(0.85),
                Some(LIVE),
                Some(AttentionState::LookingAway)
            ))
            .is_none()
        );
        assert!(
            v.push(&obs_att(Some(0.85), Some(LIVE), Some(AttentionState::Ok)))
                .is_none()
        );
        let out = v
            .push(&obs_att(Some(0.85), Some(LIVE), Some(AttentionState::Ok)))
            .expect("decided");
        assert_eq!(out.decision, ryface_proto::Decision::Match);
    }

    #[test]
    fn sustained_looking_away_and_head_turned_fail_cleanly() {
        for (state, want) in [
            (AttentionState::LookingAway, "looking_away"),
            (AttentionState::HeadTurned, "head_turned"),
        ] {
            let mut v = Verifier::new(gaze_params());
            for _ in 0..5 {
                assert!(
                    v.push(&obs_att(Some(0.85), Some(LIVE), Some(state)))
                        .is_none()
                );
            }
            let out = v.finish();
            assert_eq!(out.decision, ryface_proto::Decision::NoMatch);
            assert_eq!(out.reason, want);
        }
    }

    #[test]
    fn flat_photo_with_closed_eyes_is_still_spoof() {
        let mut v = Verifier::new(gaze_params());
        let mut out = None;
        for _ in 0..8 {
            if let Some(o) = v.push(&obs_att(
                Some(0.85),
                Some(FLAT),
                Some(AttentionState::EyesClosed),
            )) {
                out = Some(o);
                break;
            }
        }
        assert_eq!(
            out.expect("decided").decision,
            ryface_proto::Decision::Spoof
        );
    }
}
