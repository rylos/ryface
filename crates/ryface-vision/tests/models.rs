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

#[cfg(feature = "ort")]
#[test]
fn ort_backend_matches_tract_embedding() {
    use tract_onnx::prelude::*;

    let img =
        Image::grey(200, 200, (0..200 * 200).map(|i| (i % 251) as u8).collect()).expect("img");
    let lm = [
        [80.0, 90.0],
        [120.0, 90.0],
        [100.0, 110.0],
        [85.0, 130.0],
        [115.0, 130.0],
    ];
    let aligned = align_face(&img, &lm);

    // Active backend (ORT)
    assert_eq!(ryface_vision::BACKEND, "onnxruntime-cpu");
    let ort_emb = Embedder::new()
        .expect("ort sface")
        .embed(&aligned)
        .expect("ort embed");

    // Reference tract embedding on identical aligned crop
    let s = ryface_vision::ALIGNED_SIZE as usize;
    let plan = tract_onnx::onnx()
        .model_for_read(&mut std::io::Cursor::new(ryface_models::SFACE.bytes))
        .and_then(|m| m.with_input_fact(0, f32::fact([1, 3, s, s]).into()))
        .and_then(|m| m.into_optimized())
        .and_then(|m| m.into_runnable())
        .expect("tract sface");
    let mut input = vec![0f32; 3 * s * s];
    for y in 0..s {
        for x in 0..s {
            let p = aligned.rgb_at(x as i64, y as i64);
            for c in 0..3 {
                input[c * s * s + y * s + x] = p[c];
            }
        }
    }
    let tensor = Tensor::from_shape(&[1, 3, s, s], &input).expect("tensor");
    let out = plan.run(tvec!(tensor.into())).expect("tract run");
    let view = out[0].try_as_plain_ram().expect("ram");
    let v = view.as_slice::<f32>().expect("slice");
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    let tract_emb: Vec<f32> = v.iter().map(|x| x / norm).collect();

    let sim = cosine(&ort_emb, &tract_emb);
    assert!(
        sim > 0.99999,
        "ORT vs tract cosine similarity too low: {sim}"
    );
}

#[cfg(feature = "ort")]
#[test]
fn ort_detector_runs_at_multiple_resolutions() {
    let det = Detector::new().expect("ort yunet");
    for (w, h) in [(640u32, 360u32), (480, 360), (360, 640)] {
        let img = Image::grey(w, h, vec![64; (w * h) as usize]).expect("img");
        assert!(det.detect(&img).expect("detect").is_empty());
    }
}
