//! Raw sensors behind a media-controller pipeline (Intel IPU3 CIO2, e.g. the Surface Pro
//! OV7251 IR camera).
//!
//! On these platforms the capture node is only the DMA engine: the sensor sits two hops
//! upstream (sensor → CSI-2 receiver → capture node) and the pipeline has to be set up
//! before streaming, which is what `media-ctl` does by hand. ryface does it with the
//! kernel ioctls: enable the sensor → receiver link and copy the sensor's format onto the
//! receiver's sink pad. The sensor's bus format also says whether the node is an IR
//! (greyscale) or a colour (Bayer) camera, which the capture node alone does not tell.

use crate::sys::*;
use crate::{Error, Result};
use std::fs::{self, File, OpenOptions};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

/// Capture drivers whose nodes are fed by a raw sensor through a media pipeline.
pub fn is_pipeline_driver(driver: &str) -> bool {
    driver == "ipu3-cio2"
}

/// The sensor feeding a capture node and how it is connected.
#[derive(Debug, Clone)]
pub struct RawSensor {
    /// Entity name, e.g. "ov7251 3-0060".
    pub name: String,
    /// Current bus format of the sensor's source pad.
    pub width: u32,
    pub height: u32,
    pub code: u32,
    media: PathBuf,
    link: media_link_desc,
    sensor_subdev: PathBuf,
    receiver_subdev: PathBuf,
}

impl RawSensor {
    /// Greyscale bus formats (MEDIA_BUS_FMT_Y8/Y10/Y12/Y14/Y16): an IR sensor.
    pub fn is_mono(&self) -> bool {
        matches!(
            self.code,
            0x2001 // Y8_1X8
                | 0x200a // Y10_1X10
                | 0x2013 // Y12_1X12
                | 0x202d // Y14_1X14
                | 0x202e // Y16_1X16
        )
    }

    /// Enables the sensor → receiver link and sets the receiver's sink pad to the sensor
    /// format. Idempotent.
    pub fn prepare(&self) -> Result<()> {
        if self.link.flags & MEDIA_LNK_FL_ENABLED == 0 {
            let media = open(&self.media)?;
            let mut l = self.link;
            l.flags |= MEDIA_LNK_FL_ENABLED;
            ioctl(media.as_raw_fd(), MEDIA_IOC_SETUP_LINK, &mut l)
                .map_err(|e| Error::io(&self.media, e))?;
        }
        let sensor = open(&self.sensor_subdev)?;
        let mut f = subdev_format(self.link.source.index);
        ioctl(sensor.as_raw_fd(), VIDIOC_SUBDEV_G_FMT, &mut f)
            .map_err(|e| Error::io(&self.sensor_subdev, e))?;
        let receiver = open(&self.receiver_subdev)?;
        let mut r = subdev_format(self.link.sink.index);
        r.format = f.format;
        ioctl(receiver.as_raw_fd(), VIDIOC_SUBDEV_S_FMT, &mut r)
            .map_err(|e| Error::io(&self.receiver_subdev, e))?;
        if (r.format.width, r.format.height, r.format.code)
            != (f.format.width, f.format.height, f.format.code)
        {
            return Err(Error::Unsupported {
                path: self.receiver_subdev.clone(),
                what: format!(
                    "receiver refused the sensor format {}x{} code {:#x}",
                    f.format.width, f.format.height, f.format.code
                ),
            });
        }
        Ok(())
    }
}

fn subdev_format(pad: u16) -> v4l2_subdev_format {
    let mut f: v4l2_subdev_format = zeroed();
    f.which = V4L2_SUBDEV_FORMAT_ACTIVE;
    f.pad = pad as u32;
    f
}

fn open(path: &Path) -> Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags_cloexec()
        .open(path)
        .map_err(|e| Error::io(path, e))
}

trait CloExec {
    fn custom_flags_cloexec(&mut self) -> &mut Self;
}
impl CloExec for OpenOptions {
    fn custom_flags_cloexec(&mut self) -> &mut Self {
        use std::os::unix::fs::OpenOptionsExt;
        self.custom_flags(libc::O_CLOEXEC)
    }
}

