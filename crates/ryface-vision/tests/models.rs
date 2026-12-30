//! Runs the embedded models end to end on synthetic input. Real-face accuracy is checked
//! against OpenCV's reference implementation with `examples/compare.rs` (not in CI: no
//! face photos in the repository).

use ryface_vision::{
    Detector, Embedder, Face, GazeEstimator, Image, IrisDetector, align_face, cosine,
};

fn synthetic_face() -> Face {
    Face {
        bbox: [100.0, 60.0, 120.0, 140.0],
        landmarks: [
            [135.0, 110.0],
            [185.0, 110.0],
            [160.0, 140.0],
            [140.0, 170.0],
            [180.0, 170.0],
        ],
        score: 0.99,
    }
}

#[test]
fn detector_finds_nothing_in_noise_and_flat_images() {
    let det = Detector::new().expect("yunet");
    let flat = Image::grey(480, 360, vec![90; 480 * 360]).expect("img");
    assert!(det.detect(&flat).expect("detect").is_empty());
    let mut seed = 1u32;
    let noise: Vec<u8> = (0..480 * 360)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        })
        .collect();
    let noise = Image::grey(480, 360, noise).expect("img");
    assert!(det.detect(&noise).expect("detect").is_empty());
}

#[test]
fn embedder_outputs_unit_vectors() {
    let emb = Embedder::new().expect("sface");
    let img =
        Image::grey(200, 200, (0..200 * 200).map(|i| (i % 251) as u8).collect()).expect("img");
    let lm = [
        [80.0, 90.0],
        [120.0, 90.0],
        [100.0, 110.0],
        [85.0, 130.0],
        [115.0, 130.0],
    ];
    let e = emb.embed(&align_face(&img, &lm)).expect("embed");
    assert_eq!(e.len(), 128);
    assert!((cosine(&e, &e) - 1.0).abs() < 1e-4);
}

#[test]
fn iris_detector_returns_finite_openness() {
    let det = IrisDetector::new().expect("iris");
    let img = Image::grey(320, 240, vec![128; 320 * 240]).expect("img");
    let r = det.inspect(&img, &synthetic_face()).expect("inspect");
    assert!(r.right_open.is_finite() && r.right_open >= 0.0);
    assert!(r.left_open.is_finite() && r.left_open >= 0.0);
    assert_eq!(r.min_openness(), r.right_open.min(r.left_open));
}

#[test]
fn gaze_estimator_returns_finite_angles() {
    let est = GazeEstimator::new().expect("gaze");
    let img = Image::grey(320, 240, vec![128; 320 * 240]).expect("img");
    let r = est
        .estimate(&img, &synthetic_face(), 0.0, 0.0)
        .expect("estimate");
    assert!(r.yaw_deg.is_finite() && r.pitch_deg.is_finite());
    assert!(r.yaw_deg.abs() < 90.0 && r.pitch_deg.abs() < 90.0);
}

#[test]
fn attention_runners_reject_malformed_inputs_without_panicking() {
    let iris = IrisDetector::new().expect("iris");
    let gaze = GazeEstimator::new().expect("gaze");
    let img = Image::grey(64, 64, vec![128; 64 * 64]).expect("img");
    let mut bad_face = synthetic_face();
    bad_face.landmarks[0] = [f32::NAN, 10.0];
    assert!(iris.inspect(&img, &bad_face).is_err());
    assert!(gaze.estimate(&img, &bad_face, 0.0, 0.0).is_err());
    assert!(
        gaze.estimate(&img, &synthetic_face(), f32::NAN, 0.0)
            .is_err()
    );

    let short = Image {
        width: 64,
        height: 64,
        channels: 1,
        data: Vec::new(),
    };
    assert!(iris.inspect(&short, &synthetic_face()).is_err());
    assert!(gaze.estimate(&short, &synthetic_face(), 0.0, 0.0).is_err());
}
