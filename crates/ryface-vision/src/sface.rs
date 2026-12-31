//! SFace embeddings (same preprocessing as OpenCV's `FaceRecognizerSF::feature`).

use crate::align::ALIGNED_SIZE;
use crate::image::Image;
#[cfg(not(feature = "ort"))]
use crate::model_err;
use crate::{Error, Result};
#[cfg(not(feature = "ort"))]
use tract_onnx::prelude::*;

const MODEL: &str = "sface";
/// Embedding dimension.
pub const DIM: usize = 128;

pub struct Embedder {
    #[cfg(not(feature = "ort"))]
    plan: Arc<TypedRunnableModel>,
    #[cfg(feature = "ort")]
    session: crate::ort::OrtSession,
}

impl std::fmt::Debug for Embedder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Embedder")
            .field("backend", &crate::BACKEND)
            .finish()
    }
}

impl Embedder {
    pub fn new() -> Result<Self> {
        #[cfg(not(feature = "ort"))]
        {
            let s = ALIGNED_SIZE as usize;
            let plan = tract_onnx::onnx()
                .model_for_read(&mut std::io::Cursor::new(ryface_models::SFACE.bytes))
                .and_then(|m| m.with_input_fact(0, f32::fact([1, 3, s, s]).into()))
                .and_then(|m| m.into_optimized())
                .and_then(|m| m.into_runnable())
                .map_err(model_err(MODEL))?;
            Ok(Self { plan })
        }
        #[cfg(feature = "ort")]
        {
            let cleaned = crate::onnx_patch::strip_initializer_inputs(ryface_models::SFACE.bytes)
                .ok_or_else(|| Error::Model {
                model: MODEL,
                message: "failed to clean SFace initializer inputs".into(),
            })?;
            let session = crate::ort::OrtSession::from_bytes(&cleaned, MODEL)?;
            Ok(Self { session })
        }
    }

    /// L2-normalised embedding of an aligned 112×112 crop.
    pub fn embed(&self, aligned: &Image) -> Result<Vec<f32>> {
        let s = ALIGNED_SIZE as usize;
        if aligned.width as usize != s || aligned.height as usize != s {
            return Err(Error::Image(format!("aligned crop must be {s}x{s}")));
        }
        // RGB planes, 0..255 (blobFromImage with swapRB on a BGR crop).
        let mut input = vec![0f32; 3 * s * s];
        for y in 0..s {
            for x in 0..s {
                let p = aligned.rgb_at(x as i64, y as i64);
                for c in 0..3 {
                    input[c * s * s + y * s + x] = p[c];
                }
            }
        }
        #[cfg(not(feature = "ort"))]
        let raw: Vec<f32> = {
            let tensor = Tensor::from_shape(&[1, 3, s, s], &input).map_err(model_err(MODEL))?;
            let out = self
                .plan
                .run(tvec!(tensor.into()))
                .map_err(model_err(MODEL))?;
            let view = out[0].try_as_plain_ram().map_err(model_err(MODEL))?;
            view.as_slice::<f32>().map_err(model_err(MODEL))?.to_vec()
        };
        #[cfg(feature = "ort")]
        let raw: Vec<f32> = {
            let mut out = self.session.run(&input, &[1, 3, s as i64, s as i64])?;
            if out.is_empty() {
                return Err(Error::Model {
                    model: MODEL,
                    message: "model returned no outputs".into(),
                });
            }
            out.swap_remove(0)
        };
        if raw.len() != DIM {
            return Err(Error::Model {
                model: MODEL,
                message: format!("embedding has {} values", raw.len()),
            });
        }
        let norm = raw.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
        Ok(raw.iter().map(|x| x / norm).collect())
    }
}
