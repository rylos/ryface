//! Intel Open Model Zoo `gaze-estimation-adas-0002` (Apache-2.0) 3-D gaze vector runner.
//!
//! Inputs: `left_eye_image` `[1, 3, 60, 60]` (subject's left eye, BGR 0..255),
//! `right_eye_image` `[1, 3, 60, 60]` (subject's right eye, BGR 0..255),
//! `head_pose_angles` `[1, 3]` (`[yaw_deg, pitch_deg, roll_deg]`, roll=0 after eye-line alignment).
//! Output: `gaze_vector` `[1, 3]` Cartesian vector `(x, y, z)` converted to `(yaw_deg, pitch_deg)`.

use crate::image::Image;
use crate::yunet::Face;
use crate::{Error, Result, model_err};
use tract_onnx::prelude::*;

const MODEL: &str = "gaze";
const EYE_SIZE: usize = 60;
/// Square eye crop width as a multiple of inter-ocular distance (`1.8 × eye_width ≈ 0.80 × iod`).
const CROP_IOD_RATIO: f32 = 0.80;

/// Estimated gaze direction in degrees (yaw: + viewer-right, pitch: + up / - down).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GazeReading {
    pub yaw_deg: f32,
    pub pitch_deg: f32,
}

pub struct GazeEstimator {
    plan: Arc<TypedRunnableModel>,
    left_idx: usize,
    right_idx: usize,
    head_idx: usize,
}

impl std::fmt::Debug for GazeEstimator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GazeEstimator")
    }
}

impl GazeEstimator {
    pub fn new() -> Result<Self> {
        let model = tract_onnx::onnx()
            .model_for_read(&mut std::io::Cursor::new(ryface_models::GAZE.bytes))
            .map_err(model_err(MODEL))?;
        if model.inputs.len() != 3 {
            return Err(Error::Model {
                model: MODEL,
                message: format!("expected 3 gaze model inputs, got {}", model.inputs.len()),
            });
        }
        let (mut left_idx, mut right_idx, mut head_idx) = (None, None, None);
        for (i, inp) in model.inputs.iter().enumerate() {
            match model.node(inp.node).name.as_str() {
                "left_eye_image" => left_idx = Some(i),
                "right_eye_image" => right_idx = Some(i),
                "head_pose_angles" => head_idx = Some(i),
                _ => {}
            }
        }
        let (Some(left_idx), Some(right_idx), Some(head_idx)) = (left_idx, right_idx, head_idx)
        else {
            return Err(Error::Model {
                model: MODEL,
                message: "missing expected gaze model inputs".into(),
            });
        };
        let plan = model
            .into_optimized()
            .and_then(|m| m.into_runnable())
            .map_err(model_err(MODEL))?;
        Ok(Self {
            plan,
            left_idx,
            right_idx,
            head_idx,
        })
    }

    /// Estimates gaze angles in degrees from `img`, `face`, and approximate head pose
    /// `(head_yaw_deg, head_pitch_deg)` (the eye crops are roll-aligned so roll = 0).
    pub fn estimate(
        &self,
        img: &Image,
        face: &Face,
        head_yaw_deg: f32,
        head_pitch_deg: f32,
    ) -> Result<GazeReading> {
        img.validate_buffer()?;
        if !head_yaw_deg.is_finite() || !head_pitch_deg.is_finite() {
            return Err(Error::Image("non-finite head pose angles".into()));
        }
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

        // OpenVINO naming: left_eye_image = subject's left eye (landmarks[1]),
        // right_eye_image = subject's right eye (landmarks[0]).
        let left_t = crop_eye_bgr(img, le, angle, iod)?;
        let right_t = crop_eye_bgr(img, re, angle, iod)?;
        let head_t = Tensor::from_shape(&[1, 3], &[head_yaw_deg, head_pitch_deg, 0.0f32])
            .map_err(model_err(MODEL))?;

        let mut slots: [Option<TValue>; 3] = [None, None, None];
        slots[self.left_idx] = Some(left_t.into());
        slots[self.right_idx] = Some(right_t.into());
        slots[self.head_idx] = Some(head_t.into());
        let inputs: TVec<TValue> = slots.into_iter().flatten().collect();

        let out = self.plan.run(inputs).map_err(model_err(MODEL))?;
        let Some(first) = out.first() else {
            return Err(Error::Model {
                model: MODEL,
                message: "missing gaze output".into(),
            });
        };
        let view = first.try_as_plain_ram().map_err(model_err(MODEL))?;
        let v = view.as_slice::<f32>().map_err(model_err(MODEL))?;
        gaze_from_vector(v)
    }
}

