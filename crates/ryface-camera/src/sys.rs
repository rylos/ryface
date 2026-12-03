//! Minimal V4L2 and uvcvideo kernel ABI, written by hand from
//! `include/uapi/linux/videodev2.h` and `include/uapi/linux/uvcvideo.h`.
//!
//! Only what ryface needs. Struct sizes are checked at compile time for 64-bit
//! targets, so a layout mistake cannot reach a running system.

#![allow(non_camel_case_types, dead_code)]

use std::mem::size_of;

// ---- ioctl number encoding (asm-generic, used by x86_64 and aarch64) ----

const IOC_NRBITS: u64 = 8;
const IOC_TYPEBITS: u64 = 8;
const IOC_SIZEBITS: u64 = 14;
const IOC_NRSHIFT: u64 = 0;
const IOC_TYPESHIFT: u64 = IOC_NRSHIFT + IOC_NRBITS;
const IOC_SIZESHIFT: u64 = IOC_TYPESHIFT + IOC_TYPEBITS;
const IOC_DIRSHIFT: u64 = IOC_SIZESHIFT + IOC_SIZEBITS;
const IOC_WRITE: u64 = 1;
const IOC_READ: u64 = 2;

const fn ioc(dir: u64, ty: u8, nr: u8, size: usize) -> u64 {
    (dir << IOC_DIRSHIFT)
        | ((ty as u64) << IOC_TYPESHIFT)
        | ((nr as u64) << IOC_NRSHIFT)
        | ((size as u64) << IOC_SIZESHIFT)
}
const fn ior<T>(ty: u8, nr: u8) -> u64 {
    ioc(IOC_READ, ty, nr, size_of::<T>())
}
const fn iow<T>(ty: u8, nr: u8) -> u64 {
    ioc(IOC_WRITE, ty, nr, size_of::<T>())
}
const fn iowr<T>(ty: u8, nr: u8) -> u64 {
    ioc(IOC_READ | IOC_WRITE, ty, nr, size_of::<T>())
}

// ---- constants ----

pub const V4L2_CAP_VIDEO_CAPTURE: u32 = 0x0000_0001;
pub const V4L2_CAP_VIDEO_CAPTURE_MPLANE: u32 = 0x0000_1000;
pub const V4L2_CAP_STREAMING: u32 = 0x0400_0000;
pub const V4L2_CAP_DEVICE_CAPS: u32 = 0x8000_0000;

pub const V4L2_BUF_TYPE_VIDEO_CAPTURE: u32 = 1;
pub const V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE: u32 = 9;
pub const V4L2_MEMORY_MMAP: u32 = 1;
pub const V4L2_FIELD_ANY: u32 = 0;
pub const V4L2_FIELD_NONE: u32 = 1;

pub const V4L2_FRMSIZE_TYPE_DISCRETE: u32 = 1;
pub const V4L2_FRMIVAL_TYPE_DISCRETE: u32 = 1;

pub const V4L2_FMT_FLAG_COMPRESSED: u32 = 0x0001;

pub const fn fourcc(a: u8, b: u8, c: u8, d: u8) -> u32 {
    (a as u32) | ((b as u32) << 8) | ((c as u32) << 16) | ((d as u32) << 24)
}

pub const PIX_GREY: u32 = fourcc(b'G', b'R', b'E', b'Y');
pub const PIX_Y10: u32 = fourcc(b'Y', b'1', b'0', b' ');
pub const PIX_Y12: u32 = fourcc(b'Y', b'1', b'2', b' ');
pub const PIX_Y16: u32 = fourcc(b'Y', b'1', b'6', b' ');
pub const PIX_YUYV: u32 = fourcc(b'Y', b'U', b'Y', b'V');
pub const PIX_MJPG: u32 = fourcc(b'M', b'J', b'P', b'G');
/// 10-bit greyscale packed by the Intel IPU3 CIO2 (25 pixels in 32 bytes).
pub const PIX_IPU3_Y10: u32 = fourcc(b'i', b'p', b'3', b'y');

