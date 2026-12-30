//! Prints observations from the live camera: `observe [seconds]`.
use ryface_camera::{Camera, OpenOptions};
use ryface_core::{Engine, Tracker};
use std::time::{Duration, Instant};

fn main() {
    let secs: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(4);
    let t = Instant::now();
    let engine = Engine::new().expect("models");
    eprintln!("models {:?}", t.elapsed());
    let mut cam = Camera::open(&OpenOptions::default()).expect("camera");
    let mut tr = Tracker::new();
    tr.always_measure_attention = true;
    tr.attention_mode = ryface_core::attention::AttentionMode::Gaze;
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        let (f, _) = cam.next(Duration::from_secs(2)).expect("frame");
        let o = tr.observe(&engine, &f, std::iter::empty());
        println!(
            "seq {:>4} faces {} light {:?} reject {:?} live {:?} att {:?} q {:?} det {:.0}ms emb {:.0}ms att {:.0}ms",
            o.sequence,
            o.faces,
            o.light,
            o.reject,
            o.liveness.map(|l| (l.response, l.relief, l.curvature)),
            o.attention.map(|a| {
                (
                    a.state,
                    a.eyes_open,
                    a.gaze_yaw_deg,
                    a.gaze_pitch_deg,
                    a.head_yaw,
                )
            }),
            o.quality.map(|q| (
                q.eye_distance as i32,
                q.brightness as i32,
                q.sharpness as i32,
                (q.yaw * 100.0) as i32
            )),
            o.detect_ms,
            o.embed_ms,
            o.attention_ms
        );
    }
}
