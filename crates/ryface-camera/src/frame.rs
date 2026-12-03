//! Decoded frames and pixel conversions.

use crate::device::{ActiveFormat, PixelFormat};
use std::time::Duration;

/// A decoded frame: always a luma (greyscale) plane; colour only when the source has it.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// 8-bit luma, `width * height` bytes, row-major.
    pub luma: Vec<u8>,
    /// Interleaved RGB8 when the source is a colour camera.
    pub rgb: Option<Vec<u8>>,
    /// Driver sequence number.
    pub sequence: u32,
    /// Driver timestamp (monotonic clock).
    pub timestamp: Duration,
}

impl Frame {
    /// Mean luma, 0–255.
    pub fn mean(&self) -> f32 {
        if self.luma.is_empty() {
            return 0.0;
        }
        let sum: u64 = self.luma.iter().map(|&v| v as u64).sum();
        sum as f32 / self.luma.len() as f32
    }

    /// Rotates by a multiple of 90° clockwise.
    pub fn rotated(self, quarter_turns: u8) -> Frame {
        match quarter_turns % 4 {
            0 => self,
            2 => {
                let mut f = self;
                f.luma.reverse();
                if let Some(rgb) = &mut f.rgb {
                    let px: Vec<[u8; 3]> = rgb
                        .chunks_exact(3)
                        .rev()
                        .map(|c| [c[0], c[1], c[2]])
                        .collect();
                    *rgb = px.concat();
                }
                f
            }
            q => {
                let (w, h) = (self.width as usize, self.height as usize);
                let map = |x: usize, y: usize| -> usize {
                    // destination is h x w
                    if q == 1 {
                        (x * h) + (h - 1 - y)
                    } else {
                        ((w - 1 - x) * h) + y
                    }
                };
                let mut luma = vec![0u8; w * h];
                for y in 0..h {
                    for x in 0..w {
                        luma[map(x, y)] = self.luma[y * w + x];
                    }
                }
                let rgb = self.rgb.as_ref().map(|src| {
                    let mut out = vec![0u8; w * h * 3];
                    for y in 0..h {
                        for x in 0..w {
                            let d = map(x, y) * 3;
                            let s = (y * w + x) * 3;
                            out[d..d + 3].copy_from_slice(&src[s..s + 3]);
                        }
                    }
                    out
                });
                Frame {
                    width: self.height,
                    height: self.width,
                    luma,
                    rgb,
                    ..self
                }
            }
        }
    }
}

/// Decoding failure of one buffer (corrupt MJPEG, short buffer).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("cannot decode frame: {0}")]
pub struct DecodeError(pub String);

