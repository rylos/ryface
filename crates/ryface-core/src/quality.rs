//! Frame and face quality gate: only well-exposed, sharp, frontal, large-enough faces are
//! matched or enrolled.

use ryface_vision::{Face, Image};

/// Why a face was not usable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reject {
    NoFace,
    TooFar,
    TooClose,
    TooDark,
    TooBright,
    Blurry,
    NotFrontal,
    MultipleFaces,
}

impl Reject {
    /// Short hint for UIs.
    pub fn hint(self) -> &'static str {
        match self {
            Reject::NoFace => "looking for your face",
            Reject::TooFar => "come closer",
            Reject::TooClose => "move back a little",
            Reject::TooDark => "too dark",
            Reject::TooBright => "too bright",
            Reject::Blurry => "hold still",
            Reject::NotFrontal => "look at the camera",
            Reject::MultipleFaces => "more than one face",
        }
    }
}

/// Measured quality of the chosen face.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct Quality {
    pub eye_distance: f32,
    pub brightness: f32,
    pub sharpness: f32,
    /// Horizontal head turn estimate, -1..1 (0 = frontal).
    pub yaw: f32,
    /// Vertical estimate, roughly -1..1 (0 = frontal).
    pub pitch: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub min_eye_distance: f32,
    pub max_eye_distance_ratio: f32,
    pub min_brightness: f32,
    pub max_brightness: f32,
    pub min_sharpness: f32,
    pub max_yaw: f32,
    pub max_pitch: f32,
}

impl From<&crate::config::QualityConfig> for Limits {
    fn from(q: &crate::config::QualityConfig) -> Self {
        Self {
            min_eye_distance: q.min_eye_distance,
            max_eye_distance_ratio: q.max_eye_distance_ratio,
            min_brightness: q.min_brightness,
            max_brightness: q.max_brightness,
            min_sharpness: q.min_sharpness,
            max_yaw: q.max_yaw,
            max_pitch: q.max_pitch,
        }
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            min_eye_distance: 28.0,
            max_eye_distance_ratio: 0.45,
            min_brightness: 25.0,
            max_brightness: 235.0,
            min_sharpness: 6.0,
            max_yaw: 0.45,
            max_pitch: 0.6,
        }
    }
}

/// Picks the largest face and checks it. `reject_multiple` refuses a second face of
/// similar size (someone looking over the shoulder).
pub fn assess(
    img: &Image,
    faces: &[Face],
    limits: &Limits,
    reject_multiple: bool,
) -> Result<(Face, Quality), (Reject, Option<Quality>)> {
    let mut sorted: Vec<&Face> = faces.iter().collect();
    sorted.sort_by(|a, b| b.area().total_cmp(&a.area()));
    let face = **sorted.first().ok_or((Reject::NoFace, None))?;
    // Measure everything first, so a rejected frame still reports its numbers.
    let [x, y, w, h] = face.bbox;
    let (yaw, pitch) = pose(&face);
    let q = Quality {
        eye_distance: face.eye_distance(),
        brightness: img.mean_in(x + w * 0.2, y + h * 0.2, w * 0.6, h * 0.6),
        sharpness: laplacian_std(img, x + w * 0.2, y + h * 0.2, w * 0.6, h * 0.6),
        yaw,
        pitch,
    };
    let reject = if reject_multiple && sorted.get(1).is_some_and(|f| f.area() > face.area() * 0.5) {
        Some(Reject::MultipleFaces)
    } else if q.eye_distance < limits.min_eye_distance {
        Some(Reject::TooFar)
    } else if q.eye_distance > img.width as f32 * limits.max_eye_distance_ratio {
        Some(Reject::TooClose)
    } else if q.brightness < limits.min_brightness {
        Some(Reject::TooDark)
    } else if q.brightness > limits.max_brightness {
        Some(Reject::TooBright)
    } else if q.sharpness < limits.min_sharpness {
        Some(Reject::Blurry)
    } else if yaw.abs() > limits.max_yaw || pitch.abs() > limits.max_pitch {
        Some(Reject::NotFrontal)
    } else {
        None
    };
    match reject {
        Some(r) => Err((r, Some(q))),
        None => Ok((face, q)),
    }
}

