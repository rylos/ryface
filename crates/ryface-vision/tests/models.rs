//! Runs the embedded models end to end on synthetic input. Real-face accuracy is checked
//! against OpenCV's reference implementation with `examples/compare.rs` (not in CI: no
//! face photos in the repository).

use ryface_vision::{Detector, Embedder, Image, align_face, cosine};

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