/// Decodes one driver buffer into a [`Frame`].
pub fn decode(
    fmt: &ActiveFormat,
    data: &[u8],
    sequence: u32,
    timestamp: Duration,
) -> Result<Frame, DecodeError> {
    let (w, h) = (fmt.width as usize, fmt.height as usize);
    let stride = if fmt.bytes_per_line > 0 {
        fmt.bytes_per_line as usize
    } else {
        0
    };
    let short = |need: usize| DecodeError(format!("buffer has {} bytes, need {need}", data.len()));
    let (luma, rgb) = match fmt.format {
        PixelFormat::Grey => {
            let stride = if stride == 0 { w } else { stride };
            if data.len() < stride * (h - 1) + w {
                return Err(short(stride * h));
            }
            let mut luma = Vec::with_capacity(w * h);
            for y in 0..h {
                luma.extend_from_slice(&data[y * stride..y * stride + w]);
            }
            (luma, None)
        }
        PixelFormat::Y10 | PixelFormat::Y12 | PixelFormat::Y16 => {
            let shift = match fmt.format {
                PixelFormat::Y10 => 2,
                PixelFormat::Y12 => 4,
                _ => 8,
            };
            let stride = if stride == 0 { w * 2 } else { stride };
            if data.len() < stride * (h - 1) + w * 2 {
                return Err(short(stride * h));
            }
            let mut luma = Vec::with_capacity(w * h);
            for y in 0..h {
                let row = &data[y * stride..y * stride + w * 2];
                luma.extend(
                    row.chunks_exact(2)
                        .map(|p| (u16::from_le_bytes([p[0], p[1]]) >> shift).min(255) as u8),
                );
            }
            (luma, None)
        }
        PixelFormat::Ipu3Y10 => {
            // 25 pixels of 10 bits in each 32-byte block, little-endian bit order; lines
            // padded to whole blocks. Mapped to 8 bit with a fixed gain of 4 (the 10-bit
            // value saturated at 255) instead of dropping two bits: the OV7251 behind its IR
            // LED uses the bottom of its range (lit frames average ~62/1023, unlit ~17), and
            // at a quarter of that liveness would measure quantisation noise. The gain is
            // the same for lit and unlit frames, so their ratio is kept.
            let stride = if stride == 0 {
                w.div_ceil(25) * 32
            } else {
                stride
            };
            if stride < w.div_ceil(25) * 32 || data.len() < stride * h {
                return Err(short(stride * h));
            }
            let mut luma = Vec::with_capacity(w * h);
            for y in 0..h {
                let row = &data[y * stride..(y + 1) * stride];
                for x in 0..w {
                    let block = &row[(x / 25) * 32..(x / 25) * 32 + 32];
                    let bit = (x % 25) * 10;
                    let pair = u16::from_le_bytes([block[bit / 8], block[bit / 8 + 1]]);
                    let v = (pair >> (bit % 8)) & 0x3ff;
                    luma.push(v.min(255) as u8);
                }
            }
            (luma, None)
        }
        PixelFormat::Yuyv => {
            let stride = if stride == 0 { w * 2 } else { stride };
            if data.len() < stride * (h - 1) + w * 2 {
                return Err(short(stride * h));
            }
            let mut luma = Vec::with_capacity(w * h);
            let mut rgb = Vec::with_capacity(w * h * 3);
            for y in 0..h {
                let row = &data[y * stride..y * stride + w * 2];
                for q in row.chunks_exact(4) {
                    let (y0, u, y1, v) = (q[0], q[1], q[2], q[3]);
                    luma.push(y0);
                    luma.push(y1);
                    rgb.extend_from_slice(&yuv_to_rgb(y0, u, v));
                    rgb.extend_from_slice(&yuv_to_rgb(y1, u, v));
                }
            }
            (luma, Some(rgb))
        }
        PixelFormat::Mjpg => {
            use zune_jpeg::JpegDecoder;
            use zune_jpeg::zune_core::bytestream::ZCursor;
            use zune_jpeg::zune_core::colorspace::ColorSpace;
            use zune_jpeg::zune_core::options::DecoderOptions;
            let opts = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB);
            let mut dec = JpegDecoder::new_with_options(ZCursor::new(data), opts);
            let rgb = dec.decode().map_err(|e| DecodeError(e.to_string()))?;
            let info = dec
                .info()
                .ok_or_else(|| DecodeError("no image info".into()))?;
            if (info.width as usize, info.height as usize) != (w, h) || rgb.len() != w * h * 3 {
                return Err(DecodeError(format!(
                    "JPEG is {}x{}, expected {w}x{h}",
                    info.width, info.height
                )));
            }
            let luma = rgb
                .chunks_exact(3)
                .map(|p| ((77 * p[0] as u32 + 150 * p[1] as u32 + 29 * p[2] as u32) >> 8) as u8)
                .collect();
            (luma, Some(rgb))
        }
    };
    Ok(Frame {
        width: fmt.width,
        height: fmt.height,
        luma,
        rgb,
        sequence,
        timestamp,
    })
}

