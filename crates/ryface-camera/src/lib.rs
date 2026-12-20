//! Camera layer of ryface: V4L2 discovery and capture through kernel ioctls only
//! (no libv4l, no OpenCV), IR/RGB classification, stable addressing, IR emitter control
//! and lit-frame selection.

pub mod device;
pub mod discover;
pub mod emitter;
pub mod frame;
pub mod lit;
pub mod media;
pub mod stream;
mod sys;

pub use device::{ActiveFormat, Capabilities, Device, FormatInfo, PixelFormat, SizeInfo};
pub use discover::{CameraInfo, NodeKind, Selector, list};
pub use emitter::XuControl;
pub use frame::Frame;
pub use lit::{Illumination, LitSelector};
pub use stream::Stream;

use std::path::{Path, PathBuf};
use std::time::Duration;

/// Errors of the camera layer.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{path}: {what}")]
    Unsupported { path: PathBuf, what: String },
    #[error("{0}: no frame before the timeout")]
    Timeout(PathBuf),
    #[error("{0}: camera disconnected")]
    Disconnected(PathBuf),
    #[error("no camera found for selector {0}")]
    NotFound(String),
}

impl Error {
    pub(crate) fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }

    /// True when the error means "you may not open this device".
    pub fn is_permission_denied(&self) -> bool {
        matches!(self, Self::Io { source, .. } if source.kind() == std::io::ErrorKind::PermissionDenied)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Options to open a camera for face capture.
#[derive(Debug, Clone)]
pub struct OpenOptions {
    pub selector: Selector,
    pub allow_rgb: bool,
    pub emitter: Vec<XuControl>,
    /// When `emitter` is empty, send the built-in controls of a known camera
    /// ([`emitter::known_for`]). False for `camera.emitter = "none"`.
    pub known_emitter: bool,
    /// Quarter turns clockwise applied to every frame.
    pub rotate: u8,
    pub fps: u32,
}

impl Default for OpenOptions {
    fn default() -> Self {
        Self {
            selector: Selector::Auto,
            allow_rgb: false,
            emitter: Vec::new(),
            known_emitter: true,
            rotate: 0,
            fps: 30,
        }
    }
}

/// An open camera ready to deliver frames.
#[derive(Debug)]
pub struct Camera {
    pub info: CameraInfo,
    stream: Stream,
    lit: LitSelector,
    rotate: u8,
    /// Second frame of a consecutive pair, handed out by the next call.
    pending: Option<(Frame, Illumination)>,
}

impl Camera {
    /// Resolves the selector, negotiates the preferred mode, applies the emitter controls and
    /// starts streaming.
    pub fn open(opts: &OpenOptions) -> Result<Self> {
        let cams = list();
        let info = opts
            .selector
            .resolve(&cams, opts.allow_rgb)
            .cloned()
            .ok_or_else(|| Error::NotFound(format!("{:?}", opts.selector)))?;
        let (pf, w, h) = info.preferred_mode().ok_or_else(|| Error::Unsupported {
            path: info.path.clone(),
            what: "no decodable format".into(),
        })?;
        if media::is_pipeline_driver(&info.driver) {
            media::sensor_for(&info.path)
                .ok_or_else(|| Error::Unsupported {
                    path: info.path.clone(),
                    what: "no sensor linked to this capture node".into(),
                })?
                .prepare()?;
        }
        let dev = Device::open(&info.path)?;
        let active = dev.set_format(pf, w, h)?;
        dev.set_fps(opts.fps);
        if !opts.emitter.is_empty() {
            emitter::apply(&dev, &opts.emitter)?;
        } else if opts.known_emitter
            && let Some((controls, _)) = emitter::known_for(&info.path)
        {
            // Best effort: a refused built-in value must not make the camera unusable;
            // the liveness check then reports a dark emitter.
            let _ = emitter::apply(&dev, &controls);
        }
        let stream = Stream::start(dev, active)?;
        Ok(Self {
            info,
            stream,
            lit: LitSelector::new(),
            rotate: opts.rotate,
            pending: None,
        })
    }

    pub fn format(&self) -> ActiveFormat {
        self.stream.format()
    }

    /// Next frame with its illumination class.
    ///
    /// Frames are handed out fresh and in consecutive pairs: when the caller is slower
    /// than the camera (face detection on a laptop CPU takes longer than a frame), the
    /// driver queue is drained and the newest frame is returned together with its
    /// immediate predecessor, older one first. Liveness compares an emitter-lit frame with
    /// the unlit one next to it, so a caller that only ever saw every other frame would
    /// never get a pair (or would lock onto the unlit frames).
    pub fn next(&mut self, timeout: Duration) -> Result<(Frame, Illumination)> {
        if let Some(p) = self.pending.take() {
            return Ok(p);
        }
        let mut newest = self.stream.next_frame(timeout)?;
        let mut before = None;
        while let Some(f) = self.stream.try_frame()? {
            before = Some(std::mem::replace(&mut newest, f));
        }
        let newest = newest.rotated(self.rotate);
        match before.filter(|b| b.sequence.wrapping_add(1) == newest.sequence) {
            Some(b) => {
                let b = b.rotated(self.rotate);
                let ill_b = self.lit.push(b.mean());
                let ill_n = self.lit.push(newest.mean());
                self.pending = Some((newest, ill_n));
                Ok((b, ill_b))
            }
            None => {
                let ill = self.lit.push(newest.mean());
                Ok((newest, ill))
            }
        }
    }
}
