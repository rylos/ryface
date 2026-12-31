//! Safe wrapper around `ort_shim.c` (system `libonnxruntime`).

use crate::{Error, Result};
use std::ffi::{CStr, c_char, c_int, c_void};

#[repr(C)]
struct RyfaceOrtSession {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn ryface_ort_session_new(
        model_data: *const c_void,
        model_len: usize,
        intra_threads: c_int,
        err: *mut c_char,
        err_cap: usize,
    ) -> *mut RyfaceOrtSession;
    fn ryface_ort_session_output_count(s: *const RyfaceOrtSession) -> usize;
    fn ryface_ort_session_run(
        s: *const RyfaceOrtSession,
        in_data: *const f32,
        in_elems: usize,
        in_shape: *const i64,
        in_rank: usize,
        out_ptrs: *mut *mut f32,
        out_lens: *mut usize,
        max_outs: usize,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn ryface_ort_free_outputs(out_ptrs: *mut *mut f32, count: usize);
    fn ryface_ort_session_free(s: *mut RyfaceOrtSession);
}

/// An ONNX Runtime CPU session loaded from in-memory ONNX bytes.
pub(crate) struct OrtSession {
    raw: *mut RyfaceOrtSession,
    model: &'static str,
    num_outputs: usize,
}

// SAFETY: `OrtSession::Run` is thread-safe in ONNX Runtime, and `raw` is only freed in `Drop`.
unsafe impl Send for OrtSession {}
unsafe impl Sync for OrtSession {}

impl std::fmt::Debug for OrtSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OrtSession")
            .field("model", &self.model)
            .field("outputs", &self.num_outputs)
            .finish()
    }
}

impl Drop for OrtSession {
    fn drop(&mut self) {
        // SAFETY: `self.raw` was returned by `ryface_ort_session_new` and is owned uniquely.
        unsafe { ryface_ort_session_free(self.raw) };
    }
}

/// Intra-op thread count for ONNX Runtime CPU. Capping at 4 threads avoids hybrid P+E
/// core oversubscription on modern laptops while keeping YuNet+SFace under ~10 ms.
pub(crate) fn default_threads() -> c_int {
    if let Ok(val) = std::env::var("RYFACE_ORT_THREADS")
        && let Ok(n) = val.parse::<c_int>()
        && (1..=32).contains(&n)
    {
        return n;
    }
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    cpus.clamp(1, 4) as c_int
}

fn c_err_string(buf: &[c_char]) -> String {
    // SAFETY: `ort_shim.c` always NUL-terminates `err` with `snprintf`.
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

impl OrtSession {
    pub(crate) fn from_bytes(bytes: &[u8], model: &'static str) -> Result<Self> {
        let mut err = [0 as c_char; 512];
        // SAFETY: `bytes` is a valid byte slice and `err` has capacity `err.len()`.
        let raw = unsafe {
            ryface_ort_session_new(
                bytes.as_ptr().cast(),
                bytes.len(),
                default_threads(),
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if raw.is_null() {
            return Err(Error::Model {
                model,
                message: c_err_string(&err),
            });
        }
        // SAFETY: `raw` is non-null and valid.
        let num_outputs = unsafe { ryface_ort_session_output_count(raw) };
        Ok(Self {
            raw,
            model,
            num_outputs,
        })
    }

    pub(crate) fn run(&self, input: &[f32], shape: &[i64]) -> Result<Vec<Vec<f32>>> {
        struct OutputsGuard {
            ptrs: Vec<*mut f32>,
            count: usize,
        }
        impl Drop for OutputsGuard {
            fn drop(&mut self) {
                if self.count > 0 {
                    // SAFETY: `ptrs[..count]` holds NULL or buffers allocated by `ort_shim.c`.
                    unsafe { ryface_ort_free_outputs(self.ptrs.as_mut_ptr(), self.count) };
                }
            }
        }

        let n = self.num_outputs;
        let mut guard = OutputsGuard {
            ptrs: vec![std::ptr::null_mut::<f32>(); n.max(1)],
            count: n,
        };
        let mut lens = vec![0usize; n.max(1)];
        let mut err = [0 as c_char; 512];
        // SAFETY: all slices and pointers are valid for the duration of the FFI call.
        let rc = unsafe {
            ryface_ort_session_run(
                self.raw,
                input.as_ptr(),
                input.len(),
                shape.as_ptr(),
                shape.len(),
                guard.ptrs.as_mut_ptr(),
                lens.as_mut_ptr(),
                guard.ptrs.len(),
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if rc != 0 {
            return Err(Error::Model {
                model: self.model,
                message: c_err_string(&err),
            });
        }
        let mut outputs = Vec::with_capacity(n);
        for (ptr, &len) in guard.ptrs.iter().take(n).zip(&lens) {
            let slice = if len == 0 {
                &[]
            } else {
                // SAFETY: `ort_shim.c` allocated `len` floats at `*ptr`.
                unsafe { std::slice::from_raw_parts(*ptr, len) }
            };
            outputs.push(slice.to_vec());
        }
        Ok(outputs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_and_corrupt_model_bytes() {
        assert!(OrtSession::from_bytes(&[], "test").is_err());
        assert!(OrtSession::from_bytes(b"not an onnx protobuf", "test").is_err());
    }
}
