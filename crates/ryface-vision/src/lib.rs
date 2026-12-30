//! Image operations and model runners of ryface, CPU only (decision D-COMPUTE), on the
//! pure-Rust tract inference engine.

pub mod align;
pub mod gaze;
pub mod image;
pub mod iris;
pub mod sface;
pub mod yunet;

pub use align::{ALIGNED_SIZE, align_face};
pub use gaze::{GazeEstimator, GazeReading};
pub use image::Image;
pub use iris::{EyesReading, IrisDetector};
pub use sface::Embedder;
pub use yunet::{Detector, Face};

/// Errors of the vision layer.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("model {model}: {message}")]
    Model {
        model: &'static str,
        message: String,
    },
    #[error("invalid image: {0}")]
    Image(String),
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn model_err(model: &'static str) -> impl Fn(tract_onnx::prelude::TractError) -> Error {
    move |e| Error::Model {
        model,
        message: format!("{e:#}"),
    }
}

/// Cosine similarity of two L2-normalised embeddings.
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
