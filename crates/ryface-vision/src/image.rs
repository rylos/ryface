//! A minimal 8-bit image with 1 (grey) or 3 (RGB) channels.

use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// 1 = grey, 3 = RGB (interleaved).
    pub channels: u8,
    pub data: Vec<u8>,
}

impl Image {
    pub fn new(width: u32, height: u32, channels: u8, data: Vec<u8>) -> Result<Self> {
        if channels != 1 && channels != 3 {
            return Err(Error::Image(format!("{channels} channels")));
        }
        if data.len() != width as usize * height as usize * channels as usize {
            return Err(Error::Image(format!(
                "{} bytes for {width}x{height}x{channels}",
                data.len()
            )));
        }
        Ok(Self {
            width,
            height,
            channels,
            data,
        })
    }

    pub fn grey(width: u32, height: u32, data: Vec<u8>) -> Result<Self> {
        Self::new(width, height, 1, data)
    }

    pub fn rgb(width: u32, height: u32, data: Vec<u8>) -> Result<Self> {
        Self::new(width, height, 3, data)
    }

    /// Pixel as RGB (grey is replicated); out-of-bounds reads are black.
    #[inline]
    pub fn rgb_at(&self, x: i64, y: i64) -> [f32; 3] {
        if x < 0 || y < 0 || x >= self.width as i64 || y >= self.height as i64 {
            return [0.0; 3];
        }
        let i = (y as usize * self.width as usize + x as usize) * self.channels as usize;
        if self.channels == 1 {
            let v = self.data[i] as f32;
            [v, v, v]
        } else {
            [
                self.data[i] as f32,
                self.data[i + 1] as f32,
                self.data[i + 2] as f32,
            ]
        }
    }

    /// Bilinear sample at a sub-pixel position.
    #[inline]
    pub fn sample(&self, x: f32, y: f32) -> [f32; 3] {
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (xi, yi) = (x0 as i64, y0 as i64);
        let p00 = self.rgb_at(xi, yi);
        let p10 = self.rgb_at(xi + 1, yi);
        let p01 = self.rgb_at(xi, yi + 1);
        let p11 = self.rgb_at(xi + 1, yi + 1);
        let mut out = [0.0; 3];
        for c in 0..3 {
            let top = p00[c] + (p10[c] - p00[c]) * fx;
            let bot = p01[c] + (p11[c] - p01[c]) * fx;
            out[c] = top + (bot - top) * fy;
        }
        out
    }

    /// Mean luma inside a rectangle (clipped to the image).
    pub fn mean_in(&self, x: f32, y: f32, w: f32, h: f32) -> f32 {
        let x0 = x.max(0.0) as u32;
        let y0 = y.max(0.0) as u32;
        let x1 = ((x + w).max(0.0) as u32).min(self.width);
        let y1 = ((y + h).max(0.0) as u32).min(self.height);
        let (mut sum, mut n) = (0f64, 0u64);
        for yy in y0..y1 {
            for xx in x0..x1 {
                let p = self.rgb_at(xx as i64, yy as i64);
                sum += ((p[0] + p[1] + p[2]) / 3.0) as f64;
                n += 1;
            }
        }
        if n == 0 { 0.0 } else { (sum / n as f64) as f32 }
    }
}
