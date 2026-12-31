//! YuNet face detector (same pre- and post-processing as OpenCV's `FaceDetectorYN`).

use crate::image::Image;
use crate::{Result, model_err};
use std::collections::HashMap;
use std::sync::Mutex;
use tract_onnx::prelude::*;

/// A detected face in image coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Face {
    /// x, y, width, height.
    pub bbox: [f32; 4],
    /// Right eye, left eye, nose tip, right mouth corner, left mouth corner.
    pub landmarks: [[f32; 2]; 5],
    pub score: f32,
}

impl Face {
    pub fn area(&self) -> f32 {
        self.bbox[2] * self.bbox[3]
    }

    /// Distance between the eyes in pixels, a robust size measure.
    pub fn eye_distance(&self) -> f32 {
        let [r, l] = [self.landmarks[0], self.landmarks[1]];
        ((r[0] - l[0]).powi(2) + (r[1] - l[1]).powi(2)).sqrt()
    }
}

type Plan = TypedRunnableModel;

/// YuNet detector; optimised plans are cached per input size.
pub struct Detector {
    model: InferenceModel,
    plans: Mutex<HashMap<(usize, usize), Arc<Plan>>>,
    pub score_threshold: f32,
    pub nms_threshold: f32,
}

impl std::fmt::Debug for Detector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Detector")
            .field("score_threshold", &self.score_threshold)
            .finish()
    }
}

const MODEL: &str = "yunet";
const STRIDES: [usize; 3] = [8, 16, 32];

impl Detector {
    pub fn new() -> Result<Self> {
        // The 2023mar export records 640x640 shapes for every tensor; drop them so the
        // plan can be built for the camera's own resolution.
        let model = tract_onnx::onnx()
            .with_ignore_value_info(true)
            .with_ignore_output_shapes(true)
            .model_for_read(&mut std::io::Cursor::new(ryface_models::YUNET.bytes))
            .map_err(model_err(MODEL))?;
        Ok(Self {
            model,
            plans: Mutex::new(HashMap::new()),
            score_threshold: 0.8,
            nms_threshold: 0.3,
        })
    }

    fn plan(&self, w: usize, h: usize) -> Result<Arc<Plan>> {
        let mut plans = self.plans.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(p) = plans.get(&(w, h)) {
            return Ok(p.clone());
        }
        let plan = self
            .model
            .clone()
            .with_input_fact(0, f32::fact([1, 3, h, w]).into())
            .and_then(|m| m.into_optimized())
            .and_then(|m| m.into_runnable())
            .map_err(model_err(MODEL))?;
        plans.insert((w, h), plan.clone());
        Ok(plan)
    }

    /// Pre-builds and caches the optimised plan for a `width`×`height` frame so the first
    /// `detect` call does not pay for graph optimisation.
    pub fn warm(&self, width: u32, height: u32) -> Result<()> {
        if width == 0 || height == 0 {
            return Ok(());
        }
        let pw = ((width as usize).saturating_sub(1) / 32 + 1) * 32;
        let ph = ((height as usize).saturating_sub(1) / 32 + 1) * 32;
        let _ = self.plan(pw, ph)?;
        Ok(())
    }

