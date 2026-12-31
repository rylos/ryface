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
    /// Previous frame: `(sequence, image, quality_passing_lit_face)`.
    prev: Option<(u32, Image, Option<Face>)>,
    pub limits: Limits,
    pub reject_multiple: bool,
}

impl Observation {
    /// Liveness sample from a quality-checked face: either detected on this frame, or on
    /// an emitter-off dark strobe frame paired with the immediate predecessor's
    /// quality-checked lit face.
    pub fn usable_liveness(&self) -> Option<Sample> {
        let sample = self.liveness?;
        if self.quality.is_some() || (self.light == Light::Unlit && self.faces == 0) {
            Some(sample)
        } else {
            None
        }
    }
}

/// True when `img` is a near-black frame lacking enough signal to contain any visible face.
///
/// Strobing IR cameras emit pitch-black frames (`mean ~ 0..1`, at most a few dozen hot/LED
/// pixels) on every emitter-off pulse. Requiring a small fixed-floor signal sum over pixels
/// above the sensor noise floor (`<= 8`) skips blank strobe frames in ~0.05 ms instead of
/// running YuNet (~30 ms), while never swallowing dimly lit real faces (so `quality::assess`
/// still reports `Reject::TooDark` even when `min_brightness` is calibrated high). On lit
/// frames the scan exits early within the first ~100 bright pixels (< 1 µs).
pub(crate) fn is_too_dark_for_face(img: &Image, limits: &Limits) -> bool {
    let d = limits.min_eye_distance.max(12.0);
    let b = limits.min_brightness.max(8.0);
    let thr = (limits.min_brightness * 0.5).clamp(4.0, 8.0) as u8;
    let min_sum = (0.5 * d * d * b).min(4_096.0) as u64;
    let mut sum = 0u64;
    if img.channels == 1 {
        for &v in &img.data {
            if v >= thr {
                sum += u64::from(v);
                if sum >= min_sum {
                    return false;
                }
            }
        }
    } else {
        let thr3 = u16::from(thr) * 3;
        let min_sum3 = min_sum * 3;
        for p in img.data.chunks_exact(3) {
            let s = u16::from(p[0]) + u16::from(p[1]) + u16::from(p[2]);
            if s >= thr3 {
                sum += u64::from(s);
                if sum >= min_sum3 {
                    return false;
                }
            }
        }
    }
    true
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
        self.observe_with(
            frame,
            |img| engine.detector.detect(img).unwrap_or_default(),
            |aligned| engine.embedder.embed(aligned).ok(),
            templates,
        )
    }

    pub(crate) fn observe_with<'a>(
        &mut self,
        frame: &Frame,
        detect: impl FnOnce(&Image) -> Vec<Face>,
        embed: impl FnOnce(&Image) -> Option<Vec<f32>>,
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
        // Pair with the previous frame when it is the immediate predecessor.
        let partner = prev.as_ref().filter(|(seq, p, _)| {
            seq.wrapping_add(1) == frame.sequence && p.width == img.width && p.height == img.height
        });
        // Fast path for emitter-off black strobe frames: skip YuNet and, if the immediate
        // predecessor had a quality-checked lit face, still compute the lit/unlit liveness
        // pair using that face's landmarks.
        if is_too_dark_for_face(&img, &self.limits) {
            obs.reject = Some(Reject::NoFace);
            if let Some((_, p, Some(pf))) = partner {
                let [x, y, w, h] = pf.bbox;
                let here = img.mean_in(x + w * 0.25, y + h * 0.25, w * 0.5, h * 0.5);
                let there = p.mean_in(x + w * 0.25, y + h * 0.25, w * 0.5, h * 0.5);
                let ratio = (here + 4.0) / (there + 4.0);
                if ratio < 1.0 / 1.05 {
                    obs.light = Light::Unlit;
                    obs.liveness = Some(liveness::sample(p, &img, pf));
                }
            }
            self.prev = Some((frame.sequence, img, None));
            return obs;
        }
        let t = Instant::now();
        let faces = detect(&img);
        obs.detect_ms = t.elapsed().as_secs_f32() * 1000.0;
        obs.faces = faces.len();
        // Use the largest face for the lit/unlit judgement even if quality fails later.
        let biggest = faces
            .iter()
            .max_by(|a, b| a.area().total_cmp(&b.area()))
            .copied();
        if let (Some(f), Some((_, p, _))) = (biggest, partner) {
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
        }
        let mut quality_lit_face = None;
        match quality::assess(&img, &faces, &self.limits, self.reject_multiple) {
            Err((r, m)) => {
                obs.reject = Some(r);
                obs.metrics = m;
                if let (Some(f), Some((_, p, _))) = (biggest, partner) {
                    obs.liveness = Some(if obs.light == Light::Unlit {
                        liveness::sample(p, &img, &f)
                    } else {
                        liveness::sample(&img, p, &f)
                    });
                }
            }
            Ok((face, q)) => {
                obs.metrics = Some(q);
                obs.face = Some(FaceBox::from(&face));
                obs.quality = Some(q);
                // Unlit frames are poor for recognition: embed lit/unknown ones only.
                if obs.light != Light::Unlit {
                    quality_lit_face = Some(face);
                    let aligned = align_face(&img, &face.landmarks);
                    if let Some((_, p, _)) = partner {
                        obs.liveness = Some(liveness::sample_with_lit_crop(&aligned, p, &face));
                    }
                    let t = Instant::now();
                    if let Some(e) = embed(&aligned) {
                        obs.score = crate::matcher::best_score(&e, templates);
                        obs.embedding = Some(e);
                    }
                    obs.embed_ms = t.elapsed().as_secs_f32() * 1000.0;
                } else if let Some((_, p, _)) = partner {
                    obs.liveness = Some(liveness::sample(p, &img, &face));
                }
            }
        }
        if obs.face.is_none() {
            obs.face = biggest.as_ref().map(FaceBox::from);
        }
        self.prev = Some((frame.sequence, img, quality_lit_face));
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
        // Liveness only from frames whose face passed the quality gate (including dark
        // strobe frames paired with the immediate predecessor's quality-checked lit face).
        if let Some(l) = o.usable_liveness() {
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

    fn synthetic_face() -> Face {
        // Scaled 112x112 template placed at (100, 80) in a 320x240 image.
        let mut lm = ryface_vision::align::TEMPLATE;
        for p in &mut lm {
            p[0] += 100.0;
            p[1] += 80.0;
        }
        Face {
            bbox: [100.0, 80.0, 112.0, 112.0],
            landmarks: lm,
            score: 0.99,
        }
    }

    fn curved_lit_frame(seq: u32) -> Frame {
        let (w, h) = (320u32, 240u32);
        let mut luma = vec![0u8; (w * h) as usize];
        for y in 80..192 {
            for x in 100..212 {
                let dx = (x as f32 - 156.0) / 56.0;
                let curve = 1.0 + 1.2 * (1.0 - dx * dx).max(0.0).powf(1.5);
                // Add crisp checker micro-texture so Laplacian sharpness easily passes.
                let tex = if (x + y) % 2 == 0 { 10.0 } else { -10.0 };
                luma[(y * w + x) as usize] = (60.0 * curve + tex).clamp(0.0, 255.0) as u8;
            }
        }
        Frame {
            width: w,
            height: h,
            luma,
            rgb: None,
            sequence: seq,
            timestamp: Duration::from_millis(u64::from(seq) * 67),
        }
    }

    fn flat_photo_frame(seq: u32) -> Frame {
        let (w, h) = (320u32, 240u32);
        let mut luma = vec![0u8; (w * h) as usize];
        for y in 80..192 {
            for x in 100..212 {
                let tex = if (x + y) % 2 == 0 { 12.0 } else { -12.0 };
                luma[(y * w + x) as usize] = (110.0 + tex) as u8;
            }
        }
        Frame {
            width: w,
            height: h,
            luma,
            rgb: None,
            sequence: seq,
            timestamp: Duration::from_millis(u64::from(seq) * 67),
        }
    }

    fn dark_strobe_frame(seq: u32) -> Frame {
        Frame {
            width: 320,
            height: 240,
            luma: vec![0u8; 320 * 240],
            rgb: None,
            sequence: seq,
            timestamp: Duration::from_millis(u64::from(seq) * 67),
        }
    }

    #[test]
    fn dark_strobe_skips_detector_and_matches_in_three_frames() {
        let mut tr = Tracker::new();
        let mut v = Verifier::new(params());
        let face = synthetic_face();
        let tpl = vec![1.0f32; 128];
        let mut detect_calls = 0usize;

        let frames = [
            curved_lit_frame(1),
            dark_strobe_frame(2),
            curved_lit_frame(3),
        ];
        let mut out = None;
        for (i, f) in frames.iter().enumerate() {
            let o = tr.observe_with(
                f,
                |_| {
                    detect_calls += 1;
                    vec![face]
                },
                |_| Some(tpl.clone()),
                [tpl.as_slice()],
            );
            if i == 1 {
                assert_eq!(o.detect_ms, 0.0);
                assert_eq!(o.faces, 0);
                assert_eq!(o.light, Light::Unlit);
                assert!(o.usable_liveness().is_some());
            }
            if let Some(d) = v.push(&o) {
                out = Some(d);
                break;
            }
        }
        assert_eq!(detect_calls, 2, "detector must be skipped on black strobe");
        let outcome = out.expect("should match on 3rd frame [Lit, Dark, Lit]");
        assert_eq!(outcome.decision, ryface_proto::Decision::Match);
        assert_eq!(outcome.frames, 3);
    }

    #[test]
    fn dark_strobe_after_rejected_face_does_not_emit_usable_liveness() {
        let mut tr = Tracker::new();
        // Tiny face fails TooFar quality gate.
        let mut tiny = synthetic_face();
        tiny.bbox = [100.0, 80.0, 20.0, 20.0];
        tiny.landmarks = [
            [105.0, 88.0],
            [113.0, 88.0],
            [109.0, 92.0],
            [106.0, 96.0],
            [112.0, 96.0],
        ];
        let o1 = tr.observe_with(
            &curved_lit_frame(1),
            |_| vec![tiny],
            |_| None,
            std::iter::empty(),
        );
        assert_eq!(o1.reject, Some(Reject::TooFar));
        let o2 = tr.observe_with(
            &dark_strobe_frame(2),
            |_| panic!("detector should not run on dark frame"),
            |_| None,
            std::iter::empty(),
        );
        assert!(o2.usable_liveness().is_none());
    }

    #[test]
    fn flat_photo_with_dark_strobe_is_still_spoof() {
        let mut tr = Tracker::new();
        let mut v = Verifier::new(params());
        let face = synthetic_face();
        let tpl = vec![1.0f32; 128];
        let mut out = None;
        for seq in 1..=12 {
            let f = if seq % 2 == 1 {
                flat_photo_frame(seq)
            } else {
                dark_strobe_frame(seq)
            };
            let o = tr.observe_with(&f, |_| vec![face], |_| Some(tpl.clone()), [tpl.as_slice()]);
            if let Some(d) = v.push(&o) {
                out = Some(d);
                break;
            }
        }
        let outcome = out.expect("decided");
        assert_eq!(outcome.decision, ryface_proto::Decision::Spoof);
    }

    #[test]
    fn small_bright_face_in_dark_room_is_not_skipped() {
        // 640x360 frame, pitch black except a 40x40 face patch at luma 40 (frame mean ~0.28).
        let (w, h) = (640usize, 360usize);
        let mut data = vec![0u8; w * h];
        for y in 150..190 {
            for x in 300..340 {
                data[y * w + x] = 40;
            }
        }
        let img = Image::grey(w as u32, h as u32, data).expect("img");
        assert!(!is_too_dark_for_face(&img, &Limits::default()));
        let black = Image::grey(w as u32, h as u32, vec![0; w * h]).expect("black");
        assert!(is_too_dark_for_face(&black, &Limits::default()));
        // A few dozen hot/LED pixels on an emitter-off strobe frame still count as dark.
        let mut noisy_black = vec![0u8; w * h];
        for px in noisy_black.iter_mut().take(80) {
            *px = 35;
        }
        let noisy_black = Image::grey(w as u32, h as u32, noisy_black).expect("noisy_black");
        assert!(is_too_dark_for_face(&noisy_black, &Limits::default()));
    }

    #[test]
    fn dim_face_below_high_min_brightness_reports_too_dark_not_no_face() {
        // High calibrated limits (e.g. calibrated in a bright room) + dim real face at luma 14:
        // must still reach YuNet so the user gets Reject::TooDark instead of Reject::NoFace.
        let (w, h) = (320u32, 240u32);
        let mut luma = vec![0u8; (w * h) as usize];
        for y in 80..192 {
            for x in 100..212 {
                luma[(y * w + x) as usize] = 14;
            }
        }
        let frame = Frame {
            width: w,
            height: h,
            luma,
            rgb: None,
            sequence: 1,
            timestamp: Duration::from_millis(67),
        };
        let mut tr = Tracker::new();
        tr.limits = Limits {
            min_brightness: 40.0,
            min_eye_distance: 32.0,
            ..Limits::default()
        };
        let mut detect_calls = 0usize;
        let obs = tr.observe_with(
            &frame,
            |_| {
                detect_calls += 1;
                vec![synthetic_face()]
            },
            |_| None,
            std::iter::empty(),
        );
        assert_eq!(detect_calls, 1);
        assert_eq!(obs.reject, Some(Reject::TooDark));
        assert!(obs.metrics.is_some());
    }
}
