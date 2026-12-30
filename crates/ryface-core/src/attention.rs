//! Attention check (threat T6): verify that the user is awake and looking at the screen
//! (both eyelids open, head facing the camera, and 3-D gaze directed toward the display).
//!
//! Combines MediaPipe's eyelid contour model (`ryface_vision::IrisDetector`, Apache-2.0)
//! for eyes-open detection with Intel Open Model Zoo's `gaze-estimation-adas-0002`
//! (`ryface_vision::GazeEstimator`, Apache-2.0) for 3-D gaze direction in degrees.
//! Every check fails safe on non-finite readings.

use crate::config::{AttentionConfig, Liveness};
use ryface_vision::{EyesReading, GazeReading};
use serde::{Deserialize, Serialize};

/// Approximate scale converting YuNet normalised `(yaw, pitch)` into degrees for the
/// gaze model's `head_pose_angles` input.
pub const YAW_SCALE_DEG: f32 = 55.0;
pub const PITCH_SCALE_DEG: f32 = 45.0;

/// Which attention checks are required for authentication.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AttentionMode {
    /// Do not reject on eyes or gaze (unless `auth.liveness = "strict"`, which requires at
    /// least `eyes-open`).
    #[default]
    Off,
    /// Require both eyes to be open (blocks sleeping/unconscious unlocks).
    EyesOpen,
    /// Require both eyes open, head facing the screen, and 3-D gaze directed at the screen.
    Gaze,
}

/// Outcome of the attention check on one frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AttentionState {
    Ok,
    HeadTurned,
    EyesClosed,
    LookingAway,
}

impl AttentionState {
    /// Machine-readable reason reported in verification outcomes.
    pub fn reason(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::HeadTurned => "head_turned",
            Self::EyesClosed => "eyes_closed",
            Self::LookingAway => "looking_away",
        }
    }
}

/// Screen-looking reference captured during the frontal samples of `ryface enroll`.
/// Stored optionally inside each `TemplateSet`; older templates without a baseline fall
/// back to [`Baseline::default`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Baseline {
    /// Head yaw while looking straight at the screen.
    pub head_yaw: f32,
    /// Horizontal gaze angle in degrees while looking at the screen.
    pub gaze_yaw_deg: f32,
    /// Vertical gaze angle in degrees while looking at the screen (+ up, - down).
    pub gaze_pitch_deg: f32,
    /// Typical minimum eyelid openness measured during enrolment (informational).
    pub eyes_open: f32,
}

impl Default for Baseline {
    fn default() -> Self {
        Self {
            head_yaw: 0.0,
            gaze_yaw_deg: 0.0,
            // A laptop screen sits slightly below the top-bezel camera (~5° down).
            gaze_pitch_deg: -5.0,
            eyes_open: 0.30,
        }
    }
}

impl Baseline {
    /// Clamps each field to a physically plausible screen-facing range and replaces
    /// non-finite values with [`Baseline::default`], so an off-screen glance during
    /// enrolment or a corrupted template cannot shift the gaze cone off-screen or cause a
    /// persistent `NaN` rejection.
    pub fn sanitised(self) -> Self {
        let d = Self::default();
        let bound = |v: f32, lo: f32, hi: f32, fallback: f32| {
            if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                fallback
            }
        };
        Self {
            head_yaw: bound(self.head_yaw, -0.25, 0.25, d.head_yaw),
            gaze_yaw_deg: bound(self.gaze_yaw_deg, -20.0, 20.0, d.gaze_yaw_deg),
            gaze_pitch_deg: bound(self.gaze_pitch_deg, -25.0, 15.0, d.gaze_pitch_deg),
            eyes_open: bound(self.eyes_open, 0.05, 0.80, d.eyes_open),
        }
    }
}

/// Effective attention thresholds for a camera and configuration.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Thresholds {
    /// Minimum eyelid height/width across both eyes.
    pub min_eyes_open: f32,
    /// Maximum head yaw deviation from the enrolled frontal pose.
    pub max_head_yaw: f32,
    /// Maximum horizontal gaze deviation from baseline (degrees).
    pub max_gaze_yaw_deg: f32,
    /// Maximum upward gaze deviation from baseline (degrees).
    pub max_gaze_up_deg: f32,
    /// Maximum downward gaze deviation from baseline (degrees).
    pub max_gaze_down_deg: f32,
}

/// Default RGB eyelid-openness floor (visible-light webcams read slightly lower than IR).
const RGB_EYES_OPEN_DELTA: f32 = 0.04;

