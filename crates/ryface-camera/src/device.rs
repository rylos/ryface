//! An opened V4L2 capture device: capabilities, formats, format negotiation.

use crate::sys::{self, *};
use crate::{Error, Result};
use std::fs::{File, OpenOptions};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// Capabilities of a device node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities {
    pub driver: String,
    pub card: String,
    pub bus_info: String,
    pub device_caps: u32,
}

impl Capabilities {
    /// True if this node can stream video frames (not a metadata node).
    pub fn is_video_capture(&self) -> bool {
        self.device_caps & (V4L2_CAP_VIDEO_CAPTURE | V4L2_CAP_VIDEO_CAPTURE_MPLANE) != 0
            && self.device_caps & V4L2_CAP_STREAMING != 0
    }

    /// Multi-planar only (IPU3 CIO2 and other SoC capture engines).
    pub fn is_mplane(&self) -> bool {
        self.device_caps & V4L2_CAP_VIDEO_CAPTURE == 0
            && self.device_caps & V4L2_CAP_VIDEO_CAPTURE_MPLANE != 0
    }
}

/// Pixel formats ryface can decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PixelFormat {
    /// 8-bit greyscale (typical IR node).
    Grey,
    /// 10-bit greyscale in 16-bit little-endian words.
    Y10,
    /// 12-bit greyscale in 16-bit little-endian words.
    Y12,
    /// 16-bit greyscale.
    Y16,
    /// Packed YUV 4:2:2.
    Yuyv,
    /// Motion JPEG.
    Mjpg,
    /// 10-bit greyscale packed by the Intel IPU3 CIO2, 25 pixels in 32 bytes (Surface
    /// OV7251 IR camera).
    #[serde(rename = "ip3y")]
    Ipu3Y10,
}

impl PixelFormat {
    pub fn from_fourcc(f: u32) -> Option<Self> {
        Some(match f {
            PIX_GREY => Self::Grey,
            PIX_Y10 => Self::Y10,
            PIX_Y12 => Self::Y12,
            PIX_Y16 => Self::Y16,
            PIX_YUYV => Self::Yuyv,
            PIX_MJPG => Self::Mjpg,
            PIX_IPU3_Y10 => Self::Ipu3Y10,
            _ => return None,
        })
    }

    pub fn fourcc(self) -> u32 {
        match self {
            Self::Grey => PIX_GREY,
            Self::Y10 => PIX_Y10,
            Self::Y12 => PIX_Y12,
            Self::Y16 => PIX_Y16,
            Self::Yuyv => PIX_YUYV,
            Self::Mjpg => PIX_MJPG,
            Self::Ipu3Y10 => PIX_IPU3_Y10,
        }
    }

    /// Greyscale formats are what IR nodes deliver.
    pub fn is_mono(self) -> bool {
        matches!(
            self,
            Self::Grey | Self::Y10 | Self::Y12 | Self::Y16 | Self::Ipu3Y10
        )
    }
}

/// One supported format with its discrete sizes and frame rates.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct FormatInfo {
    /// Fourcc as text, e.g. "GREY".
    pub fourcc: String,
    /// Decodable by ryface.
    pub format: Option<PixelFormat>,
    pub description: String,
    pub sizes: Vec<SizeInfo>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct SizeInfo {
    pub width: u32,
    pub height: u32,
    /// Discrete frame rates in frames per second.
    pub fps: Vec<f32>,
}

/// The negotiated capture format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveFormat {
    pub format: PixelFormat,
    pub width: u32,
    pub height: u32,
    pub bytes_per_line: u32,
    pub size_image: u32,
}

/// An open V4L2 device node.
#[derive(Debug)]
pub struct Device {
    file: File,
    path: PathBuf,
    /// `V4L2_BUF_TYPE_VIDEO_CAPTURE`, or `..._MPLANE` for multi-planar-only nodes (one
    /// plane is used: the greyscale formats ryface decodes are single-plane).
    buf_type: u32,
}

