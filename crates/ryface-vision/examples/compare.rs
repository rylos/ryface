//! Runs detection + embedding on JPEG files and prints what OpenCV's reference script
//! prints, for side-by-side comparison: `compare a.jpg b.jpg ...`
use ryface_vision::{Detector, Embedder, Image, align_face, cosine};
use std::time::Instant;

fn load(p: &str) -> Image {
    use zune_jpeg::JpegDecoder;
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;
    let bytes = std::fs::read(p).expect("read");
    let mut d = JpegDecoder::new_with_options(
        ZCursor::new(&bytes[..]),
        DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB),
    );
    let px = d.decode().expect("decode");
    let info = d.info().expect("info");
    Image::rgb(info.width as u32, info.height as u32, px).expect("image")
}

fn main() {
    let t = Instant::now();
    let det = Detector::new().expect("yunet");
    let emb = Embedder::new().expect("sface");
    eprintln!("models ready in {:?}", t.elapsed());
    let mut feats = Vec::new();
    for p in std::env::args().skip(1) {
        let img = load(&p);
        let t = Instant::now();
        let faces = det.detect(&img).expect("detect");
        let td = t.elapsed();
        let name = p.rsplit('/').next().unwrap_or(&p).to_string();
        let Some(f) = faces.first() else {
            println!("{name} no face");
            continue;
        };
        let t = Instant::now();
        let al = align_face(&img, &f.landmarks);
        let e = emb.embed(&al).expect("embed");
        let te = t.elapsed();
        println!(
            "{name} ({}, {}, {}, [{:.2}, {:.2}, {:.2}, {:.2}], {:.2})  detect {:?} embed {:?}",
            img.width,
            img.height,
            faces.len(),
            f.bbox[0],
            f.bbox[1],
            f.bbox[2],
            f.bbox[3],
            f.score,
            td,
            te
        );
        feats.push((name, e));
    }
    for (i, (a, ea)) in feats.iter().enumerate() {
        for (b, eb) in feats.iter().skip(i + 1) {
            println!("cos {:.3}  {a} | {b}", cosine(ea, eb));
        }
    }
}
