fn main() {
    println!("cargo:rerun-if-changed=src/ort_shim.c");
    println!("cargo:rerun-if-env-changed=ORT_INCLUDE_DIR");
    println!("cargo:rerun-if-env-changed=ORT_LIB_DIR");

    #[cfg(feature = "ort")]
    compile_ort_shim();
}

#[cfg(feature = "ort")]
fn compile_ort_shim() {
    let mut build = cc::Build::new();
    build.file("src/ort_shim.c").opt_level(2).warnings(true);

    let mut include_dirs: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(inc) = std::env::var("ORT_INCLUDE_DIR") {
        include_dirs.push(std::path::PathBuf::from(inc));
    } else if let Some((incs, libs)) = probe_pkg_config() {
        for inc in incs {
            include_dirs.push(std::path::PathBuf::from(inc));
        }
        for lib in libs {
            println!("cargo:rustc-link-search=native={lib}");
        }
    } else {
        for candidate in [
            "/usr/include/onnxruntime",
            "/usr/include/onnxruntime/core/session",
            "/usr/local/include/onnxruntime",
            "/usr/local/include/onnxruntime/core/session",
        ] {
            let p = std::path::Path::new(candidate);
            if p.is_dir() {
                include_dirs.push(p.to_path_buf());
            }
        }
    }

    let has_header = include_dirs
        .iter()
        .any(|d| d.join("onnxruntime_c_api.h").is_file())
        || std::path::Path::new("/usr/include/onnxruntime_c_api.h").is_file()
        || std::path::Path::new("/usr/local/include/onnxruntime_c_api.h").is_file();
    if !has_header {
        panic!(
            "feature `ort` requires ONNX Runtime C headers (`onnxruntime_c_api.h`) and \
             `libonnxruntime.so`. Install your distribution's onnxruntime development package, \
             set ORT_INCLUDE_DIR / ORT_LIB_DIR, or build without `--features ort` to use the \
             pure-Rust `tract` backend."
        );
    }

    for inc in &include_dirs {
        build.include(inc);
    }
    if let Ok(lib) = std::env::var("ORT_LIB_DIR") {
        println!("cargo:rustc-link-search=native={lib}");
    }

    build.compile("ryface_ort_shim");
    println!("cargo:rustc-link-lib=onnxruntime");
}

#[cfg(feature = "ort")]
fn probe_pkg_config() -> Option<(Vec<String>, Vec<String>)> {
    for pkg in ["libonnxruntime", "onnxruntime"] {
        let Ok(out) = std::process::Command::new("pkg-config")
            .args(["--cflags", "--libs-only-L", pkg])
            .output()
        else {
            return None;
        };
        if !out.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut incs = Vec::new();
        let mut libs = Vec::new();
        for tok in text.split_whitespace() {
            if let Some(p) = tok.strip_prefix("-I") {
                incs.push(p.to_string());
            } else if let Some(p) = tok.strip_prefix("-L") {
                libs.push(p.to_string());
            }
        }
        return Some((incs, libs));
    }
    None
}
