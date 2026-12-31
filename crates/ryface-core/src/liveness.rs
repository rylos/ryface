//! Physics-based liveness from the IR emitter (decision D-NOPHOTO: a photo must never
//! unlock).
//!
//! The camera alternates emitter-lit and unlit frames. For a surface with albedo `a`:
//! `unlit = a·ambient`, `lit = a·(ambient + E·cosθ/d²)`, so the ratio
//! `R = lit/unlit = 1 + E·cosθ/(d²·ambient)` cancels the albedo — the printed texture of a
//! photo disappears — and keeps only geometry. On a real face the nose (close, facing the
//! camera) returns much more than the outer cheeks (turned away); on a flat photo `R` is
//! almost uniform. Screens emit no IR at all, so a phone or monitor shows no face on the
//! IR node in the first place.

use ryface_vision::{Face, Image, align_face};

/// Liveness measurements from one lit/unlit pair.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct Sample {
    /// Mean lit/unlit ratio on the central face: how strongly the face returns the emitter.
    pub response: f32,
    /// Central (nose) ratio over outer-cheek ratio: 3-D relief. ~1 on a flat surface.
    pub relief: f32,
    /// Spread of the ratio map around its best-fitting plane, relative to its mean.
    pub curvature: f32,
}

/// Thresholds; calibrated on real faces and photo attacks (see docs/phase1/progress.md).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct Thresholds {
    pub min_response: f32,
    pub min_relief: f32,
    pub min_curvature: f32,
    /// Samples needed before a decision.
    pub min_samples: usize,
}

impl Thresholds {
    pub fn standard() -> Self {
        Self {
            min_response: 1.12,
            min_relief: 1.08,
            min_curvature: 0.035,
            min_samples: 2,
        }
    }

    pub fn strict() -> Self {
        Self {
            min_response: 1.18,
            min_relief: 1.12,
            min_curvature: 0.045,
            min_samples: 3,
        }
    }
}

/// Effective thresholds: the configured values (never below the built-in floor, which
/// the configuration loader enforces), raised further in `strict` mode.
pub fn effective(cfg: &crate::config::LivenessConfig, strict: bool) -> Thresholds {
    let base = if strict {
        Thresholds::strict()
    } else {
        Thresholds::standard()
    };
    Thresholds {
        min_response: base.min_response.max(cfg.min_response),
        min_relief: base.min_relief.max(cfg.min_relief),
        min_curvature: base.min_curvature.max(cfg.min_curvature),
        min_samples: base.min_samples,
    }
}

/// Regions of the 112×112 aligned template (x0, y0, x1, y1).
const NOSE: (usize, usize, usize, usize) = (46, 48, 66, 78);
const CHEEK_R: (usize, usize, usize, usize) = (14, 56, 30, 86);
const CHEEK_L: (usize, usize, usize, usize) = (82, 56, 98, 86);
const FACE: (usize, usize, usize, usize) = (20, 30, 92, 100);

fn crop_luma(c: &Image) -> Vec<f32> {
    c.data
        .chunks_exact(3)
        .map(|p| (p[0] as f32 + p[1] as f32 + p[2] as f32) / 3.0)
        .collect()
}

fn luma_crop(img: &Image, face: &Face) -> Vec<f32> {
    crop_luma(&align_face(img, &face.landmarks))
}

fn mean(map: &[f32], r: (usize, usize, usize, usize)) -> f32 {
    let (mut s, mut n) = (0f32, 0f32);
    for y in r.1..r.3 {
        for x in r.0..r.2 {
            s += map[y * 112 + x];
            n += 1.0;
        }
    }
    s / n.max(1.0)
}

/// Measures one lit/unlit pair. `face` was detected on the lit frame; the unlit frame is
/// the adjacent one (≈33 ms apart), cropped with the same landmarks.
pub fn sample(lit: &Image, unlit: &Image, face: &Face) -> Sample {
    sample_from_luma(&luma_crop(lit, face), &luma_crop(unlit, face))
}

/// Like [`sample`], reusing an already-aligned 112×112 RGB crop of the `lit` frame.
pub fn sample_with_lit_crop(lit_aligned: &Image, unlit: &Image, face: &Face) -> Sample {
    sample_from_luma(&crop_luma(lit_aligned), &luma_crop(unlit, face))
}

fn sample_from_luma(l: &[f32], u: &[f32]) -> Sample {
    // +4 keeps the ratio stable where the unlit frame is nearly black (dark room).
    let r: Vec<f32> = l
        .iter()
        .zip(u)
        .map(|(a, b)| (a + 4.0) / (b + 4.0))
        .collect();
    let nose = mean(&r, NOSE);
    let cheeks = (mean(&r, CHEEK_R) + mean(&r, CHEEK_L)) / 2.0;
    Sample {
        response: mean(&r, (40, 40, 72, 80)),
        relief: nose / cheeks.max(1e-3),
        curvature: plane_residual(&r, FACE),
    }
}