fn yuv_to_rgb(y: u8, u: u8, v: u8) -> [u8; 3] {
    let c = y as i32 - 16;
    let d = u as i32 - 128;
    let e = v as i32 - 128;
    let clamp = |x: i32| x.clamp(0, 255) as u8;
    [
        clamp((298 * c + 409 * e + 128) >> 8),
        clamp((298 * c - 100 * d - 208 * e + 128) >> 8),
        clamp((298 * c + 516 * d + 128) >> 8),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(format: PixelFormat, w: u32, h: u32, bpl: u32) -> ActiveFormat {
        ActiveFormat {
            format,
            width: w,
            height: h,
            bytes_per_line: bpl,
            size_image: bpl * h,
        }
    }

    #[test]
    fn grey_with_padding() {
        let data = [1, 2, 0, 3, 4, 0];
        let f = decode(&fmt(PixelFormat::Grey, 2, 2, 3), &data, 0, Duration::ZERO).expect("decode");
        assert_eq!(f.luma, vec![1, 2, 3, 4]);
        assert!(f.rgb.is_none());
    }

    #[test]
    fn y10_scales_to_8_bit() {
        let data = [0xff, 0x03, 0x00, 0x02]; // 1023, 512
        let f = decode(&fmt(PixelFormat::Y10, 2, 1, 4), &data, 0, Duration::ZERO).expect("decode");
        assert_eq!(f.luma, vec![255, 128]);
    }

    /// Packs 10-bit values the way the IPU3 CIO2 does (for the decoder test).
    fn ipu3_pack(rows: &[Vec<u16>]) -> (Vec<u8>, u32) {
        let w = rows[0].len();
        let stride = w.div_ceil(25) * 32;
        let mut out = vec![0u8; stride * rows.len()];
        for (y, row) in rows.iter().enumerate() {
            for (x, &v) in row.iter().enumerate() {
                let base = y * stride + (x / 25) * 32;
                let bit = (x % 25) * 10;
                let cur = u32::from(out[base + bit / 8])
                    | u32::from(out[base + bit / 8 + 1]) << 8
                    | u32::from(v) << (bit % 8);
                out[base + bit / 8] = cur as u8;
                out[base + bit / 8 + 1] = (cur >> 8) as u8;
            }
        }
        (out, stride as u32)
    }

    #[test]
    fn ipu3_y10_unpacks_across_blocks() {
        // 30 pixels: crosses into the second block; values exercise all ten bits.
        let row0: Vec<u16> = (0..30).map(|i| (i * 37 % 1024) as u16).collect();
        let row1: Vec<u16> = (0..30).map(|i| 1023 - (i * 53 % 1024) as u16).collect();
        let (data, stride) = ipu3_pack(&[row0.clone(), row1.clone()]);
        assert_eq!(stride, 64);
        let f = decode(
            &fmt(PixelFormat::Ipu3Y10, 30, 2, stride),
            &data,
            0,
            Duration::ZERO,
        )
        .expect("decode");
        let want: Vec<u8> = row0
            .iter()
            .chain(&row1)
            .map(|&v| v.min(255) as u8)
            .collect();
        assert_eq!(f.luma, want);
    }

    #[test]
    fn yuyv_luma_and_rgb() {
        let data = [235, 128, 16, 128];
        let f = decode(&fmt(PixelFormat::Yuyv, 2, 1, 4), &data, 0, Duration::ZERO).expect("decode");
        assert_eq!(f.luma, vec![235, 16]);
        assert_eq!(f.rgb.expect("rgb"), vec![255, 255, 255, 0, 0, 0]);
    }

    #[test]
    fn short_buffer_is_an_error() {
        assert!(decode(&fmt(PixelFormat::Grey, 4, 4, 4), &[0; 3], 0, Duration::ZERO).is_err());
    }

    #[test]
    fn rotation() {
        let f = Frame {
            width: 3,
            height: 2,
            luma: vec![1, 2, 3, 4, 5, 6],
            rgb: None,
            sequence: 0,
            timestamp: Duration::ZERO,
        };
        let cw = f.clone().rotated(1);
        assert_eq!((cw.width, cw.height), (2, 3));
        assert_eq!(cw.luma, vec![4, 1, 5, 2, 6, 3]);
        let ccw = f.clone().rotated(3);
        assert_eq!(ccw.luma, vec![3, 6, 2, 5, 1, 4]);
        assert_eq!(f.clone().rotated(2).luma, vec![6, 5, 4, 3, 2, 1]);
        assert_eq!(f.clone().rotated(4), f);
    }
}