// uvcvideo extension unit queries
pub const UVC_SET_CUR: u8 = 0x01;
pub const UVC_GET_CUR: u8 = 0x81;
pub const UVC_GET_MIN: u8 = 0x82;
pub const UVC_GET_MAX: u8 = 0x83;
pub const UVC_GET_RES: u8 = 0x84;
pub const UVC_GET_LEN: u8 = 0x85;
pub const UVC_GET_INFO: u8 = 0x86;
pub const UVC_GET_DEF: u8 = 0x87;

// ---- structures ----

#[repr(C)]
#[derive(Clone, Copy)]
pub struct v4l2_capability {
    pub driver: [u8; 16],
    pub card: [u8; 32],
    pub bus_info: [u8; 32],
    pub version: u32,
    pub capabilities: u32,
    pub device_caps: u32,
    pub reserved: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct v4l2_fmtdesc {
    pub index: u32,
    pub type_: u32,
    pub flags: u32,
    pub description: [u8; 32],
    pub pixelformat: u32,
    pub mbus_code: u32,
    pub reserved: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct v4l2_frmsizeenum {
    pub index: u32,
    pub pixel_format: u32,
    pub type_: u32,
    /// discrete: [width, height]; stepwise: [min_w, max_w, step_w, min_h, max_h, step_h]
    pub size: [u32; 6],
    pub reserved: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct v4l2_frmivalenum {
    pub index: u32,
    pub pixel_format: u32,
    pub width: u32,
    pub height: u32,
    pub type_: u32,
    /// discrete: [numerator, denominator]; stepwise: min, max, step fractions
    pub ival: [u32; 6],
    pub reserved: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct v4l2_pix_format {
    pub width: u32,
    pub height: u32,
    pub pixelformat: u32,
    pub field: u32,
    pub bytesperline: u32,
    pub sizeimage: u32,
    pub colorspace: u32,
    pub priv_: u32,
    pub flags: u32,
    pub ycbcr_enc: u32,
    pub quantization: u32,
    pub xfer_func: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct v4l2_plane_pix_format {
    pub sizeimage: u32,
    pub bytesperline: u32,
    pub reserved: [u16; 6],
}

/// Packed in the kernel header; the layout has no padding, so `repr(C)` matches.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct v4l2_pix_format_mplane {
    pub width: u32,
    pub height: u32,
    pub pixelformat: u32,
    pub field: u32,
    pub colorspace: u32,
    pub plane_fmt: [v4l2_plane_pix_format; 8],
    pub num_planes: u8,
    pub flags: u8,
    pub ycbcr_enc: u8,
    pub quantization: u8,
    pub xfer_func: u8,
    pub reserved: [u8; 7],
}

/// `fmt` is a 200-byte union aligned like a pointer (it contains `v4l2_window`).
#[repr(C)]
#[derive(Clone, Copy)]
pub union v4l2_format_union {
    pub pix: v4l2_pix_format,
    pub pix_mp: v4l2_pix_format_mplane,
    pub raw_data: [u8; 200],
    _align: [usize; 25],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct v4l2_format {
    pub type_: u32,
    pub fmt: v4l2_format_union,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct v4l2_requestbuffers {
    pub count: u32,
    pub type_: u32,
    pub memory: u32,
    pub capabilities: u32,
    pub flags: u8,
    pub reserved: [u8; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct v4l2_timecode {
    pub type_: u32,
    pub flags: u32,
    pub frames: u8,
    pub seconds: u8,
    pub minutes: u8,
    pub hours: u8,
    pub userbits: [u8; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union v4l2_buffer_m {
    pub offset: u32,
    pub userptr: libc::c_ulong,
    pub planes: *mut libc::c_void,
    pub fd: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct v4l2_buffer {
    pub index: u32,
    pub type_: u32,
    pub bytesused: u32,
    pub flags: u32,
    pub field: u32,
    pub timestamp: libc::timeval,
    pub timecode: v4l2_timecode,
    pub sequence: u32,
    pub memory: u32,
    pub m: v4l2_buffer_m,
    pub length: u32,
    pub reserved2: u32,
    pub request_fd: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union v4l2_plane_m {
    pub mem_offset: u32,
    pub userptr: libc::c_ulong,
    pub fd: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct v4l2_plane {
    pub bytesused: u32,
    pub length: u32,
    pub m: v4l2_plane_m,
    pub data_offset: u32,
    pub reserved: [u32; 11],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct v4l2_fract {
    pub numerator: u32,
    pub denominator: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct v4l2_captureparm {
    pub capability: u32,
    pub capturemode: u32,
    pub timeperframe: v4l2_fract,
    pub extendedmode: u32,
    pub readbuffers: u32,
    pub reserved: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union v4l2_streamparm_union {
    pub capture: v4l2_captureparm,
    pub raw_data: [u8; 200],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct v4l2_streamparm {
    pub type_: u32,
    pub parm: v4l2_streamparm_union,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct uvc_xu_control_query {
    pub unit: u8,
    pub selector: u8,
    pub query: u8,
    pub size: u16,
    pub data: *mut u8,
}

// ---- ioctl numbers ----

pub const VIDIOC_QUERYCAP: u64 = ior::<v4l2_capability>(b'V', 0);
pub const VIDIOC_ENUM_FMT: u64 = iowr::<v4l2_fmtdesc>(b'V', 2);
pub const VIDIOC_G_FMT: u64 = iowr::<v4l2_format>(b'V', 4);
pub const VIDIOC_S_FMT: u64 = iowr::<v4l2_format>(b'V', 5);
pub const VIDIOC_REQBUFS: u64 = iowr::<v4l2_requestbuffers>(b'V', 8);
pub const VIDIOC_QUERYBUF: u64 = iowr::<v4l2_buffer>(b'V', 9);
pub const VIDIOC_QBUF: u64 = iowr::<v4l2_buffer>(b'V', 15);
pub const VIDIOC_DQBUF: u64 = iowr::<v4l2_buffer>(b'V', 17);
pub const VIDIOC_STREAMON: u64 = iow::<libc::c_int>(b'V', 18);
pub const VIDIOC_STREAMOFF: u64 = iow::<libc::c_int>(b'V', 19);
pub const VIDIOC_G_PARM: u64 = iowr::<v4l2_streamparm>(b'V', 21);
pub const VIDIOC_S_PARM: u64 = iowr::<v4l2_streamparm>(b'V', 22);
pub const VIDIOC_ENUM_FRAMESIZES: u64 = iowr::<v4l2_frmsizeenum>(b'V', 74);
pub const VIDIOC_ENUM_FRAMEINTERVALS: u64 = iowr::<v4l2_frmivalenum>(b'V', 75);
pub const UVCIOC_CTRL_QUERY: u64 = iowr::<uvc_xu_control_query>(b'u', 0x21);

// ---- media controller (include/uapi/linux/media.h) and subdevs (v4l2-subdev.h) ----

pub const MEDIA_ENT_ID_FLAG_NEXT: u32 = 1 << 31;
pub const MEDIA_LNK_FL_ENABLED: u32 = 1 << 0;
pub const MEDIA_LNK_FL_IMMUTABLE: u32 = 1 << 1;
pub const V4L2_SUBDEV_FORMAT_ACTIVE: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct media_entity_desc {
    pub id: u32,
    pub name: [u8; 32],
    pub type_: u32,
    pub revision: u32,
    pub flags: u32,
    pub group_id: u32,
    pub pads: u16,
    pub links: u16,
    pub reserved: [u32; 4],
    /// Union; for device nodes the first two words are major and minor.
    pub dev: [u32; 46],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct media_pad_desc {
    pub entity: u32,
    pub index: u16,
    pub flags: u32,
    pub reserved: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct media_link_desc {
    pub source: media_pad_desc,
    pub sink: media_pad_desc,
    pub flags: u32,
    pub reserved: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct media_links_enum {
    pub entity: u32,
    pub pads: *mut media_pad_desc,
    pub links: *mut media_link_desc,
    pub reserved: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct v4l2_mbus_framefmt {
    pub width: u32,
    pub height: u32,
    pub code: u32,
    pub field: u32,
    pub colorspace: u32,
    pub ycbcr_enc: u16,
    pub quantization: u16,
    pub xfer_func: u16,
    pub flags: u16,
    pub reserved: [u16; 10],
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct v4l2_subdev_format {
    pub which: u32,
    pub pad: u32,
    pub format: v4l2_mbus_framefmt,
    pub stream: u32,
    pub reserved: [u32; 7],
}

pub const MEDIA_IOC_ENUM_ENTITIES: u64 = iowr::<media_entity_desc>(b'|', 0x01);
pub const MEDIA_IOC_ENUM_LINKS: u64 = iowr::<media_links_enum>(b'|', 0x02);
pub const MEDIA_IOC_SETUP_LINK: u64 = iowr::<media_link_desc>(b'|', 0x03);
pub const VIDIOC_SUBDEV_G_FMT: u64 = iowr::<v4l2_subdev_format>(b'V', 4);
pub const VIDIOC_SUBDEV_S_FMT: u64 = iowr::<v4l2_subdev_format>(b'V', 5);

// ---- layout checks against the kernel ABI (64-bit) ----

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<v4l2_capability>() == 104);
    assert!(size_of::<v4l2_fmtdesc>() == 64);
    assert!(size_of::<v4l2_frmsizeenum>() == 44);
    assert!(size_of::<v4l2_frmivalenum>() == 52);
    assert!(size_of::<v4l2_format>() == 208);
    assert!(size_of::<v4l2_requestbuffers>() == 20);
    assert!(size_of::<v4l2_buffer>() == 88);
    assert!(size_of::<v4l2_streamparm>() == 204);
    assert!(size_of::<uvc_xu_control_query>() == 16);
    assert!(size_of::<v4l2_plane_pix_format>() == 20);
    assert!(size_of::<v4l2_pix_format_mplane>() == 192);
    assert!(size_of::<v4l2_plane>() == 64);
    assert!(size_of::<media_entity_desc>() == 256);
    assert!(size_of::<media_pad_desc>() == 20);
    assert!(size_of::<media_link_desc>() == 52);
    assert!(size_of::<media_links_enum>() == 40);
    assert!(size_of::<v4l2_mbus_framefmt>() == 48);
    assert!(size_of::<v4l2_subdev_format>() == 88);
    assert!(MEDIA_IOC_ENUM_ENTITIES == 0xc100_7c01);
    assert!(MEDIA_IOC_SETUP_LINK == 0xc034_7c03);
    assert!(VIDIOC_SUBDEV_S_FMT == 0xc058_5605);
    // Known values from the kernel headers.
    assert!(VIDIOC_QUERYCAP == 0x8068_5600);
    assert!(VIDIOC_S_FMT == 0xc0d0_5605);
    assert!(VIDIOC_DQBUF == 0xc058_5611);
    assert!(VIDIOC_STREAMON == 0x4004_5612);
    assert!(UVCIOC_CTRL_QUERY == 0xc010_7521);
};

/// Zero-initialised value of a plain C struct.
pub fn zeroed<T: Copy>() -> T {
    // SAFETY: only used for the repr(C) structs above, for which all-zero is valid.
    unsafe { std::mem::zeroed() }
}

/// Runs an ioctl, retrying on EINTR.
pub fn ioctl<T>(fd: libc::c_int, request: u64, arg: &mut T) -> std::io::Result<()> {
    loop {
        // SAFETY: `arg` points to a struct whose size is encoded in `request`.
        let r = unsafe { libc::ioctl(fd, request as _, arg as *mut T) };
        if r != -1 {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        if e.kind() != std::io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

/// Converts a NUL-padded C byte array to a String.
pub fn cstr(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

pub fn fourcc_str(f: u32) -> String {
    f.to_le_bytes()
        .iter()
        .map(|&b| if b.is_ascii_graphic() { b as char } else { ' ' })
        .collect::<String>()
        .trim_end()
        .to_string()
}
