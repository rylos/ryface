//! Camera layer of ryface.
//!
//! Planned for milestone M1 (see `docs/phase0/06-roadmap.md`): V4L2 discovery and
//! capture (GREY, Y10, Y16, YUYV, MJPG), IR node detection, stable addressing through
//! `/dev/v4l/by-id`, IR emitter control (UVC extension units) and raw sensor sources
//! such as the OV7251 (10-bit unpacking, lit-frame selection, rotation).
//!
//! Only kernel interfaces are used: no libv4l, no OpenCV.
