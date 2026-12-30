//! MediaPipe eye-contour landmark runner (eyes-open measurement).
//!
//! Loads `iris_landmark.tflite` and prunes the unused 5-point iris head before graph
//! optimisation so only the 71-point eye-contour branch runs on CPU.

use crate::image::Image;
use crate::yunet::Face;
use crate::{Error, Result, model_err};
use tract_tflite::prelude::*;

const MODEL: &str = "iris";
const INPUT_SIZE: usize = 64;
const CONTOUR_POINTS: usize = 71;
/// The first 16 contour landmarks outline the upper and lower eyelids.
const EYELID_POINTS: usize = 16;

/// Eyelid openness (height over width of the 16-point eyelid contour) for both eyes.
/// Closed eyes typically read ~0.08–0.20; open eyes ~0.25–0.40.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EyesReading {
    pub right_open: f32,
    pub left_open: f32,
}

impl EyesReading {
    /// The less open eye — catches both eyes closed as well as squinting/half-closed.
    /// Propagates `NaN` if either eye reading is `NaN` so callers fail safe.
    pub fn min_openness(&self) -> f32 {
        if self.right_open.is_nan() || self.left_open.is_nan() {
            f32::NAN
        } else {
            self.right_open.min(self.left_open)
        }
    }
}

pub struct IrisDetector {
    plan: Arc<TypedRunnableModel>,
}

impl std::fmt::Debug for IrisDetector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("IrisDetector")
    }
}

impl IrisDetector {
    pub fn new() -> Result<Self> {
        let mut model = tract_tflite::tflite()
            .model_for_read(&mut std::io::Cursor::new(ryface_models::IRIS.bytes))
            .map_err(model_err(MODEL))?;
        let contour_outlet = model
            .outputs
            .iter()
            .copied()
            .find(|outlet| {
                model
                    .outlet_fact(*outlet)
                    .ok()
                    .and_then(|f| f.shape.as_concrete().map(|s| s.iter().product::<usize>()))
                    == Some(CONTOUR_POINTS * 3)
            })
            .ok_or_else(|| Error::Model {
                model: MODEL,
                message: format!("expected 71x3 contour output, got {:?}", model.outputs),
            })?;
        // Prune the unused iris-rim head so tract drops its convolutions during optimisation.
        model
            .select_output_outlets(&[contour_outlet])
            .map_err(model_err(MODEL))?;
        let plan = model
            .into_optimized()
            .and_then(|m| m.into_runnable())
            .map_err(model_err(MODEL))?;
        Ok(Self { plan })
    }

    /// Measures eyelid openness of both eyes of `face` in `img`.
    pub fn inspect(&self, img: &Image, face: &Face) -> Result<EyesReading> {
        img.validate_buffer()?;
        let [re, le] = [face.landmarks[0], face.landmarks[1]];
        if !re[0].is_finite() || !re[1].is_finite() || !le[0].is_finite() || !le[1].is_finite() {
            return Err(Error::Image("non-finite eye landmarks".into()));
        }
        let dx = le[0] - re[0];
        let dy = le[1] - re[1];
        let iod = dx.hypot(dy).max(1.0);
        if !iod.is_finite() {
            return Err(Error::Image("non-finite inter-ocular distance".into()));
        }
        let angle = dy.atan2(dx);
        let right_open = self.eye_openness(img, re, angle, iod, false)?;
        let left_open = self.eye_openness(img, le, angle, iod, true)?;
        Ok(EyesReading {
            right_open,
            left_open,
        })
    }

    /// Crops a square 64×64 patch centred on `eye`, width = `iod` (inter-ocular distance),
    /// rotated so the eye line is horizontal. The left eye is horizontally mirrored so the
    /// model always sees the canonical eye orientation (outer corner on the left, inner
    /// corner on the right — matching MediaPipe).
    fn eye_openness(
        &self,
        img: &Image,
        eye: [f32; 2],
        angle: f32,
        iod: f32,
        mirror: bool,
    ) -> Result<f32> {
        let s = INPUT_SIZE as f32;
        let inv_scale = iod / s;
        let inv_255 = 1.0f32 / 255.0;
        let (sin_a, cos_a) = angle.sin_cos();
        // NHWC [1, 64, 64, 3], RGB normalised to [0, 1]; fill tensor buffer directly.
        let mut tensor =
            Tensor::zero::<f32>(&[1, INPUT_SIZE, INPUT_SIZE, 3]).map_err(model_err(MODEL))?;
        {
            let mut view = tensor.try_as_plain_ram_mut().map_err(model_err(MODEL))?;
            let input = view.as_slice_mut::<f32>().map_err(model_err(MODEL))?;
            for y in 0..INPUT_SIZE {
                let dy = (y as f32 - s * 0.5) * inv_scale;
                for x in 0..INPUT_SIZE {
                    let px = if mirror {
                        (INPUT_SIZE - 1 - x) as f32
                    } else {
                        x as f32
                    };
                    let dx = (px - s * 0.5) * inv_scale;
                    let sx = eye[0] + cos_a * dx - sin_a * dy;
                    let sy = eye[1] + sin_a * dx + cos_a * dy;
                    let p = img.sample_clamped(sx, sy);
                    let idx = (y * INPUT_SIZE + x) * 3;
                    input[idx] = p[0] * inv_255;
                    input[idx + 1] = p[1] * inv_255;
                    input[idx + 2] = p[2] * inv_255;
                }
            }
        }
        let out = self
            .plan
            .run(tvec!(tensor.into()))
            .map_err(model_err(MODEL))?;
        let Some(first) = out.first() else {
            return Err(Error::Model {
                model: MODEL,
                message: "missing contour output".into(),
            });
        };
        let contour_v = first.try_as_plain_ram().map_err(model_err(MODEL))?;
        let contour = contour_v.as_slice::<f32>().map_err(model_err(MODEL))?;
        eyelid_openness(contour)
    }
}

fn eyelid_openness(contour: &[f32]) -> Result<f32> {
    if contour.len() < EYELID_POINTS * 3 {
        return Err(Error::Model {
            model: MODEL,
            message: format!(
                "expected at least {} contour values, got {}",
                EYELID_POINTS * 3,
                contour.len()
            ),
        });
    }
    let (mut min_x, mut max_x) = (f32::INFINITY, f32::NEG_INFINITY);
    let (mut min_y, mut max_y) = (f32::INFINITY, f32::NEG_INFINITY);
    for k in 0..EYELID_POINTS {
        let x = contour[k * 3];
        let y = contour[k * 3 + 1];
        if !x.is_finite() || !y.is_finite() {
            return Err(Error::Model {
                model: MODEL,
                message: "non-finite landmark output".into(),
            });
        }
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    let openness = (max_y - min_y).max(0.0) / (max_x - min_x).max(1e-3);
    if !openness.is_finite() {
        return Err(Error::Model {
            model: MODEL,
            message: "non-finite landmark output".into(),
        });
    }
    Ok(openness)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eyelid_openness_rejects_short_or_nan_contours() {
        assert!(eyelid_openness(&[0.0; 12]).is_err());
        let mut pts = [0.0f32; EYELID_POINTS * 3];
        for k in 0..EYELID_POINTS {
            pts[k * 3] = 10.0;
            pts[k * 3 + 1] = 20.0;
        }
        pts[3] = 20.0;
        pts[4] = 23.0;
        assert!((eyelid_openness(&pts).expect("valid") - 0.3).abs() < 1e-5);
        // A single NaN landmark must fail safe rather than being ignored by f32::min/max.
        pts[6] = f32::NAN;
        assert!(eyelid_openness(&pts).is_err());
    }
}
