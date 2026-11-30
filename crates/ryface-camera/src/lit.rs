//! Selection of emitter-lit frames.
//!
//! Some IR cameras (pc-work's "HD Camera" IR node, the Surface OV7251) pulse the emitter
//! on every other frame. Unlit frames are useless for recognition but valuable for
//! liveness (the lit/unlit difference), so the selector labels both.
//!
//! Detection: over a short window, consecutive brightness differences must alternate in
//! sign and be clearly larger than sensor noise. A brightness ratio alone is not enough:
//! ambient IR (daylight) shrinks the ratio to ~1.3 while the alternation stays obvious.

/// Classification of a frame by emitter state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Illumination {
    /// The camera does not alternate (or not decided yet): the frame is usable.
    Steady,
    /// Emitter on.
    Lit,
    /// Emitter off.
    Unlit,
}

/// Detects alternating emitter frames from their mean brightness.
#[derive(Debug, Clone, Default)]
pub struct LitSelector {
    history: Vec<f32>,
    alternating: bool,
}

const WINDOW: usize = 6;

impl LitSelector {
    pub fn new() -> Self {
        Self::default()
    }

    /// True while alternation is detected.
    pub fn is_alternating(&self) -> bool {
        self.alternating
    }

    /// Classifies a frame given its mean brightness (0–255).
    pub fn push(&mut self, mean: f32) -> Illumination {
        let prev = self.history.last().copied();
        self.history.push(mean);
        if self.history.len() > WINDOW {
            self.history.remove(0);
        }
        if self.history.len() == WINDOW {
            self.alternating = alternates(&self.history);
        }
        match prev {
            Some(p) if self.alternating => {
                if mean >= p {
                    Illumination::Lit
                } else {
                    Illumination::Unlit
                }
            }
            _ => Illumination::Steady,
        }
    }
}

fn alternates(h: &[f32]) -> bool {
    let avg = h.iter().sum::<f32>() / h.len() as f32;
    let min_step = (avg * 0.08).max(3.0);
    let d: Vec<f32> = h.windows(2).map(|w| w[1] - w[0]).collect();
    d.iter().all(|x| x.abs() >= min_step) && d.windows(2).all(|w| w[0].signum() != w[1].signum())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(seq: &[f32]) -> (LitSelector, Vec<Illumination>) {
        let mut s = LitSelector::new();
        let out = seq.iter().map(|&m| s.push(m)).collect();
        (s, out)
    }

    #[test]
    fn steady_camera() {
        let (s, out) = run(&[80.0, 82.0, 79.0, 81.0, 80.0, 83.0, 80.0]);
        assert!(!s.is_alternating());
        assert!(out.iter().all(|i| *i == Illumination::Steady));
    }

    #[test]
    fn alternating_camera_dark_room() {
        let (s, out) = run(&[120.0, 20.0, 118.0, 22.0, 121.0, 19.0, 119.0, 21.0]);
        assert!(s.is_alternating());
        assert_eq!(&out[6..], &[Illumination::Lit, Illumination::Unlit]);
    }

    #[test]
    fn alternating_camera_daylight() {
        // measured on pc-work's IR node with ambient light: ratio only ~1.3
        let (s, out) = run(&[41.0, 53.7, 41.2, 53.9, 41.2, 53.8, 41.1]);
        assert!(s.is_alternating());
        assert_eq!(out[6], Illumination::Unlit);
    }

    #[test]
    fn stops_alternating() {
        let (s, _) = run(&[
            120.0, 20.0, 118.0, 22.0, 121.0, 19.0, 60.0, 61.0, 60.0, 62.0, 61.0, 60.0,
        ]);
        assert!(!s.is_alternating());
    }
}
