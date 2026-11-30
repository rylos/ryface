//! A small RGB image to draw overlays on.

/// An RGB colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const GREEN: Rgb = Rgb(60, 220, 90);
    pub const RED: Rgb = Rgb(235, 60, 60);
    pub const AMBER: Rgb = Rgb(245, 170, 30);
    pub const CYAN: Rgb = Rgb(60, 200, 235);
}

/// RGB8 image, row-major.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

#[allow(dead_code)] // overlay drawing is used by `ryface test` (M3)
impl Canvas {
    pub fn from_luma(width: u32, height: u32, luma: &[u8]) -> Self {
        let mut data = Vec::with_capacity(luma.len() * 3);
        for &v in luma {
            data.extend_from_slice(&[v, v, v]);
        }
        Self {
            width,
            height,
            data,
        }
    }

    pub fn from_rgb(width: u32, height: u32, rgb: Vec<u8>) -> Self {
        Self {
            width,
            height,
            data: rgb,
        }
    }

    pub fn put(&mut self, x: i64, y: i64, c: Rgb) {
        if x < 0 || y < 0 || x >= self.width as i64 || y >= self.height as i64 {
            return;
        }
        let i = (y as usize * self.width as usize + x as usize) * 3;
        self.data[i..i + 3].copy_from_slice(&[c.0, c.1, c.2]);
    }

    pub fn get(&self, x: u32, y: u32) -> Rgb {
        let i = (y as usize * self.width as usize + x as usize) * 3;
        Rgb(self.data[i], self.data[i + 1], self.data[i + 2])
    }

    /// Rectangle outline with the given line thickness.
    pub fn rect(&mut self, x: i64, y: i64, w: i64, h: i64, thickness: i64, c: Rgb) {
        for t in 0..thickness {
            for xx in x..x + w {
                self.put(xx, y + t, c);
                self.put(xx, y + h - 1 - t, c);
            }
            for yy in y..y + h {
                self.put(x + t, yy, c);
                self.put(x + w - 1 - t, yy, c);
            }
        }
    }

    /// Filled square marker centred on a point.
    pub fn dot(&mut self, x: i64, y: i64, r: i64, c: Rgb) {
        for yy in y - r..=y + r {
            for xx in x - r..=x + r {
                self.put(xx, yy, c);
            }
        }
    }

    /// Area-averaged resize.
    pub fn resized(&self, w: u32, h: u32) -> Canvas {
        let (w, h) = (w.max(1), h.max(1));
        if w > self.width && h > self.height {
            return self.upscaled(w, h);
        }
        let mut out = Vec::with_capacity((w * h * 3) as usize);
        for oy in 0..h {
            let y0 = (oy as u64 * self.height as u64 / h as u64) as u32;
            let y1 = (((oy + 1) as u64 * self.height as u64 / h as u64) as u32)
                .max(y0 + 1)
                .min(self.height);
            for ox in 0..w {
                let x0 = (ox as u64 * self.width as u64 / w as u64) as u32;
                let x1 = (((ox + 1) as u64 * self.width as u64 / w as u64) as u32)
                    .max(x0 + 1)
                    .min(self.width);
                let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
                for y in y0..y1 {
                    for x in x0..x1 {
                        let p = self.get(x, y);
                        r += p.0 as u32;
                        g += p.1 as u32;
                        b += p.2 as u32;
                        n += 1;
                    }
                }
                let n = n.max(1);
                out.extend_from_slice(&[(r / n) as u8, (g / n) as u8, (b / n) as u8]);
            }
        }
        Canvas {
            width: w,
            height: h,
            data: out,
        }
    }

    /// Bilinear enlargement, like a terminal's own scaling (kitty): without it sixel
    /// output shows the camera pixels as visible squares.
    fn upscaled(&self, w: u32, h: u32) -> Canvas {
        let mut out = Vec::with_capacity((w * h * 3) as usize);
        let sx = self.width as f32 / w as f32;
        let sy = self.height as f32 / h as f32;
        let (mw, mh) = (self.width - 1, self.height - 1);
        for oy in 0..h {
            let fy = ((oy as f32 + 0.5) * sy - 0.5).clamp(0.0, mh as f32);
            let y0 = fy as u32;
            let y1 = (y0 + 1).min(mh);
            let ty = fy - y0 as f32;
            for ox in 0..w {
                let fx = ((ox as f32 + 0.5) * sx - 0.5).clamp(0.0, mw as f32);
                let x0 = fx as u32;
                let x1 = (x0 + 1).min(mw);
                let tx = fx - x0 as f32;
                let (a, b, c, d) = (
                    self.get(x0, y0),
                    self.get(x1, y0),
                    self.get(x0, y1),
                    self.get(x1, y1),
                );
                let mix = |a: u8, b: u8, c: u8, d: u8| {
                    let top = a as f32 + (b as f32 - a as f32) * tx;
                    let bot = c as f32 + (d as f32 - c as f32) * tx;
                    (top + (bot - top) * ty + 0.5) as u8
                };
                out.extend_from_slice(&[
                    mix(a.0, b.0, c.0, d.0),
                    mix(a.1, b.1, c.1, d.1),
                    mix(a.2, b.2, c.2, d.2),
                ]);
            }
        }
        Canvas {
            width: w,
            height: h,
            data: out,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_averages() {
        let c = Canvas::from_luma(2, 2, &[0, 100, 200, 100]);
        let r = c.resized(1, 1);
        assert_eq!(r.data, vec![100, 100, 100]);
    }

    #[test]
    fn drawing_clips() {
        let mut c = Canvas::from_luma(4, 4, &[0; 16]);
        c.rect(-2, -2, 10, 10, 1, Rgb::RED);
        c.dot(3, 3, 2, Rgb::GREEN);
        assert_eq!(c.get(3, 3), Rgb::GREEN);
    }
}
