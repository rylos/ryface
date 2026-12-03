//! Camera discovery: capture nodes, IR/RGB classification, stable names.

use crate::device::{Device, FormatInfo, PixelFormat};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Kind of image a node delivers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeKind {
    /// Greyscale-only node: an infrared camera.
    Ir,
    /// Colour node.
    Rgb,
    /// No format ryface can decode.
    Unsupported,
}

/// One capture node found on the system.
#[derive(Debug, Clone, serde::Serialize)]
pub struct CameraInfo {
    /// `/dev/videoN` (changes between boots).
    pub path: PathBuf,
    /// Stable `/dev/v4l/by-id/...` link, only when unique on this system.
    pub by_id: Option<PathBuf>,
    /// Stable `/dev/v4l/by-path/...` link (USB port based).
    pub by_path: Option<PathBuf>,
    pub card: String,
    pub driver: String,
    pub bus_info: String,
    pub kind: NodeKind,
    pub formats: Vec<FormatInfo>,
    /// True for v4l2loopback and similar virtual devices.
    pub virtual_device: bool,
}

impl CameraInfo {
    /// The most stable way to refer to this node.
    pub fn stable_name(&self) -> String {
        if let Some(p) = &self.by_id {
            return format!("by-id:{}", file_name(p));
        }
        if let Some(p) = &self.by_path {
            return format!("by-path:{}", file_name(p));
        }
        self.path.display().to_string()
    }

    /// Best mono format and size for face capture (IR nodes) or colour (RGB nodes).
    pub fn preferred_mode(&self) -> Option<(PixelFormat, u32, u32)> {
        let mut best: Option<(u32, PixelFormat, u32, u32)> = None;
        for f in &self.formats {
            let Some(pf) = f.format else { continue };
            for s in &f.sizes {
                // Prefer ~640x480: enough for faces at arm's length, cheap to process.
                let pixels = s.width * s.height;
                let dist = pixels.abs_diff(640 * 480);
                let rank = match pf {
                    PixelFormat::Grey => 0,
                    PixelFormat::Y10
                    | PixelFormat::Y12
                    | PixelFormat::Y16
                    | PixelFormat::Ipu3Y10 => 1,
                    PixelFormat::Yuyv => 2,
                    PixelFormat::Mjpg => 3,
                };
                let score = rank * 10_000_000 + dist;
                if best.is_none_or(|b| score < b.0) {
                    best = Some((score, pf, s.width, s.height));
                }
            }
        }
        best.map(|b| (b.1, b.2, b.3))
    }
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Maps `/dev/videoN` to the symlinks in a `/dev/v4l/by-*` directory.
fn links(dir: &Path) -> BTreeMap<PathBuf, PathBuf> {
    let mut by_target: BTreeMap<PathBuf, PathBuf> = BTreeMap::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return by_target;
    };
    for e in rd.flatten() {
        let link = e.path();
        if let Ok(target) = fs::canonicalize(&link) {
            by_target.insert(target, link);
        }
    }
    by_target
}