impl Device {
    /// Opens a device node read-write, non-blocking (frames are waited for with poll).
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(&path)
            .map_err(|e| Error::io(&path, e))?;
        let mut dev = Self {
            file,
            path,
            buf_type: V4L2_BUF_TYPE_VIDEO_CAPTURE,
        };
        if dev.capabilities().is_ok_and(|c| c.is_mplane()) {
            dev.buf_type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
        }
        Ok(dev)
    }

    pub(crate) fn buf_type(&self) -> u32 {
        self.buf_type
    }

    pub(crate) fn is_mplane(&self) -> bool {
        self.buf_type == V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn fd(&self) -> RawFd {
        self.file.as_raw_fd()
    }

    pub(crate) fn ioctl<T>(&self, req: u64, arg: &mut T) -> Result<()> {
        sys::ioctl(self.fd(), req, arg).map_err(|e| Error::io(&self.path, e))
    }

    pub fn capabilities(&self) -> Result<Capabilities> {
        let mut cap: v4l2_capability = zeroed();
        self.ioctl(VIDIOC_QUERYCAP, &mut cap)?;
        let device_caps = if cap.capabilities & V4L2_CAP_DEVICE_CAPS != 0 {
            cap.device_caps
        } else {
            cap.capabilities
        };
        Ok(Capabilities {
            driver: cstr(&cap.driver),
            card: cstr(&cap.card),
            bus_info: cstr(&cap.bus_info),
            device_caps,
        })
    }

    /// All capture formats with their discrete sizes and frame rates.
    pub fn formats(&self) -> Result<Vec<FormatInfo>> {
        let mut out = Vec::new();
        for index in 0.. {
            let mut d: v4l2_fmtdesc = zeroed();
            d.index = index;
            d.type_ = self.buf_type;
            if self.ioctl(VIDIOC_ENUM_FMT, &mut d).is_err() {
                break;
            }
            out.push(FormatInfo {
                fourcc: fourcc_str(d.pixelformat),
                format: PixelFormat::from_fourcc(d.pixelformat),
                description: cstr(&d.description),
                sizes: self.sizes(d.pixelformat),
            });
        }
        Ok(out)
    }

    fn sizes(&self, fourcc: u32) -> Vec<SizeInfo> {
        let mut out = Vec::new();
        for index in 0.. {
            let mut s: v4l2_frmsizeenum = zeroed();
            s.index = index;
            s.pixel_format = fourcc;
            if self.ioctl(VIDIOC_ENUM_FRAMESIZES, &mut s).is_err()
                || s.type_ != V4L2_FRMSIZE_TYPE_DISCRETE
            {
                break;
            }
            let (width, height) = (s.size[0], s.size[1]);
            if !out
                .iter()
                .any(|x: &SizeInfo| x.width == width && x.height == height)
            {
                out.push(SizeInfo {
                    width,
                    height,
                    fps: self.rates(fourcc, width, height),
                });
            }
        }
        out
    }

    fn rates(&self, fourcc: u32, width: u32, height: u32) -> Vec<f32> {
        let mut out = Vec::new();
        for index in 0.. {
            let mut i: v4l2_frmivalenum = zeroed();
            i.index = index;
            i.pixel_format = fourcc;
            i.width = width;
            i.height = height;
            if self.ioctl(VIDIOC_ENUM_FRAMEINTERVALS, &mut i).is_err()
                || i.type_ != V4L2_FRMIVAL_TYPE_DISCRETE
            {
                break;
            }
            if i.ival[0] > 0 {
                out.push(i.ival[1] as f32 / i.ival[0] as f32);
            }
        }
        out
    }

    /// Requests a format; the driver may adjust size, the result says what was set.
    pub fn set_format(&self, format: PixelFormat, width: u32, height: u32) -> Result<ActiveFormat> {
        let mut f: v4l2_format = zeroed();
        f.type_ = self.buf_type;
        if self.is_mplane() {
            f.fmt.pix_mp = v4l2_pix_format_mplane {
                width,
                height,
                pixelformat: format.fourcc(),
                field: V4L2_FIELD_ANY,
                num_planes: 1,
                ..zeroed()
            };
        } else {
            f.fmt.pix = v4l2_pix_format {
                width,
                height,
                pixelformat: format.fourcc(),
                field: V4L2_FIELD_ANY,
                ..zeroed()
            };
        }
        self.ioctl(VIDIOC_S_FMT, &mut f)?;
        let pix = if self.is_mplane() {
            // SAFETY: the driver filled `pix_mp` for a VIDEO_CAPTURE_MPLANE buffer type.
            let mp = unsafe { f.fmt.pix_mp };
            v4l2_pix_format {
                width: mp.width,
                height: mp.height,
                pixelformat: mp.pixelformat,
                bytesperline: mp.plane_fmt[0].bytesperline,
                sizeimage: mp.plane_fmt[0].sizeimage,
                ..zeroed()
            }
        } else {
            // SAFETY: the driver filled `pix` for a VIDEO_CAPTURE buffer type.
            unsafe { f.fmt.pix }
        };
        let got = PixelFormat::from_fourcc(pix.pixelformat).ok_or_else(|| Error::Unsupported {
            path: self.path.clone(),
            what: format!("driver switched to format {}", fourcc_str(pix.pixelformat)),
        })?;
        Ok(ActiveFormat {
            format: got,
            width: pix.width,
            height: pix.height,
            bytes_per_line: pix.bytesperline,
            size_image: pix.sizeimage,
        })
    }

    /// Requests a frame rate; best effort, returns the rate the driver chose.
    pub fn set_fps(&self, fps: u32) -> Option<f32> {
        let mut p: v4l2_streamparm = zeroed();
        p.type_ = self.buf_type;
        p.parm.capture = v4l2_captureparm {
            timeperframe: v4l2_fract {
                numerator: 1,
                denominator: fps.max(1),
            },
            ..zeroed()
        };
        self.ioctl(VIDIOC_S_PARM, &mut p).ok()?;
        // SAFETY: the driver filled `capture` for a VIDEO_CAPTURE buffer type.
        let t = unsafe { p.parm.capture.timeperframe };
        (t.numerator > 0).then(|| t.denominator as f32 / t.numerator as f32)
    }
}
