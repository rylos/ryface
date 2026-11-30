//! Face models embedded in the ryface binaries.
//!
//! Every model is compiled in with `include_bytes!` and checked against a pinned SHA-256 by
//! the build script. Nothing is downloaded at install or run time. Provenance and licenses:
//! `models/MODELS.md`.

/// A model and where it came from.
#[derive(Debug, Clone, Copy)]
pub struct Model {
    /// Stable identifier, stored next to enrolled templates.
    pub id: &'static str,
    pub bytes: &'static [u8],
    pub license: &'static str,
    pub source: &'static str,
}

/// YuNet face detector (OpenCV Zoo, 2023mar): boxes, five landmarks, scores.
pub const YUNET: Model = Model {
    id: "yunet-2023mar",
    bytes: include_bytes!("../../../models/face_detection_yunet_2023mar.onnx"),
    license: "MIT",
    source: "https://github.com/opencv/opencv_zoo/tree/main/models/face_detection_yunet",
};

/// SFace face recognizer (OpenCV Zoo, 2021dec): 128-d embeddings from 112×112 aligned crops.
pub const SFACE: Model = Model {
    id: "sface-2021dec",
    bytes: include_bytes!("../../../models/face_recognition_sface_2021dec.onnx"),
    license: "Apache-2.0",
    source: "https://github.com/opencv/opencv_zoo/tree/main/models/face_recognition_sface",
};

/// All embedded models.
pub const ALL: &[Model] = &[YUNET, SFACE];