/// Lists every video capture node, sorted by path.
pub fn list() -> Vec<CameraInfo> {
    let by_id = links(Path::new("/dev/v4l/by-id"));
    let by_path = links(Path::new("/dev/v4l/by-path"));
    let mut nodes: Vec<PathBuf> = fs::read_dir("/sys/class/video4linux")
        .map(|rd| {
            rd.flatten()
                .map(|e| Path::new("/dev").join(e.file_name()))
                .filter(|p| file_name(p).starts_with("video"))
                .collect()
        })
        .unwrap_or_default();
    nodes.sort_by_key(|p| {
        file_name(p)
            .trim_start_matches("video")
            .parse::<u32>()
            .unwrap_or(u32::MAX)
    });

    let mut out = Vec::new();
    for path in nodes {
        let Ok(dev) = Device::open(&path) else {
            continue;
        };
        let Ok(caps) = dev.capabilities() else {
            continue;
        };
        if !caps.is_video_capture() {
            continue;
        }
        let mut formats = dev.formats().unwrap_or_default();
        let mut card = caps.card;
        if crate::media::is_pipeline_driver(&caps.driver) {
            // The capture node offers every packed format; the sensor decides. A greyscale
            // sensor makes it an IR camera at the sensor's size, anything else (Bayer
            // colour sensors) is left undecodable.
            let sensor = crate::media::sensor_for(&path);
            match sensor.filter(|s| s.is_mono()) {
                Some(s) => {
                    formats.retain(|f| f.format == Some(PixelFormat::Ipu3Y10));
                    for f in &mut formats {
                        f.sizes = vec![crate::device::SizeInfo {
                            width: s.width,
                            height: s.height,
                            fps: Vec::new(),
                        }];
                    }
                    card = format!("{} ({card})", s.name);
                }
                None => formats.retain(|f| f.format != Some(PixelFormat::Ipu3Y10)),
            }
        }
        let decodable: Vec<PixelFormat> = formats.iter().filter_map(|f| f.format).collect();
        let kind = if decodable.is_empty() {
            NodeKind::Unsupported
        } else if decodable.iter().all(|f| f.is_mono()) {
            NodeKind::Ir
        } else {
            NodeKind::Rgb
        };
        let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        out.push(CameraInfo {
            by_id: by_id.get(&canon).cloned(),
            by_path: by_path.get(&canon).cloned(),
            virtual_device: caps.driver == "v4l2 loopback"
                || caps.bus_info.starts_with("platform:v4l2loopback"),
            card,
            driver: caps.driver,
            bus_info: caps.bus_info,
            kind,
            formats,
            path,
        });
    }
    drop_ambiguous_ids(&mut out);
    out
}

/// Two identical cameras (same model and serial, as on pc-work where both report serial
/// "0001") share one `/dev/v4l/by-id` name, and udev points it at whichever enumerated
/// last. Such a name is not stable, so it is dropped and the by-path name is used instead.
fn drop_ambiguous_ids(cams: &mut [CameraInfo]) {
    let snapshot: Vec<(String, NodeKind, String)> = cams
        .iter()
        .map(|c| (c.card.clone(), c.kind, c.bus_info.clone()))
        .collect();
    for c in cams.iter_mut() {
        let twins = snapshot
            .iter()
            .filter(|(card, kind, bus)| *card == c.card && *kind == c.kind && *bus != c.bus_info)
            .count();
        if twins > 0 {
            c.by_id = None;
        }
    }
}

/// How a camera is chosen in the configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selector {
    /// First physical IR node.
    Auto,
    /// A device path such as `/dev/video2` or a `/dev/v4l/...` link.
    Path(PathBuf),
    /// Name in `/dev/v4l/by-id`.
    ById(String),
    /// Name in `/dev/v4l/by-path`.
    ByPath(String),
}

impl std::str::FromStr for Selector {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        let s = s.trim();
        if s.is_empty() || s == "auto" {
            Ok(Self::Auto)
        } else if let Some(n) = s.strip_prefix("by-id:") {
            Ok(Self::ById(n.to_string()))
        } else if let Some(n) = s.strip_prefix("by-path:") {
            Ok(Self::ByPath(n.to_string()))
        } else if s.starts_with('/') {
            Ok(Self::Path(PathBuf::from(s)))
        } else {
            Err(format!(
                "invalid camera selector {s:?}: use auto, /dev/videoN, by-id:NAME or by-path:NAME"
            ))
        }
    }
}

