//! IR emitter control through UVC extension units.
//!
//! Many Windows Hello cameras only light their IR emitter after a vendor-specific
//! extension-unit (XU) control is set. The values per camera are the same ones the
//! linux-enable-ir-emitter project discovers (`unit`, `selector`, `control` bytes),
//! so its configurations can be copied into ryface's config as they are.

use crate::device::Device;
use crate::sys::*;
use crate::{Error, Result};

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