/// Effective attention mode: `liveness = "strict"` requires at least `eyes-open`
/// (threat T6 in `docs/phase0/04-security.md`).
pub fn effective_mode(configured: AttentionMode, liveness: Liveness) -> AttentionMode {
    match (configured, liveness) {
        (AttentionMode::Off, Liveness::Strict) => AttentionMode::EyesOpen,
        (mode, _) => mode,
    }
}

/// Effective thresholds for an IR (`is_ir = true`) or RGB (`is_ir = false`) camera.
pub fn effective(cfg: &AttentionConfig, is_ir: bool) -> Thresholds {
    let min_eyes_open = if is_ir {
        cfg.min_eyes_open
    } else {
        (cfg.min_eyes_open - RGB_EYES_OPEN_DELTA).max(0.10)
    };
    Thresholds {
        min_eyes_open,
        max_head_yaw: cfg.max_head_yaw,
        max_gaze_yaw_deg: cfg.max_gaze_yaw_deg,
        max_gaze_up_deg: cfg.max_gaze_up_deg,
        max_gaze_down_deg: cfg.max_gaze_down_deg,
    }
}

/// Attention measurements from one frame (gaze and head yaw are relative to the baseline).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Sample {
    pub state: AttentionState,
    /// Minimum eyelid openness across both eyes (`min(left_open, right_open)`).
    pub eyes_open: f32,
    pub left_open: f32,
    pub right_open: f32,
    /// Horizontal gaze angle relative to baseline in degrees (+ viewer-right, - viewer-left),
    /// omitted when the gaze model was not run (e.g. `eyes-open` mode or closed eyes).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gaze_yaw_deg: Option<f32>,
    /// Vertical gaze angle relative to baseline in degrees (+ up, - down),
    /// omitted when the gaze model was not run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gaze_pitch_deg: Option<f32>,
    /// Head yaw relative to baseline.
    pub head_yaw: f32,
}

/// True when `(yaw, pitch)` lies outside the asymmetric elliptical gaze cone defined by
/// `max_gaze_yaw_deg`, `max_gaze_up_deg` (pitch >= 0) and `max_gaze_down_deg` (pitch < 0).
/// An ellipse prevents diagonal off-screen glances (e.g. down and sideways at a phone)
/// from slipping through the corners of a rectangular box. Non-finite inputs or
/// non-positive limits fail safe (`true`).
pub fn gaze_outside(yaw_deg: f32, pitch_deg: f32, t: &Thresholds) -> bool {
    if !yaw_deg.is_finite() || !pitch_deg.is_finite() {
        return true;
    }
    let v_limit = if pitch_deg >= 0.0 {
        t.max_gaze_up_deg
    } else {
        t.max_gaze_down_deg
    };
    if !t.max_gaze_yaw_deg.is_finite()
        || !v_limit.is_finite()
        || t.max_gaze_yaw_deg <= 0.0
        || v_limit <= 0.0
    {
        return true;
    }
    let nx = yaw_deg / t.max_gaze_yaw_deg;
    let ny = pitch_deg / v_limit;
    let r2 = nx * nx + ny * ny;
    !r2.is_finite() || r2 > 1.0
}

