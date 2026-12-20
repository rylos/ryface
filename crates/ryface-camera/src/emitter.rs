//! IR emitter control through UVC extension units.
//!
//! Many Windows Hello cameras only light their IR emitter after a vendor-specific
//! extension-unit (XU) control is set. The values per camera are the same ones the
//! linux-enable-ir-emitter project discovers (`unit`, `selector`, `control` bytes),
//! so its configurations can be copied into ryface's config as they are.

use crate::device::Device;
use crate::sys::*;
use crate::{Error, Result};
use std::path::Path;

/// One extension-unit control to set when the camera starts.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct XuControl {
    pub unit: u8,
    pub selector: u8,
    pub control: Vec<u8>,
}

fn query(dev: &Device, unit: u8, selector: u8, q: u8, data: &mut [u8]) -> Result<()> {
    let mut x = uvc_xu_control_query {
        unit,
        selector,
        query: q,
        size: data.len() as u16,
        data: data.as_mut_ptr(),
    };
    dev.ioctl(UVCIOC_CTRL_QUERY, &mut x)
}

/// Length in bytes of an XU control, as reported by the camera.
pub fn control_len(dev: &Device, unit: u8, selector: u8) -> Result<u16> {
    let mut b = [0u8; 2];
    query(dev, unit, selector, UVC_GET_LEN, &mut b)?;
    Ok(u16::from_le_bytes(b))
}

/// Current value of an XU control.
pub fn get(dev: &Device, unit: u8, selector: u8) -> Result<Vec<u8>> {
    let len = control_len(dev, unit, selector)?;
    let mut v = vec![0u8; len as usize];
    query(dev, unit, selector, UVC_GET_CUR, &mut v)?;
    Ok(v)
}

/// A camera whose emitter needs a known command, applied when the configuration gives none.
struct Known {
    vendor: u16,
    product: u16,
    unit: u8,
    selector: u8,
    control: &'static [u8],
    /// Where the values come from.
    source: &'static str,
}

/// Cameras confirmed by a user report. Only add entries tested on real hardware: a wrong
/// value is harmless (it is within the camera's own range) but would hide the hint to
/// configure `emitter_controls`.
const KNOWN: &[Known] = &[Known {
    vendor: 0x0c45,
    product: 0x6a15,
    unit: 4,
    selector: 6,
    control: &[1, 3, 2, 0, 0, 0, 0, 0, 0],
    source: "Microdia Integrated_Webcam_HD, Dell Precision 5570 (ryface#1)",
}];

/// USB vendor and product id of a `/dev/videoN` node, from sysfs.
pub fn usb_id(video: &Path) -> Option<(u16, u16)> {
    let name = video.file_name()?;
    let usb = Path::new("/sys/class/video4linux")
        .join(name)
        .join("device/..");
    let hex = |f: &str| {
        let s = std::fs::read_to_string(usb.join(f)).ok()?;
        u16::from_str_radix(s.trim(), 16).ok()
    };
    Some((hex("idVendor")?, hex("idProduct")?))
}

/// Built-in emitter controls for a known camera, with a description of the camera.
pub fn known_for(video: &Path) -> Option<(Vec<XuControl>, &'static str)> {
    let (v, p) = usb_id(video)?;
    let k = KNOWN.iter().find(|k| k.vendor == v && k.product == p)?;
    Some((
        vec![XuControl {
            unit: k.unit,
            selector: k.selector,
            control: k.control.to_vec(),
        }],
        k.source,
    ))
}

/// Applies the configured controls. Values whose length does not match what the camera
/// reports are refused instead of being sent.
pub fn apply(dev: &Device, controls: &[XuControl]) -> Result<()> {
    for c in controls {
        let len = control_len(dev, c.unit, c.selector)?;
        if len as usize != c.control.len() {
            return Err(Error::Unsupported {
                path: dev.path().to_path_buf(),
                what: format!(
                    "emitter control unit {} selector {} has {} bytes, config has {}",
                    c.unit,
                    c.selector,
                    len,
                    c.control.len()
                ),
            });
        }
        let mut v = c.control.clone();
        query(dev, c.unit, c.selector, UVC_SET_CUR, &mut v)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_table_is_sane() {
        for k in KNOWN {
            assert!(!k.control.is_empty() && k.unit > 0 && k.selector > 0);
            let dup = KNOWN
                .iter()
                .filter(|o| o.vendor == k.vendor && o.product == k.product)
                .count();
            assert_eq!(dup, 1, "{:04x}:{:04x} listed twice", k.vendor, k.product);
        }
    }

    #[test]
    fn no_usb_id_for_missing_node() {
        assert_eq!(usb_id(Path::new("/dev/video-ryface-none")), None);
        assert!(known_for(Path::new("/dev/video-ryface-none")).is_none());
    }
}