/// Least-squares plane fit z = a + b·x + c·y over a region; returns residual std / mean.
fn plane_residual(map: &[f32], reg: (usize, usize, usize, usize)) -> f32 {
    let (mut n, mut sx, mut sy, mut sz, mut sxx, mut syy, mut sxy, mut sxz, mut syz) =
        (0f64, 0f64, 0f64, 0f64, 0f64, 0f64, 0f64, 0f64, 0f64);
    for y in reg.1..reg.3 {
        for x in reg.0..reg.2 {
            let (xf, yf, z) = (x as f64, y as f64, map[y * 112 + x] as f64);
            n += 1.0;
            sx += xf;
            sy += yf;
            sz += z;
            sxx += xf * xf;
            syy += yf * yf;
            sxy += xf * yf;
            sxz += xf * z;
            syz += yf * z;
        }
    }
    // Solve the 3x3 normal equations with Cramer's rule.
    let m = [[n, sx, sy], [sx, sxx, sxy], [sy, sxy, syy]];
    let v = [sz, sxz, syz];
    let det3 = |a: [[f64; 3]; 3]| {
        a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1])
            - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
            + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0])
    };
    let d = det3(m);
    if d.abs() < 1e-9 {
        return 0.0;
    }
    let col = |i: usize| {
        let mut a = m;
        for r in 0..3 {
            a[r][i] = v[r];
        }
        det3(a) / d
    };
    let (a, b, c) = (col(0), col(1), col(2));
    let mean = sz / n;
    let mut ss = 0f64;
    for y in reg.1..reg.3 {
        for x in reg.0..reg.2 {
            let e = map[y * 112 + x] as f64 - (a + b * x as f64 + c * y as f64);
            ss += e * e;
        }
    }
    ((ss / n).sqrt() / mean.abs().max(1e-6)) as f32
}

/// Verdict over the samples collected in one attempt (medians, robust to one bad pair).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct Verdict {
    pub live: bool,
    pub samples: usize,
    pub response: f32,
    pub relief: f32,
    pub curvature: f32,
}

pub fn judge(samples: &[Sample], t: &Thresholds) -> Option<Verdict> {
    if samples.len() < t.min_samples {
        return None;
    }
    let med = |f: fn(&Sample) -> f32| {
        let mut v: Vec<f32> = samples.iter().map(f).collect();
        v.sort_by(f32::total_cmp);
        v[v.len() / 2]
    };
    let (response, relief, curvature) =
        (med(|s| s.response), med(|s| s.relief), med(|s| s.curvature));
    Some(Verdict {
        live: response >= t.min_response && relief >= t.min_relief && curvature >= t.min_curvature,
        samples: samples.len(),
        response,
        relief,
        curvature,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template_face() -> Face {
        // landmarks exactly on the template: identity alignment on a 112x112 image
        Face {
            bbox: [0.0, 0.0, 112.0, 112.0],
            landmarks: ryface_vision::align::TEMPLATE,
            score: 1.0,
        }
    }

    fn img(f: impl Fn(usize, usize) -> u8) -> Image {
        Image::grey(
            112,
            112,
            (0..112 * 112).map(|i| f(i % 112, i / 112)).collect(),
        )
        .expect("img")
    }

    #[test]
    fn flat_print_is_not_live() {
        // printed texture: albedo varies, emitter adds the same factor everywhere
        let albedo = |x: usize, y: usize| 0.5 + 0.4 * (((x * 7 + y * 13) % 17) as f32 / 17.0);
        let unlit = img(|x, y| (albedo(x, y) * 80.0) as u8);
        let lit = img(|x, y| (albedo(x, y) * 80.0 * 1.6) as u8);
        let s = sample(&lit, &unlit, &template_face());
        assert!(s.response > 1.4, "{s:?}");
        assert!((s.relief - 1.0).abs() < 0.05, "{s:?}");
        let v = judge(&[s, s], &Thresholds::standard()).expect("verdict");
        assert!(!v.live);
    }

    #[test]
    fn curved_surface_is_live() {
        // emitter contribution falls off towards the sides like a face turning away
        let unlit = img(|_, _| 60);
        let lit = img(|x, _| {
            let dx = (x as f32 - 56.0) / 56.0;
            (60.0 * (1.0 + 0.9 * (1.0 - dx * dx).max(0.0).powf(1.5))) as u8
        });
        let s = sample(&lit, &unlit, &template_face());
        let v = judge(&[s, s], &Thresholds::standard()).expect("verdict");
        assert!(v.live, "{v:?}");
    }

    #[test]
    fn needs_enough_samples() {
        let s = Sample {
            response: 2.0,
            relief: 2.0,
            curvature: 1.0,
        };
        assert!(judge(&[s], &Thresholds::standard()).is_none());
    }
}
