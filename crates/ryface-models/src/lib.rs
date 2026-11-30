//! Face models embedded in the ryface binaries.
//!
//! Planned for milestone M2: YuNet (detection and landmarks), recognizers (dlib ResNet
//! converted to ONNX for Howdy import, plus one modern permissively licensed model) and
//! the RGB liveness classifier. Models are embedded with `include_bytes!` and their
//! SHA-256 is checked at build time; nothing is downloaded at install or run time.