impl Selector {
    /// Picks the camera this selector refers to among `cameras`. `Auto` prefers a physical
    /// IR node, then (only when `allow_rgb`) a physical RGB node.
    pub fn resolve<'a>(
        &self,
        cameras: &'a [CameraInfo],
        allow_rgb: bool,
    ) -> Option<&'a CameraInfo> {
        match self {
            Self::Auto => cameras
                .iter()
                .find(|c| c.kind == NodeKind::Ir && !c.virtual_device)
                .or_else(|| {
                    allow_rgb
                        .then(|| {
                            cameras
                                .iter()
                                .find(|c| c.kind == NodeKind::Rgb && !c.virtual_device)
                        })
                        .flatten()
                }),
            Self::Path(p) => {
                let canon = fs::canonicalize(p).unwrap_or_else(|_| p.clone());
                cameras
                    .iter()
                    .find(|c| fs::canonicalize(&c.path).unwrap_or_else(|_| c.path.clone()) == canon)
            }
            Self::ById(n) => cameras
                .iter()
                .find(|c| c.by_id.as_deref().map(file_name).as_deref() == Some(n)),
            // A node can have several path links (udev names USB paths both `usb-0:…` and
            // `usbv2-0:…`): any of them selects it. (Not for by-id: an ambiguous by-id
            // name was dropped on purpose.)
            Self::ByPath(n) => cameras
                .iter()
                .find(|c| c.by_path.as_deref().map(file_name).as_deref() == Some(n))
                .or_else(|| {
                    Self::Path(Path::new("/dev/v4l/by-path").join(n)).resolve(cameras, false)
                }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::SizeInfo;

    fn cam(path: &str, kind: NodeKind, virt: bool) -> CameraInfo {
        CameraInfo {
            path: path.into(),
            by_id: None,
            by_path: Some(PathBuf::from(format!(
                "/dev/v4l/by-path/x-{}",
                path.trim_start_matches("/dev/")
            ))),
            card: "c".into(),
            driver: "uvcvideo".into(),
            bus_info: "usb".into(),
            kind,
            formats: vec![FormatInfo {
                fourcc: "GREY".into(),
                format: Some(PixelFormat::Grey),
                description: String::new(),
                sizes: vec![
                    SizeInfo {
                        width: 480,
                        height: 360,
                        fps: vec![30.0],
                    },
                    SizeInfo {
                        width: 1280,
                        height: 720,
                        fps: vec![15.0],
                    },
                ],
            }],
            virtual_device: virt,
        }
    }

    #[test]
    fn selector_parsing() {
        assert_eq!("auto".parse::<Selector>(), Ok(Selector::Auto));
        assert_eq!("".parse::<Selector>(), Ok(Selector::Auto));
        assert_eq!(
            "/dev/video2".parse::<Selector>(),
            Ok(Selector::Path("/dev/video2".into()))
        );
        assert_eq!(
            "by-id:usb-x".parse::<Selector>(),
            Ok(Selector::ById("usb-x".into()))
        );
        assert_eq!(
            "by-path:pci-y".parse::<Selector>(),
            Ok(Selector::ByPath("pci-y".into()))
        );
        assert!("video2".parse::<Selector>().is_err());
    }

    #[test]
    fn auto_prefers_physical_ir() {
        let cams = vec![
            cam("/dev/video0", NodeKind::Rgb, false),
            cam("/dev/video42", NodeKind::Ir, true),
            cam("/dev/video2", NodeKind::Ir, false),
        ];
        let c = Selector::Auto.resolve(&cams, false).expect("found");
        assert_eq!(c.path, PathBuf::from("/dev/video2"));
        let only_rgb = vec![cam("/dev/video0", NodeKind::Rgb, false)];
        assert!(Selector::Auto.resolve(&only_rgb, false).is_none());
        assert!(Selector::Auto.resolve(&only_rgb, true).is_some());
    }

    #[test]
    fn identical_cameras_lose_by_id() {
        let mut a = cam("/dev/video2", NodeKind::Ir, false);
        a.by_id = Some("/dev/v4l/by-id/usb-Quanta_HD_Camera_0001-video-index0".into());
        a.bus_info = "usb-1".into();
        let mut b = a.clone();
        b.path = "/dev/video6".into();
        b.bus_info = "usb-2".into();
        let mut cams = vec![a, b];
        drop_ambiguous_ids(&mut cams);
        assert!(cams.iter().all(|c| c.by_id.is_none()));
    }

    #[test]
    fn preferred_mode_near_vga() {
        let c = cam("/dev/video2", NodeKind::Ir, false);
        assert_eq!(c.preferred_mode(), Some((PixelFormat::Grey, 480, 360)));
        assert_eq!(c.stable_name(), "by-path:x-video2");
    }
}
