//! Matching embeddings against enrolled templates.

use crate::config::{Threshold, ThresholdLevel};

/// Cosine-similarity thresholds for SFace on aligned IR crops. Provisional values above
/// SFace's LFW operating point (0.363) to target a much lower false-accept rate; refined
/// with `ryface bench` measurements.
pub fn threshold_value(t: Threshold) -> f32 {
    match t {
        Threshold::Value(v) => v,
        Threshold::Named(ThresholdLevel::Strict) => 0.56,
        Threshold::Named(ThresholdLevel::Standard) => 0.50,
        Threshold::Named(ThresholdLevel::Relaxed) => 0.44,
    }
}

/// Best similarity of `probe` against any stored embedding.
pub fn best_score<'a>(
    probe: &[f32],
    templates: impl IntoIterator<Item = &'a [f32]>,
) -> Option<f32> {
    templates
        .into_iter()
        .map(|t| ryface_vision::cosine(probe, t))
        .max_by(f32::total_cmp)
}

/// Best similarity of `probe` against `(embedding, payload)` pairs, returning both the
/// score and the matched payload (e.g. a template set's enrolled attention baseline).
pub fn best_match<T: Copy>(probe: &[f32], entries: &[(&[f32], T)]) -> Option<(f32, T)> {
    entries
        .iter()
        .map(|(tpl, meta)| (ryface_vision::cosine(probe, tpl), *meta))
        .max_by(|a, b| a.0.total_cmp(&b.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn best_of_templates() {
        let a = [1.0, 0.0];
        let b = [0.0, 1.0];
        let p = [0.6, 0.8];
        assert_eq!(best_score(&p, [&a[..], &b[..]]), Some(0.8));
        assert_eq!(best_score(&p, std::iter::empty()), None);
    }

    #[test]
    fn named_thresholds_are_ordered() {
        let s = threshold_value(Threshold::Named(ThresholdLevel::Strict));
        let m = threshold_value(Threshold::Named(ThresholdLevel::Standard));
        let r = threshold_value(Threshold::Named(ThresholdLevel::Relaxed));
        assert!(s > m && m > r && r > 0.363);
    }
}
