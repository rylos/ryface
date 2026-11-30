//! Lists cameras and captures a few frames from the selected one.
//! `cargo run -p ryface-camera --example probe -- [selector] [frames]`

use ryface_camera::{Camera, OpenOptions, list};
use std::time::{Duration, Instant};

fn main() {
    for c in list() {
        println!(
            "{:<12} {:<4?} {:<28} {:<40} {:?}",
            c.path.display(),
            c.kind,
            c.card,
            c.stable_name(),
            c.preferred_mode()
        );
    }
    let mut args = std::env::args().skip(1);
    let selector = args
        .next()
        .unwrap_or_else(|| "auto".into())
        .parse()
        .expect("selector");
    let n: usize = args
        .next()
        .map(|s| s.parse().expect("frames"))
        .unwrap_or(30);
    let t0 = Instant::now();
    let mut cam = Camera::open(&OpenOptions {
        selector,
        ..Default::default()
    })
    .expect("open");
    println!(
        "opened {} {:?} in {:?}",
        cam.info.path.display(),
        cam.format(),
        t0.elapsed()
    );
    for i in 0..n {
        let (f, ill) = cam.next(Duration::from_secs(2)).expect("frame");
        println!(
            "{i:>3} t={:>6.0?} seq={:<5} mean={:>6.1} {:?}",
            t0.elapsed(),
            f.sequence,
            f.mean(),
            ill
        );
    }
}
