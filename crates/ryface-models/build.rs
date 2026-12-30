//! Refuses to build when an embedded model does not match its pinned SHA-256, so a
//! corrupted checkout or a swapped file can never end up in a binary.

use sha2::{Digest, Sha256};
use std::path::Path;

const MODELS: &[(&str, &str)] = &[
    (
        "face_detection_yunet_2023mar.onnx",
        "8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4",
    ),
    (
        "face_recognition_sface_2021dec.onnx",
        "0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79",
    ),
    (
        "iris_landmark.tflite",
        "d1744d2a09c25f501d39eba4faff47e53ecca8852c5ce19bce8eeac39357521f",
    ),
    (
        "gaze_estimation_adas_0002.onnx",
        "e6bde9fde3db47e8bab4a32e32e94932e6d1dcf8861ff6854dbe50456b72a4b6",
    ),
];

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models");
    for (name, want) in MODELS {
        let path = dir.join(name);
        println!("cargo::rerun-if-changed={}", path.display());
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let got = format!("{:x}", Sha256::digest(&bytes));
        assert_eq!(&got, want, "{name}: SHA-256 mismatch, refusing to embed");
    }
}