struct Entity {
    id: u32,
    name: String,
    dev: Option<(u32, u32)>,
    pads: u16,
    links: u16,
}

/// `/dev` node of a character device number, from sysfs.
fn dev_node(major: u32, minor: u32) -> Option<PathBuf> {
    let uevent = fs::read_to_string(format!("/sys/dev/char/{major}:{minor}/uevent")).ok()?;
    uevent
        .lines()
        .find_map(|l| l.strip_prefix("DEVNAME="))
        .map(|n| Path::new("/dev").join(n))
}

fn dev_number(sysfs_dev: &Path) -> Option<(u32, u32)> {
    let s = fs::read_to_string(sysfs_dev).ok()?;
    let (a, b) = s.trim().split_once(':')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// Finds the raw sensor upstream of a capture node (`/dev/videoN`), if the node belongs to
/// a media pipeline. `None` when there is no media device or no sensor linked.
pub fn sensor_for(video: &Path) -> Option<RawSensor> {
    let node = video.file_name()?.to_str()?;
    let sys = Path::new("/sys/class/video4linux").join(node);
    let video_dev = dev_number(&sys.join("dev"))?;
    let media = fs::read_dir(sys.join("device"))
        .ok()?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .find(|n| n.starts_with("media"))
        .map(|n| Path::new("/dev").join(n))?;
    let file = open(&media).ok()?;
    let fd = file.as_raw_fd();

    let mut entities = Vec::new();
    let mut id = 0u32;
    loop {
        let mut d: media_entity_desc = zeroed();
        d.id = id | MEDIA_ENT_ID_FLAG_NEXT;
        if ioctl(fd, MEDIA_IOC_ENUM_ENTITIES, &mut d).is_err() {
            break;
        }
        id = d.id;
        let dev = (d.dev[0] != 0 || d.dev[1] != 0).then_some((d.dev[0], d.dev[1]));
        entities.push(Entity {
            id: d.id,
            name: cstr(&d.name),
            dev,
            pads: d.pads,
            links: d.links,
        });
    }

    // Every link, enumerated from its source entity.
    let mut links: Vec<media_link_desc> = Vec::new();
    for e in &entities {
        let mut pads = vec![zeroed::<media_pad_desc>(); e.pads as usize];
        let mut ls = vec![zeroed::<media_link_desc>(); e.links as usize];
        let mut q = media_links_enum {
            entity: e.id,
            pads: pads.as_mut_ptr(),
            links: ls.as_mut_ptr(),
            reserved: [0; 4],
        };
        if ioctl(fd, MEDIA_IOC_ENUM_LINKS, &mut q).is_ok() {
            links.extend(ls.into_iter().filter(|l| l.source.entity == e.id));
        }
    }

    let entity = |id: u32| entities.iter().find(|e| e.id == id);
    let capture = entities.iter().find(|e| e.dev == Some(video_dev))?;
    let to_capture = links.iter().find(|l| l.sink.entity == capture.id)?;
    let receiver = entity(to_capture.source.entity)?;
    // Several sensors may be wired to one receiver: prefer the enabled link.
    let mut candidates: Vec<&media_link_desc> = links
        .iter()
        .filter(|l| l.sink.entity == receiver.id && entity(l.source.entity).is_some())
        .collect();
    candidates.sort_by_key(|l| l.flags & MEDIA_LNK_FL_ENABLED == 0);
    let link = **candidates.first()?;
    let sensor = entity(link.source.entity)?;
    let sensor_subdev = sensor.dev.and_then(|(a, b)| dev_node(a, b))?;
    let receiver_subdev = receiver.dev.and_then(|(a, b)| dev_node(a, b))?;

    let sd = open(&sensor_subdev).ok()?;
    let mut f = subdev_format(link.source.index);
    ioctl(sd.as_raw_fd(), VIDIOC_SUBDEV_G_FMT, &mut f).ok()?;

    Some(RawSensor {
        name: sensor.name.clone(),
        width: f.format.width,
        height: f.format.height,
        code: f.format.code,
        media,
        link,
        sensor_subdev,
        receiver_subdev,
    })
}