fn gaze_from_vector(v: &[f32]) -> Result<GazeReading> {
    if v.len() != 3 {
        return Err(Error::Model {
            model: MODEL,
            message: format!("expected 3-d gaze vector, got {}", v.len()),
        });
    }
    if !v[0].is_finite() || !v[1].is_finite() || !v[2].is_finite() {
        return Err(Error::Model {
            model: MODEL,
            message: "non-finite gaze output".into(),
        });
    }
    let norm = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if !norm.is_finite() || norm < 1e-6 {
        return Err(Error::Model {
            model: MODEL,
            message: "degenerate gaze vector".into(),
        });
    }
    let (gx, gy, gz) = (v[0] / norm, v[1] / norm, v[2] / norm);
    // Model coordinates: z < 0 toward camera, x right, y up. Using full atan2(-gz) preserves
    // the rear hemisphere (gz > 0 -> +-180 deg) instead of clamping it to 0 deg.
    let yaw_deg = gx.atan2(-gz).to_degrees();
    let pitch_deg = gy.atan2(-gz).to_degrees();
    if !yaw_deg.is_finite() || !pitch_deg.is_finite() {
        return Err(Error::Model {
            model: MODEL,
            message: "non-finite gaze output".into(),
        });
    }
    Ok(GazeReading { yaw_deg, pitch_deg })
}

fn crop_eye_bgr(img: &Image, eye: [f32; 2], angle: f32, iod: f32) -> Result<Tensor> {
    let s = EYE_SIZE;
    let plane = s * s;
    let half = s as f32 * 0.5;
    let inv_scale = (iod * CROP_IOD_RATIO) / (s as f32);
    let (sin_a, cos_a) = angle.sin_cos();
    // OpenVINO BGR planar 0..255; fill tensor buffer directly without intermediate Vec copy.
    let mut tensor = Tensor::zero::<f32>(&[1, 3, s, s]).map_err(model_err(MODEL))?;
    {
        let mut view = tensor.try_as_plain_ram_mut().map_err(model_err(MODEL))?;
        let data = view.as_slice_mut::<f32>().map_err(model_err(MODEL))?;
        for y in 0..s {
            let dy = (y as f32 - half) * inv_scale;
            for x in 0..s {
                let dx = (x as f32 - half) * inv_scale;
                let sx = eye[0] + cos_a * dx - sin_a * dy;
                let sy = eye[1] + sin_a * dx + cos_a * dy;
                let p = img.sample_clamped(sx, sy);
                let o = y * s + x;
                data[o] = p[2];
                data[plane + o] = p[1];
                data[2 * plane + o] = p[0];
            }
        }
    }
    Ok(tensor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaze_vector_rejects_nan_zero_and_rear_hemisphere() {
        // NaN in z must never be swallowed into (0, 0).
        assert!(gaze_from_vector(&[0.0, 0.0, f32::NAN]).is_err());
        assert!(gaze_from_vector(&[f32::INFINITY, 0.0, -1.0]).is_err());
        assert!(gaze_from_vector(&[0.0, 0.0, 0.0]).is_err());
        assert!(gaze_from_vector(&[0.0, -1.0]).is_err());

        // Forward vector (-z) is (0, 0).
        let fwd = gaze_from_vector(&[0.0, 0.0, -1.0]).expect("forward");
        assert!(fwd.yaw_deg.abs() < 1e-4 && fwd.pitch_deg.abs() < 1e-4);

        // Rear-pointing vector (+z) must report +-180 deg, not 0 deg.
        let back = gaze_from_vector(&[0.0, 0.0, 1.0]).expect("rear");
        assert!(back.yaw_deg.abs() > 170.0 && back.pitch_deg.abs() > 170.0);
    }
}