/// Yaw from the nose position between the eyes, pitch from nose height between the eye
/// line and the mouth line; both normalised.
pub fn pose(f: &Face) -> (f32, f32) {
    let [re, le, nose, rm, lm] = f.landmarks;
    let eye_mid = [(re[0] + le[0]) / 2.0, (re[1] + le[1]) / 2.0];
    let mouth_mid = [(rm[0] + lm[0]) / 2.0, (rm[1] + lm[1]) / 2.0];
    let eye_d = f.eye_distance().max(1.0);
    let yaw = (nose[0] - eye_mid[0]) / (eye_d / 2.0);
    let span = (mouth_mid[1] - eye_mid[1]).max(1.0);
    // nose sits ~45% of the way from eyes to mouth on a frontal face
    let pitch = ((nose[1] - eye_mid[1]) / span - 0.45) / 0.45;
    (yaw, pitch)
}

/// Standard deviation of the Laplacian over a region: a cheap sharpness measure.
fn laplacian_std(img: &Image, x: f32, y: f32, w: f32, h: f32) -> f32 {
    let x0 = (x.max(1.0) as i64).min(img.width as i64 - 2);
    let y0 = (y.max(1.0) as i64).min(img.height as i64 - 2);
    let x1 = ((x + w) as i64).clamp(x0 + 1, img.width as i64 - 1);
    let y1 = ((y + h) as i64).clamp(y0 + 1, img.height as i64 - 1);
    let l = |xx: i64, yy: i64| {
        let p = img.rgb_at(xx, yy);
        (p[0] + p[1] + p[2]) / 3.0
    };
    let (mut s, mut s2, mut n) = (0f64, 0f64, 0f64);
    for yy in y0..y1 {
        for xx in x0..x1 {
            let v =
                (4.0 * l(xx, yy) - l(xx - 1, yy) - l(xx + 1, yy) - l(xx, yy - 1) - l(xx, yy + 1))
                    as f64;
            s += v;
            s2 += v * v;
            n += 1.0;
        }
    }
    if n == 0.0 {
        return 0.0;
    }
    let mean = s / n;
    ((s2 / n - mean * mean).max(0.0)).sqrt() as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(nose_x: f32, scale: f32) -> Face {
        Face {
            bbox: [100.0, 100.0, 100.0 * scale, 120.0 * scale],
            landmarks: [
                [130.0, 140.0],
                [130.0 + 40.0 * scale, 140.0],
                [nose_x, 140.0 + 0.45 * 40.0],
                [135.0, 180.0],
                [165.0, 180.0],
            ],
            score: 0.9,
        }
    }

    #[test]
    fn pose_estimates() {
        let (yaw, pitch) = pose(&face(150.0, 1.0));
        assert!(yaw.abs() < 0.01 && pitch.abs() < 0.05, "{yaw} {pitch}");
        let (yaw, _) = pose(&face(165.0, 1.0));
        assert!(yaw > 0.7);
    }

    #[test]
    fn rejects_small_and_dark() {
        let img = Image::grey(480, 360, vec![10; 480 * 360]).expect("img");
        assert_eq!(
            assess(&img, &[face(150.0, 0.5)], &Limits::default(), false)
                .err()
                .map(|e| e.0),
            Some(Reject::TooFar)
        );
        assert_eq!(
            assess(&img, &[face(150.0, 1.0)], &Limits::default(), false)
                .err()
                .map(|e| e.0),
            Some(Reject::TooDark)
        );
        assert_eq!(
            assess(&img, &[], &Limits::default(), false)
                .err()
                .map(|e| e.0),
            Some(Reject::NoFace)
        );
    }
}
