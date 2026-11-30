//! Face alignment: similarity transform from five landmarks to the canonical 112×112
//! template used by ArcFace-style recognizers (and by OpenCV's `FaceRecognizerSF::alignCrop`).

use crate::image::Image;

pub const ALIGNED_SIZE: u32 = 112;

/// Template positions of right eye, left eye, nose tip, right and left mouth corner
/// (image coordinates, subject's right = viewer's left).
pub const TEMPLATE: [[f32; 2]; 5] = [
    [38.2946, 51.6963],
    [73.5318, 51.5014],
    [56.0252, 71.7366],
    [41.5493, 92.3655],
    [70.7299, 92.2041],
];

/// 2×3 affine matrix `[a, -b, tx; b, a, ty]` of a similarity transform.
pub type Similarity = [[f32; 3]; 2];

/// Least-squares similarity transform (Umeyama, no reflection) mapping `src` onto `dst`.
pub fn estimate_similarity(src: &[[f32; 2]; 5], dst: &[[f32; 2]; 5]) -> Similarity {
    let n = src.len() as f64;
    let (mut msx, mut msy, mut mdx, mut mdy) = (0f64, 0f64, 0f64, 0f64);
    for i in 0..5 {
        msx += src[i][0] as f64;
        msy += src[i][1] as f64;
        mdx += dst[i][0] as f64;
        mdy += dst[i][1] as f64;
    }
    msx /= n;
    msy /= n;
    mdx /= n;
    mdy /= n;
    // For a 2-D similarity the closed form reduces to:
    // a = Σ(sx·dx + sy·dy)/Σ|s|², b = Σ(sx·dy − sy·dx)/Σ|s|² on centred points.
    let (mut num_a, mut num_b, mut den) = (0f64, 0f64, 0f64);
    for i in 0..5 {
        let (sx, sy) = (src[i][0] as f64 - msx, src[i][1] as f64 - msy);
        let (dx, dy) = (dst[i][0] as f64 - mdx, dst[i][1] as f64 - mdy);
        num_a += sx * dx + sy * dy;
        num_b += sx * dy - sy * dx;
        den += sx * sx + sy * sy;
    }
    if den == 0.0 {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    }
    let a = num_a / den;
    let b = num_b / den;
    let tx = mdx - (a * msx - b * msy);
    let ty = mdy - (b * msx + a * msy);
    [
        [a as f32, -b as f32, tx as f32],
        [b as f32, a as f32, ty as f32],
    ]
}

/// Warps `img` with the forward transform `m` into an `out_w`×`out_h` RGB image
/// (bilinear, black border).
pub fn warp(img: &Image, m: &Similarity, out_w: u32, out_h: u32) -> Image {
    let (a, b, tx) = (m[0][0], m[1][0], m[0][2]);
    let ty = m[1][2];
    let det = a * a + b * b;
    let mut data = Vec::with_capacity((out_w * out_h * 3) as usize);
    for y in 0..out_h {
        for x in 0..out_w {
            // inverse of [a -b; b a] is [a b; -b a]/det
            let (u, v) = (x as f32 - tx, y as f32 - ty);
            let sx = (a * u + b * v) / det;
            let sy = (-b * u + a * v) / det;
            let p = img.sample(sx, sy);
            data.extend(p.iter().map(|c| c.round().clamp(0.0, 255.0) as u8));
        }
    }
    Image {
        width: out_w,
        height: out_h,
        channels: 3,
        data,
    }
}

/// Aligned 112×112 RGB crop of a face given its five landmarks.
pub fn align_face(img: &Image, landmarks: &[[f32; 2]; 5]) -> Image {
    let m = estimate_similarity(landmarks, &TEMPLATE);
    warp(img, &m, ALIGNED_SIZE, ALIGNED_SIZE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovers_known_similarity() {
        // dst = 2·R(30°)·src + (5, -3)
        let (s, c) = (
            30f32.to_radians().sin() * 2.0,
            30f32.to_radians().cos() * 2.0,
        );
        let src = TEMPLATE;
        let mut dst = [[0.0; 2]; 5];
        for i in 0..5 {
            dst[i] = [
                c * src[i][0] - s * src[i][1] + 5.0,
                s * src[i][0] + c * src[i][1] - 3.0,
            ];
        }
        let m = estimate_similarity(&src, &dst);
        assert!((m[0][0] - c).abs() < 1e-4 && (m[1][0] - s).abs() < 1e-4);
        assert!((m[0][2] - 5.0).abs() < 1e-3 && (m[1][2] + 3.0).abs() < 1e-3);
    }

    #[test]
    fn identity_warp_copies() {
        let img = Image::grey(4, 4, (0..16).map(|v| v * 10).collect()).expect("img");
        let out = warp(&img, &[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], 4, 4);
        assert_eq!(out.data[3 * 5], 50);
    }
}