    /// Detects faces, best score first.
    pub fn detect(&self, img: &Image) -> Result<Vec<Face>> {
        let (w, h) = (img.width as usize, img.height as usize);
        let pw = (w.saturating_sub(1) / 32 + 1) * 32;
        let ph = (h.saturating_sub(1) / 32 + 1) * 32;
        let input = pack_input(img, pw, ph);
        let tensor = Tensor::from_shape(&[1, 3, ph, pw], &input).map_err(model_err(MODEL))?;
        let out = self
            .plan(pw, ph)?
            .run(tvec!(tensor.into()))
            .map_err(model_err(MODEL))?;
        if out.len() != 12 {
            return Err(crate::Error::Model {
                model: MODEL,
                message: format!("expected 12 outputs, got {}", out.len()),
            });
        }
        let view = |i: usize| -> Result<Vec<f32>> {
            let v = out[i].try_as_plain_ram().map_err(model_err(MODEL))?;
            Ok(v.as_slice::<f32>().map_err(model_err(MODEL))?.to_vec())
        };
        let mut faces = Vec::new();
        for (si, &stride) in STRIDES.iter().enumerate() {
            let (cols, rows) = (pw / stride, ph / stride);
            let (cls, obj, bbox, kps) = (view(si)?, view(si + 3)?, view(si + 6)?, view(si + 9)?);
            if cls.len() < cols * rows
                || bbox.len() < cols * rows * 4
                || kps.len() < cols * rows * 10
            {
                return Err(crate::Error::Model {
                    model: MODEL,
                    message: "unexpected output size".into(),
                });
            }
            for r in 0..rows {
                for c in 0..cols {
                    let i = r * cols + c;
                    let score = (cls[i].clamp(0.0, 1.0) * obj[i].clamp(0.0, 1.0)).sqrt();
                    if score < self.score_threshold {
                        continue;
                    }
                    let s = stride as f32;
                    let cx = (c as f32 + bbox[i * 4]) * s;
                    let cy = (r as f32 + bbox[i * 4 + 1]) * s;
                    let bw = bbox[i * 4 + 2].exp() * s;
                    let bh = bbox[i * 4 + 3].exp() * s;
                    let mut lm = [[0f32; 2]; 5];
                    for (n, p) in lm.iter_mut().enumerate() {
                        *p = [
                            (kps[i * 10 + 2 * n] + c as f32) * s,
                            (kps[i * 10 + 2 * n + 1] + r as f32) * s,
                        ];
                    }
                    faces.push(Face {
                        bbox: [cx - bw / 2.0, cy - bh / 2.0, bw, bh],
                        landmarks: lm,
                        score,
                    });
                }
            }
        }
        Ok(nms(faces, self.nms_threshold))
    }
}

/// Packs an image into BGR NCHW f32 planes (0..255) padded with zeros to `pw`×`ph`.
fn pack_input(img: &Image, pw: usize, ph: usize) -> Vec<f32> {
    let (w, h) = (img.width as usize, img.height as usize);
    let plane = pw * ph;
    let mut input = vec![0f32; 3 * plane];
    if img.channels == 1 {
        for y in 0..h {
            let src = &img.data[y * w..y * w + w];
            let dst = &mut input[y * pw..y * pw + w];
            for (d, &s) in dst.iter_mut().zip(src) {
                *d = s as f32;
            }
        }
        input.copy_within(0..plane, plane);
        input.copy_within(0..plane, 2 * plane);
    } else {
        for y in 0..h {
            let src = &img.data[y * w * 3..(y * w + w) * 3];
            let base = y * pw;
            for (x, p) in src.chunks_exact(3).enumerate() {
                let o = base + x;
                input[o] = p[2] as f32;
                input[plane + o] = p[1] as f32;
                input[2 * plane + o] = p[0] as f32;
            }
        }
    }
    input
}

fn iou(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let x1 = a[0].max(b[0]);
    let y1 = a[1].max(b[1]);
    let x2 = (a[0] + a[2]).min(b[0] + b[2]);
    let y2 = (a[1] + a[3]).min(b[1] + b[3]);
    let inter = (x2 - x1).max(0.0) * (y2 - y1).max(0.0);
    let union = a[2] * a[3] + b[2] * b[3] - inter;
    if union <= 0.0 { 0.0 } else { inter / union }
}

fn nms(mut faces: Vec<Face>, thr: f32) -> Vec<Face> {
    faces.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut keep: Vec<Face> = Vec::new();
    for f in faces {
        if keep.iter().all(|k| iou(&k.bbox, &f.bbox) <= thr) {
            keep.push(f);
        }
    }
    keep
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nms_drops_overlaps() {
        let f = |x: f32, s: f32| Face {
            bbox: [x, 0.0, 10.0, 10.0],
            landmarks: [[0.0; 2]; 5],
            score: s,
        };
        let out = nms(vec![f(0.0, 0.9), f(1.0, 0.95), f(50.0, 0.8)], 0.3);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].score, 0.95);
    }

    #[test]
    fn mono_input_matches_rgb() {
        let data: Vec<u8> = (0..10 * 6).map(|i| (i * 7) as u8).collect();
        let grey = Image::grey(10, 6, data.clone()).expect("grey");
        let rgb_data: Vec<u8> = data.iter().flat_map(|&v| [v, v, v]).collect();
        let rgb = Image::rgb(10, 6, rgb_data).expect("rgb");
        assert_eq!(pack_input(&grey, 32, 32), pack_input(&rgb, 32, 32));
    }
}
