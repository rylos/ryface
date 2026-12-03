//! Memory-mapped streaming capture.

use crate::device::{ActiveFormat, Device};
use crate::frame::{self, Frame};
use crate::sys::*;
use crate::{Error, Result};
use std::time::{Duration, Instant};

struct Mapping {
    ptr: *mut libc::c_void,
    len: usize,
}

/// A running capture stream. Stops streaming and unmaps buffers on drop.
pub struct Stream {
    device: Device,
    format: ActiveFormat,
    buffers: Vec<Mapping>,
    /// Plane descriptor the driver fills on multi-planar nodes (one plane).
    plane: Box<v4l2_plane>,
}

impl std::fmt::Debug for Stream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stream")
            .field("device", &self.device.path())
            .field("format", &self.format)
            .field("buffers", &self.buffers.len())
            .finish()
    }
}

// SAFETY: the mappings are only touched through &mut self.
unsafe impl Send for Stream {}

const BUFFER_COUNT: u32 = 4;

impl Stream {
    /// Allocates buffers and starts streaming with the device's current format.
    pub fn start(device: Device, format: ActiveFormat) -> Result<Self> {
        let mut req: v4l2_requestbuffers = zeroed();
        req.count = BUFFER_COUNT;
        req.type_ = device.buf_type();
        req.memory = V4L2_MEMORY_MMAP;
        device.ioctl(VIDIOC_REQBUFS, &mut req)?;
        if req.count == 0 {
            return Err(Error::Unsupported {
                path: device.path().to_path_buf(),
                what: "driver allocated no buffers".into(),
            });
        }
        let mut stream = Stream {
            device,
            format,
            buffers: Vec::new(),
            plane: Box::new(zeroed()),
        };
        for index in 0..req.count {
            let mut buf = stream.buffer(index);
            stream.device.ioctl(VIDIOC_QUERYBUF, &mut buf)?;
            let (len, offset) = if stream.device.is_mplane() {
                // SAFETY: QUERYBUF filled the plane descriptor `buf` points to.
                (stream.plane.length, unsafe { stream.plane.m.mem_offset })
            } else {
                // SAFETY: single-planar buffers report their offset in `m.offset`.
                (buf.length, unsafe { buf.m.offset })
            };
            // SAFETY: mapping a driver buffer at the offset it reported.
            let ptr = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    len as usize,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    stream.device.fd(),
                    offset as libc::off_t,
                )
            };
            if ptr == libc::MAP_FAILED {
                return Err(Error::io(
                    stream.device.path(),
                    std::io::Error::last_os_error(),
                ));
            }
            stream.buffers.push(Mapping {
                ptr,
                len: len as usize,
            });
            stream.device.ioctl(VIDIOC_QBUF, &mut buf)?;
        }
        let mut ty: libc::c_int = stream.device.buf_type() as libc::c_int;
        stream.device.ioctl(VIDIOC_STREAMON, &mut ty)?;
        Ok(stream)
    }

    /// A buffer descriptor; on multi-planar nodes it points at `self.plane`, which the
    /// driver fills during the ioctl.
    fn buffer(&mut self, index: u32) -> v4l2_buffer {
        let mut b: v4l2_buffer = zeroed();
        b.index = index;
        b.type_ = self.device.buf_type();
        b.memory = V4L2_MEMORY_MMAP;
        if self.device.is_mplane() {
            *self.plane = zeroed();
            b.m.planes = (&mut *self.plane as *mut v4l2_plane).cast();
            b.length = 1;
        }
        b
    }

    pub fn format(&self) -> ActiveFormat {
        self.format
    }

    pub fn device(&self) -> &Device {
        &self.device
    }

    /// A frame that is already waiting in the driver queue, without blocking; `None` when
    /// the queue is empty. Corrupt buffers are skipped.
    pub fn try_frame(&mut self) -> Result<Option<Frame>> {
        loop {
            match self.dequeue()? {
                None => return Ok(None),
                Some(Ok(f)) => return Ok(Some(f)),
                Some(Err(_)) => continue,
            }
        }
    }

    /// Dequeues one buffer if one is ready: `None` = queue empty, `Some(Err)` = corrupt.
    fn dequeue(&mut self) -> Result<Option<std::result::Result<Frame, frame::DecodeError>>> {
        let mut buf = self.buffer(0);
        match self.device.ioctl(VIDIOC_DQBUF, &mut buf) {
            Ok(()) => {}
            Err(Error::Io { source, .. }) if source.raw_os_error() == Some(libc::EAGAIN) => {
                return Ok(None);
            }
            Err(Error::Io { source, .. }) if source.raw_os_error() == Some(libc::ENODEV) => {
                return Err(Error::Disconnected(self.device.path().to_path_buf()));
            }
            Err(e) => return Err(e),
        }
        let decoded = {
            let m = &self.buffers[buf.index as usize];
            let (start, used) = if self.device.is_mplane() {
                let p = &*self.plane;
                let off = (p.data_offset as usize).min(m.len);
                (off, (p.bytesused as usize).min(m.len).saturating_sub(off))
            } else {
                (0, (buf.bytesused as usize).min(m.len))
            };
            // SAFETY: the driver filled `used` bytes of this mapping and handed it to us.
            let data = unsafe { std::slice::from_raw_parts((m.ptr as *const u8).add(start), used) };
            let ts = Duration::new(
                buf.timestamp.tv_sec.max(0) as u64,
                (buf.timestamp.tv_usec.max(0) as u32) * 1000,
            );
            frame::decode(&self.format, data, buf.sequence, ts)
        };
        let mut buf = self.buffer(buf.index);
        self.device.ioctl(VIDIOC_QBUF, &mut buf)?;
        Ok(Some(decoded))
    }

    /// Waits for the next frame. Corrupt buffers (e.g. a broken MJPEG) are skipped
    /// until the deadline.
    pub fn next_frame(&mut self, timeout: Duration) -> Result<Frame> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::Timeout(self.device.path().to_path_buf()));
            }
            let mut pfd = libc::pollfd {
                fd: self.device.fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let ms = left.as_millis().min(i32::MAX as u128) as i32;
            // SAFETY: one valid pollfd.
            let r = unsafe { libc::poll(&mut pfd, 1, ms) };
            if r < 0 {
                let e = std::io::Error::last_os_error();
                if e.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(Error::io(self.device.path(), e));
            }
            if r == 0 {
                continue;
            }
            if pfd.revents & (libc::POLLERR | libc::POLLHUP) != 0 {
                return Err(Error::Disconnected(self.device.path().to_path_buf()));
            }
            match self.dequeue()? {
                Some(Ok(f)) => return Ok(f),
                Some(Err(_)) | None => continue,
            }
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let mut ty: libc::c_int = self.device.buf_type() as libc::c_int;
        let _ = self.device.ioctl(VIDIOC_STREAMOFF, &mut ty);
        for m in &self.buffers {
            // SAFETY: unmapping what we mapped.
            unsafe {
                libc::munmap(m.ptr, m.len);
            }
        }
        let mut req: v4l2_requestbuffers = zeroed();
        req.type_ = self.device.buf_type();
        req.memory = V4L2_MEMORY_MMAP;
        let _ = self.device.ioctl(VIDIOC_REQBUFS, &mut req);
    }
}
