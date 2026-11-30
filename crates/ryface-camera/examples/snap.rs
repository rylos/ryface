//! Saves N consecutive frames as PGM files: `snap <selector> <dir> [n]`.
use ryface_camera::{Camera, OpenOptions};
use std::io::Write;
use std::time::Duration;

fn main() {
    let mut a = std::env::args().skip(1);
    let selector = a
        .next()
        .unwrap_or_else(|| "auto".into())
        .parse()
        .expect("selector");
    let dir = std::path::PathBuf::from(a.next().expect("dir"));
    let n: usize = a.next().map(|s| s.parse().expect("n")).unwrap_or(4);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let mut cam = Camera::open(&OpenOptions {
        selector,
        allow_rgb: true,
        ..Default::default()
    })
    .expect("open");
    for _ in 0..10 {
        cam.next(Duration::from_secs(2)).expect("warmup");
    }
    for i in 0..n {
        let (f, ill) = cam.next(Duration::from_secs(2)).expect("frame");
        let p = dir.join(format!("f{i:02}.pgm"));
        let mut file = std::fs::File::create(&p).expect("create");
        write!(file, "P5\n{} {}\n255\n", f.width, f.height).expect("hdr");
        file.write_all(&f.luma).expect("data");
        println!("{} mean={:.1} {:?}", p.display(), f.mean(), ill);
    }
}