/// Evaluates attention for one frame.
///
/// When `mode == AttentionMode::Off`, still computes the full `Gaze` judgement for diagnostic
/// displays (`ryface test`), while `Verifier` ignores it for unlock decisions.
pub fn evaluate(
    mode: AttentionMode,
    head_yaw: f32,
    eyes: &EyesReading,
    gaze: Option<&GazeReading>,
    baseline: Option<&Baseline>,
    t: &Thresholds,
) -> Sample {
    let base = baseline
        .copied()
        .map(Baseline::sanitised)
        .unwrap_or_default();
    let eyes_open = eyes.min_openness();
    let rel_yaw = head_yaw - base.head_yaw;
    let rel_gaze = gaze.map(|g| {
        (
            g.yaw_deg - base.gaze_yaw_deg,
            g.pitch_deg - base.gaze_pitch_deg,
        )
    });
    let check_gaze = matches!(mode, AttentionMode::Gaze | AttentionMode::Off);
    let state = if !(eyes_open.is_finite()
        && t.min_eyes_open.is_finite()
        && eyes_open >= t.min_eyes_open)
    {
        AttentionState::EyesClosed
    } else if check_gaze
        && !(rel_yaw.is_finite() && t.max_head_yaw.is_finite() && rel_yaw.abs() <= t.max_head_yaw)
    {
        AttentionState::HeadTurned
    } else if check_gaze && rel_gaze.is_none_or(|(y, p)| gaze_outside(y, p, t)) {
        AttentionState::LookingAway
    } else {
        AttentionState::Ok
    };

    Sample {
        state,
        eyes_open,
        left_open: eyes.left_open,
        right_open: eyes.right_open,
        gaze_yaw_deg: rel_gaze.map(|(y, _)| y),
        gaze_pitch_deg: rel_gaze.map(|(_, p)| p),
        head_yaw: rel_yaw,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eyes(open: f32) -> EyesReading {
        EyesReading {
            right_open: open,
            left_open: open,
        }
    }

    fn gaze(yaw_deg: f32, pitch_deg: f32) -> GazeReading {
        GazeReading { yaw_deg, pitch_deg }
    }

    fn thresholds() -> Thresholds {
        effective(&crate::Config::defaults().attention, true)
    }

    #[test]
    fn open_and_on_screen_is_ok() {
        let s = evaluate(
            AttentionMode::Gaze,
            0.03,
            &eyes(0.32),
            Some(&gaze(4.0, -6.0)),
            None,
            &thresholds(),
        );
        assert_eq!(s.state, AttentionState::Ok);
    }

    #[test]
    fn closed_eyes_rejected_in_both_modes() {
        let closed = eyes(0.14);
        assert_eq!(
            evaluate(
                AttentionMode::EyesOpen,
                0.0,
                &closed,
                None,
                None,
                &thresholds()
            )
            .state,
            AttentionState::EyesClosed
        );
        assert_eq!(
            evaluate(
                AttentionMode::Gaze,
                0.0,
                &closed,
                Some(&gaze(0.0, -5.0)),
                None,
                &thresholds()
            )
            .state,
            AttentionState::EyesClosed
        );
    }

    #[test]
    fn one_closed_eye_is_rejected() {
        let half = EyesReading {
            right_open: 0.35,
            left_open: 0.14,
        };
        assert_eq!(
            evaluate(
                AttentionMode::EyesOpen,
                0.0,
                &half,
                None,
                None,
                &thresholds()
            )
            .state,
            AttentionState::EyesClosed
        );
    }

    #[test]
    fn looking_off_screen_rejected_in_gaze_but_allowed_in_eyes_open() {
        let side = gaze(-24.0, -3.0);
        assert_eq!(
            evaluate(
                AttentionMode::Gaze,
                -0.20,
                &eyes(0.30),
                Some(&side),
                None,
                &thresholds()
            )
            .state,
            AttentionState::LookingAway
        );
        // Downward glance at phone (>12° below -5° baseline = -18°).
        let phone = gaze(0.0, -18.0);
        assert_eq!(
            evaluate(
                AttentionMode::Gaze,
                0.0,
                &eyes(0.30),
                Some(&phone),
                None,
                &thresholds()
            )
            .state,
            AttentionState::LookingAway
        );
        // Diagonal down-and-sideways glance (+13.8°, -10° relative) fails the elliptical cone
        // even though each axis alone is under its limit.
        let diag = gaze(13.8, -15.0);
        assert_eq!(
            evaluate(
                AttentionMode::Gaze,
                0.0,
                &eyes(0.30),
                Some(&diag),
                None,
                &thresholds()
            )
            .state,
            AttentionState::LookingAway
        );
        assert_eq!(
            evaluate(
                AttentionMode::EyesOpen,
                0.0,
                &eyes(0.30),
                None,
                None,
                &thresholds()
            )
            .state,
            AttentionState::Ok
        );
    }

    #[test]
    fn head_turned_rejected_in_gaze_mode() {
        assert_eq!(
            evaluate(
                AttentionMode::Gaze,
                0.35,
                &eyes(0.32),
                Some(&gaze(0.0, -5.0)),
                None,
                &thresholds()
            )
            .state,
            AttentionState::HeadTurned
        );
    }

    #[test]
    fn enrolled_baseline_shifts_neutral_point() {
        let base = Baseline {
            head_yaw: 0.12,
            gaze_yaw_deg: 10.0,
            gaze_pitch_deg: -10.0,
            eyes_open: 0.33,
        };
        let s = evaluate(
            AttentionMode::Gaze,
            0.15,
            &eyes(0.32),
            Some(&gaze(22.0, -14.0)),
            Some(&base),
            &thresholds(),
        );
        assert_eq!(s.state, AttentionState::Ok);
        assert_eq!(s.gaze_yaw_deg, Some(12.0));
        assert_eq!(s.gaze_pitch_deg, Some(-4.0));
    }

    #[test]
    fn unmeasured_gaze_is_omitted() {
        let s = evaluate(
            AttentionMode::EyesOpen,
            0.0,
            &eyes(0.32),
            None,
            None,
            &thresholds(),
        );
        assert_eq!(s.state, AttentionState::Ok);
        assert_eq!(s.gaze_yaw_deg, None);
        assert_eq!(s.gaze_pitch_deg, None);
    }

    #[test]
    fn nan_and_missing_gaze_fail_safe() {
        let one_nan = EyesReading {
            right_open: f32::NAN,
            left_open: 0.35,
        };
        assert_eq!(
            evaluate(
                AttentionMode::Gaze,
                0.0,
                &one_nan,
                Some(&gaze(0.0, -5.0)),
                None,
                &thresholds()
            )
            .state,
            AttentionState::EyesClosed
        );
        assert_eq!(
            evaluate(
                AttentionMode::Gaze,
                f32::NAN,
                &eyes(0.32),
                Some(&gaze(0.0, -5.0)),
                None,
                &thresholds()
            )
            .state,
            AttentionState::HeadTurned
        );
        assert_eq!(
            evaluate(
                AttentionMode::Gaze,
                0.0,
                &eyes(0.32),
                Some(&gaze(f32::NAN, -5.0)),
                None,
                &thresholds()
            )
            .state,
            AttentionState::LookingAway
        );
        assert_eq!(
            evaluate(
                AttentionMode::Gaze,
                0.0,
                &eyes(0.32),
                None,
                None,
                &thresholds()
            )
            .state,
            AttentionState::LookingAway
        );
    }

    #[test]
    fn strict_liveness_upgrades_off_to_eyes_open() {
        assert_eq!(
            effective_mode(AttentionMode::Off, Liveness::Standard),
            AttentionMode::Off
        );
        assert_eq!(
            effective_mode(AttentionMode::Off, Liveness::Strict),
            AttentionMode::EyesOpen
        );
        assert_eq!(
            effective_mode(AttentionMode::Gaze, Liveness::Strict),
            AttentionMode::Gaze
        );
    }

    #[test]
    fn gaze_outside_and_evaluate_fail_safe_on_invalid_thresholds() {
        let mut t = thresholds();
        assert!(gaze_outside(f32::NAN, 0.0, &t));
        t.max_gaze_yaw_deg = 0.0;
        assert!(gaze_outside(0.0, 0.0, &t));
        t.max_gaze_yaw_deg = -10.0;
        assert!(gaze_outside(0.0, 0.0, &t));
        t.max_gaze_yaw_deg = f32::NAN;
        assert!(gaze_outside(0.0, 0.0, &t));

        let mut bad_eyes = thresholds();
        bad_eyes.min_eyes_open = f32::NAN;
        assert_eq!(
            evaluate(
                AttentionMode::EyesOpen,
                0.0,
                &eyes(0.35),
                None,
                None,
                &bad_eyes
            )
            .state,
            AttentionState::EyesClosed
        );
        let mut bad_yaw = thresholds();
        bad_yaw.max_head_yaw = f32::NAN;
        assert_eq!(
            evaluate(
                AttentionMode::Gaze,
                0.0,
                &eyes(0.35),
                Some(&gaze(0.0, -5.0)),
                None,
                &bad_yaw
            )
            .state,
            AttentionState::HeadTurned
        );
    }

    #[test]
    fn baseline_sanitised_clamps_outliers_and_replaces_nan() {
        let wild = Baseline {
            head_yaw: 0.9,
            gaze_yaw_deg: 50.0,
            gaze_pitch_deg: -60.0,
            eyes_open: f32::NAN,
        };
        let s = wild.sanitised();
        assert_eq!(s.head_yaw, 0.25);
        assert_eq!(s.gaze_yaw_deg, 20.0);
        assert_eq!(s.gaze_pitch_deg, -25.0);
        assert_eq!(s.eyes_open, Baseline::default().eyes_open);

        let nan_base = Baseline {
            head_yaw: f32::NAN,
            gaze_yaw_deg: f32::INFINITY,
            gaze_pitch_deg: f32::NEG_INFINITY,
            eyes_open: 0.30,
        };
        assert_eq!(nan_base.sanitised(), Baseline::default());
    }
}
