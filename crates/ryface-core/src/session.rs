//! Frame-by-frame analysis shared by verification, enrolment and `ryface test`.

use crate::liveness::{self, Sample, Thresholds, Verdict};
use crate::quality::{self, Limits, Quality, Reject};
use ryface_camera::Frame;
use ryface_vision::{Detector, Embedder, Face, Image, align_face};
use std::time::{Duration, Instant};

/// The loaded models.
#[derive(Debug)]
pub struct Engine {
    pub detector: Detector,
    pub embedder: Embedder,
}

impl Engine {
    pub fn new() -> ryface_vision::Result<Self> {
        Ok(Self {
            detector: Detector::new()?,
            embedder: Embedder::new()?,
        })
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
    #[serde(skip)]
    pub embedding: Option<Vec<f32>>,
    pub detect_ms: f32,
    pub embed_ms: f32,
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
        }
    }

    /// Analyses one frame. `templates` empty = no matching (enrolment, preview).
    pub fn observe<'a>(
        &mut self,
        engine: &Engine,
        frame: &Frame,
        templates: impl IntoIterator<Item = &'a [f32]>,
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
            embedding: None,
            detect_ms: 0.0,
            embed_ms: 0.0,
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
                    let t = Instant::now();
                    if let Ok(e) = engine.embedder.embed(&align_face(&img, &face.landmarks)) {
                        obs.score = crate::matcher::best_score(&e, templates);
                        obs.embedding = Some(e);
                    }
                    obs.embed_ms = t.elapsed().as_secs_f32() * 1000.0;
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
    pub duration_ms: u64,
}

/// Accumulates observations into a decision.
#[derive(Debug)]
pub struct Verifier {
    params: VerifyParams,
    start: Instant,
    matched: usize,
    frames: usize,
    best: Option<f32>,
    live_samples: Vec<Sample>,
}

impl Verifier {
    pub fn new(params: VerifyParams) -> Self {
        Self {
            params,
            start: Instant::now(),
            matched: 0,
            frames: 0,
            best: None,
            live_samples: Vec::new(),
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
                self.matched += 1;
            }
        }
        // Liveness only from frames whose face passed the quality gate.
        if let (Some(l), true) = (o.liveness, o.quality.is_some()) {
            self.live_samples.push(l);
        }
        if self.matched >= self.params.frames_required {
            match liveness::judge(&self.live_samples, &self.params.liveness) {
                Some(v) if v.live => return Some(self.outcome(Decision::Match, "match")),
                // Matched face but flat or non-emitting surface after extra samples.
                Some(v) if v.samples >= self.params.liveness.min_samples + 2 => {
                    return Some(self.outcome(Decision::Spoof, self.liveness_reason()));
                }
                _ => {}
            }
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

    fn obs(score: Option<f32>, live: Option<Sample>) -> Observation {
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
            embedding: None,
            detect_ms: 0.0,
            embed_ms: 0.0,
        }
    }

    fn params() -> VerifyParams {
        VerifyParams {
            timeout: Duration::from_secs(4),
            threshold: 0.5,
            frames_required: 2,
            liveness: Thresholds::standard(),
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
}
