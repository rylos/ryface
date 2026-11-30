//! `ryface devices`

use crate::{Failure, Output};

pub fn run(out: &Output) -> Result<(), Failure> {
    let cfg = super::load_config()?;
    let cams = ryface_camera::list();
    let selected = cfg
        .camera
        .device
        .parse::<ryface_camera::Selector>()
        .ok()
        .and_then(|s| {
            s.resolve(&cams, cfg.camera.fallback_rgb)
                .map(|c| c.path.clone())
        });
    if out.json {
        let docs: Vec<serde_json::Value> = cams
            .iter()
            .map(|c| {
                let mut v = serde_json::to_value(c).unwrap_or_default();
                v["stable_name"] = c.stable_name().into();
                v["selected"] = (Some(&c.path) == selected.as_ref()).into();
                v
            })
            .collect();
        out.json_doc(&serde_json::json!({"v": 1, "kind": "devices", "devices": docs}));
        return Ok(());
    }
    if cams.is_empty() {
        println!("No video capture devices found (or none readable by this user).");
        return Ok(());
    }
    for c in &cams {
        let mark = if Some(&c.path) == selected.as_ref() {
            "*"
        } else {
            " "
        };
        let kind = match c.kind {
            ryface_camera::NodeKind::Ir => "IR ",
            ryface_camera::NodeKind::Rgb => "RGB",
            ryface_camera::NodeKind::Unsupported => "-- ",
        };
        let mode = c
            .preferred_mode()
            .map(|(f, w, h)| format!("{} {w}x{h}", format!("{f:?}").to_uppercase()))
            .unwrap_or_else(|| "no usable format".into());
        let virt = if c.virtual_device { "  (virtual)" } else { "" };
        println!(
            "{mark} {:<12} {kind}  {:<26} {mode}{virt}",
            c.path.display(),
            c.card
        );
        println!("    {}", c.stable_name());
    }
    if selected.is_none() {
        println!(
            "\nNo camera matches camera.device = {:?}.",
            cfg.camera.device
        );
    } else {
        println!(
            "\n* = camera used by ryface (camera.device = {:?})",
            cfg.camera.device
        );
    }
    Ok(())
}
