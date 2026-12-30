//! `ryface test`: live camera image with face box, score against the threshold, liveness
//! signals and rolling MATCH / NO MATCH decisions, like `howdy test`. The frames come from
//! the daemon, so the test runs the exact pipeline PAM uses and needs no camera access,
//! no root and no graphical session.

use crate::cli::Render;
use crate::client::Client;
use crate::term::{self, Canvas, Protocol, Rgb};
use crate::{Failure, Output};
use crossterm::{cursor, event, execute, terminal};
use ryface_proto::ExitCode;
use serde_json::Value;
use std::io::{BufRead, BufReader, IsTerminal, Read, Write};
use std::time::{Duration, Instant};

struct Guard(Protocol);
impl Drop for Guard {
    fn drop(&mut self) {
        let mut o = std::io::stdout();
        if self.0 == Protocol::Kitty {
            let _ = write!(o, "\x1b_Ga=d,d=A,q=2\x1b\\");
        }
        let _ = execute!(o, cursor::Show, terminal::LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}

fn read_event(
    r: &mut BufReader<std::os::unix::net::UnixStream>,
) -> Option<(Value, Option<Vec<u8>>)> {
    let mut line = String::new();
    if r.read_line(&mut line).ok()? == 0 {
        return None;
    }
    let v: Value = serde_json::from_str(&line).ok()?;
    let img = match v["image"]["bytes"].as_u64() {
        Some(n) => {
            let mut buf = vec![0u8; n as usize];
            r.read_exact(&mut buf).ok()?;
            Some(buf)
        }
        None => None,
    };
    Some((v, img))
}

pub fn run(out: &Output, user: &Option<String>, render: Render, once: bool) -> Result<(), Failure> {
    let _agent = crate::polkit_agent::start();
    let client = Client::connect(Duration::from_secs(120))?;
    let stream = client.test(user.as_deref().unwrap_or(""))?;
    let mut r = BufReader::new(stream);
    let (cam, _) = read_event(&mut r)
        .ok_or_else(|| Failure::new(ExitCode::Unavailable, "the daemon closed the stream"))?;
    if cam["kind"] == "error" {
        return Err(Failure::new(
            ExitCode::Unavailable,
            cam["message"].as_str().unwrap_or("error").to_string(),
        ));
    }
    if once && cam["enrolled"] == false {
        return Err(Failure::new(
            ExitCode::Unavailable,
            "no face enrolled: run `ryface enroll` first",
        ));
    }
    if out.json {
        return run_json(out, &mut r, cam, once);
    }
    if !std::io::stdout().is_terminal() {
        if once {
            // Scripted single attempt: print the decision only.
            let threshold = cam["threshold"].as_f64().unwrap_or(0.5) as f32;
            while let Some((ev, _)) = read_event(&mut r) {
                if ev["kind"] == "decision" {
                    print_decision(&ev["outcome"], threshold);
                    return decision_result(&ev["outcome"]);
                }
            }
            return Err(Failure::new(
                ExitCode::Unavailable,
                "the daemon closed the stream",
            ));
        }
        return Err(Failure::new(
            ExitCode::Usage,
            "test needs a terminal; use --json for the event stream",
        ));
    }
    let threshold = cam["threshold"].as_f64().unwrap_or(0.5) as f32;
    let live_t = cam["liveness"].clone();
    let att_mode = cam["attention_mode"].as_str().unwrap_or("off").to_string();
    let att_t = cam["attention"].clone();
    let enrolled = cam["enrolled"].as_bool().unwrap_or(false);
    let proto = super::preview::protocol(render);
    let truecolor =
        std::env::var("COLORTERM").is_ok_and(|v| v.contains("truecolor") || v.contains("24bit"));
    let io = |e: std::io::Error| Failure::new(ExitCode::Internal, e.to_string());
    terminal::enable_raw_mode().map_err(io)?;
    let _guard = Guard(proto);
    execute!(
        std::io::stdout(),
        terminal::EnterAlternateScreen,
        cursor::Hide,
        terminal::Clear(terminal::ClearType::All)
    )
    .map_err(io)?;
    let mut o = std::io::stdout().lock();
    let mut last_decision: Option<Value> = None;
    let mut decided_at = Instant::now();
    let mut frames = std::collections::VecDeque::new();
    loop {
        while event::poll(Duration::ZERO).unwrap_or(false) {
            if let Ok(event::Event::Key(k)) = event::read() {
                let ctrl_c = k.code == event::KeyCode::Char('c')
                    && k.modifiers.contains(event::KeyModifiers::CONTROL);
                if k.kind == event::KeyEventKind::Press
                    && (ctrl_c || matches!(k.code, event::KeyCode::Char('q') | event::KeyCode::Esc))
                {
                    return Ok(());
                }
            }
        }
        let Some((ev, img)) = read_event(&mut r) else {
            return Err(Failure::new(
                ExitCode::Unavailable,
                "the daemon closed the stream",
            ));
        };
        match ev["kind"].as_str() {
            Some("decision") => {
                decided_at = Instant::now();
                let d = ev["outcome"].clone();
                if once {
                    drop(_guard);
                    print_decision(&d, threshold);
                    return decision_result(&d);
                }
                last_decision = Some(d);
                continue;
            }
            Some("preempted") => {
                return Err(Failure::new(
                    ExitCode::Unavailable,
                    "the camera was needed for a login; test stopped",
                ));
            }
            Some("error") => {
                return Err(Failure::new(
                    ExitCode::Unavailable,
                    ev["message"].as_str().unwrap_or("error").to_string(),
                ));
            }
            Some("frame") => {}
            _ => continue,
        }
        let obs = &ev["observation"];
        let now = Instant::now();
        frames.push_back(now);
        while frames
            .front()
            .is_some_and(|t| now.duration_since(*t) > Duration::from_secs(1))
        {
            frames.pop_front();
        }
        if obs["light"] == "unlit" {
            continue; // draw emitter-lit frames only: no flicker
        }
        let (Some(bytes), Some(w), Some(h), Some(ch)) = (
            img,
            ev["image"]["width"].as_u64(),
            ev["image"]["height"].as_u64(),
            ev["image"]["channels"].as_u64(),
        ) else {
            continue;
        };
        let mut canvas = if ch == 3 {
            Canvas::from_rgb(w as u32, h as u32, bytes)
        } else {
            Canvas::from_luma(w as u32, h as u32, &bytes)
        };
        let score = obs["score"].as_f64().map(|s| s as f32);
        let live_ok = liveness_ok(&obs["liveness"], &live_t);
        let att_ok = att_mode == "off" || obs["attention"]["state"].as_str() == Some("ok");
        let color = match (score, live_ok, att_ok) {
            (None, _, _) => Rgb::CYAN,
            (Some(s), Some(true), true) if s >= threshold => Rgb::GREEN,
            (Some(s), _, _) if s >= threshold => Rgb::AMBER,
            _ => Rgb::RED,
        };
        if let Some(b) = obs["face"]["bbox"].as_array() {
            let f = |i: usize| b.get(i).and_then(Value::as_f64).unwrap_or(0.0) as i64;
            let thick = (w as i64 / 160).max(2);
            canvas.rect(f(0), f(1), f(2), f(3), thick, color);
            if let Some(lm) = obs["face"]["landmarks"].as_array() {
                for p in lm {
                    let x = p[0].as_f64().unwrap_or(0.0) as i64;
                    let y = p[1].as_f64().unwrap_or(0.0) as i64;
                    canvas.dot(x, y, thick, color);
                }
            }
        }
        let (cols, rows) = terminal::size().unwrap_or((80, 24));
        let cell = term::cell_pixels();
        let (iw, ih) = term::fit_cells(
            canvas.width,
            canvas.height,
            cols,
            rows.saturating_sub(7).max(1),
            cell,
        );
        let _ = write!(
            o,
            "\x1b[H{}",
            term::encode(proto, &canvas, iw, ih, cell, truecolor)
        );
        let panel_cfg = PanelCfg {
            threshold,
            liveness: &live_t,
            att_mode: &att_mode,
            attention: &att_t,
            enrolled,
        };
        let lines = panel(
            obs,
            &panel_cfg,
            frames.len(),
            last_decision
                .as_ref()
                .filter(|_| decided_at.elapsed() < Duration::from_secs(3)),
        );
        for (i, l) in lines.iter().enumerate() {
            let _ = write!(o, "\x1b[{};1H\x1b[2K{}", ih as usize + 2 + i, l);
        }
        let _ = o.flush();
    }
}

fn liveness_ok(l: &Value, t: &Value) -> Option<bool> {
    if l.is_null() {
        return None;
    }
    let g = |v: &Value, k: &str| v[k].as_f64().unwrap_or(0.0);
    Some(
        g(l, "response") >= g(t, "min_response")
            && g(l, "relief") >= g(t, "min_relief")
            && g(l, "curvature") >= g(t, "min_curvature"),
    )
}

struct PanelCfg<'a> {
    threshold: f32,
    liveness: &'a Value,
    att_mode: &'a str,
    attention: &'a Value,
    enrolled: bool,
}

fn panel(obs: &Value, cfg: &PanelCfg<'_>, fps: usize, decision: Option<&Value>) -> Vec<String> {
    let PanelCfg {
        threshold,
        liveness: t,
        att_mode,
        attention: att_t,
        enrolled,
    } = *cfg;
    const G: &str = "\x1b[32m";
    const R: &str = "\x1b[31m";
    const Y: &str = "\x1b[33m";
    const N: &str = "\x1b[0m";
    let mut v = Vec::new();
    let score_line = match obs["score"].as_f64() {
        Some(s) => {
            let filled = ((s.clamp(0.0, 1.0)) * 30.0) as usize;
            let thr = (threshold as f64 * 30.0) as usize;
            let bar: String = (0..30)
                .map(|i| {
                    if i == thr {
                        '|'
                    } else if i < filled {
                        '█'
                    } else {
                        '░'
                    }
                })
                .collect();
            let c = if s as f32 >= threshold { G } else { R };
            format!(" similarity {c}{s:.3}{N}  {bar}  threshold {threshold:.2}")
        }
        None if !enrolled => format!(
            " {Y}no face enrolled{N}: run `ryface enroll` (showing detection and liveness only)"
        ),
        None => " similarity -".to_string(),
    };
    v.push(score_line);
    let l = &obs["liveness"];
    if l.is_null() {
        v.push(" liveness   waiting for a lit/unlit frame pair".into());
    } else {
        let item = |k: &str, tk: &str, label: &str| {
            let (x, m) = (l[k].as_f64().unwrap_or(0.0), t[tk].as_f64().unwrap_or(0.0));
            format!("{label} {}{x:.3}{N}", if x >= m { G } else { R })
        };
        let dark =
            l["response"].as_f64().unwrap_or(0.0) < t["min_response"].as_f64().unwrap_or(0.0);
        v.push(format!(
            " liveness   {}   {}   {}{}",
            item("response", "min_response", "IR response"),
            item("relief", "min_relief", "relief"),
            item("curvature", "min_curvature", "curvature"),
            if dark {
                format!("   {Y}IR emitter not lighting the face? see camera.emitter_controls{N}")
            } else {
                String::new()
            }
        ));
    }
    let a = &obs["attention"];
    if a.is_null() {
        v.push(format!(" attention  mode {att_mode}  -"));
    } else {
        let eyes = a["eyes_open"].as_f64().unwrap_or(0.0);
        let min_eyes = att_t["min_eyes_open"].as_f64().unwrap_or(0.22);
        let max_gyaw = att_t["max_gaze_yaw_deg"].as_f64().unwrap_or(18.0);
        let max_up = att_t["max_gaze_up_deg"].as_f64().unwrap_or(18.0);
        let max_down = att_t["max_gaze_down_deg"].as_f64().unwrap_or(12.0);
        let yaw = a["head_yaw"].as_f64().unwrap_or(0.0);
        let max_yaw = att_t["max_head_yaw"].as_f64().unwrap_or(0.28);
        let state = a["state"].as_str().unwrap_or("?");
        let ec = if eyes >= min_eyes { G } else { R };
        let gaze_str = match (a["gaze_yaw_deg"].as_f64(), a["gaze_pitch_deg"].as_f64()) {
            (Some(gyaw), Some(gpitch)) => {
                let v_lim = if gpitch >= 0.0 { max_up } else { max_down };
                let gaze_r2 = (gyaw / max_gyaw).powi(2) + (gpitch / v_lim).powi(2);
                let gc = if max_gyaw > 0.0 && v_lim > 0.0 && gaze_r2 <= 1.0 {
                    G
                } else {
                    R
                };
                format!("{gc}({gyaw:+.0}°,{gpitch:+.0}°){N}")
            }
            _ => "-".to_string(),
        };
        let yc = if yaw.abs() <= max_yaw { G } else { R };
        let sc = if state == "ok" { G } else { Y };
        let state_label = state.replace('_', " ");
        let mode_note = if att_mode == "off" {
            format!(" {Y}(off){N}")
        } else {
            format!(" ({att_mode})")
        };
        v.push(format!(
            " attention  {sc}{state_label}{N}{mode_note}   eyes {ec}{eyes:.2}{N}   gaze {gaze_str}   yaw {yc}{yaw:+.2}{N}"
        ));
    }
    let hint = obs["reject"]
        .as_str()
        .map(|r| r.replace('_', " "))
        .unwrap_or_else(|| "face ok".into());
    v.push(format!(
        " face       {}  faces {}  light {}  detect {:.0} ms  embed {:.0} ms  att {:.0} ms  {fps} fps",
        hint,
        obs["faces"],
        obs["light"].as_str().unwrap_or("?"),
        obs["detect_ms"].as_f64().unwrap_or(0.0),
        obs["embed_ms"].as_f64().unwrap_or(0.0),
        obs["attention_ms"].as_f64().unwrap_or(0.0),
    ));
    v.push(match decision {
        Some(d) => {
            let (word, c) = match d["decision"].as_str() {
                Some("match") => ("MATCH", G),
                Some("spoof") => ("REJECTED (liveness)", R),
                _ => ("NO MATCH", R),
            };
            format!(
                " decision   {c}{word}{N}  {} in {} ms ({} frames)",
                d["reason"].as_str().unwrap_or(""),
                d["duration_ms"],
                d["frames"]
            )
        }
        None => " decision   …".into(),
    });
    v.push(" [q] quit".into());
    v
}

fn print_decision(d: &Value, threshold: f32) {
    let reason = d["reason"].as_str().unwrap_or("");
    let reason_note = if !reason.is_empty() && reason != "match" && reason != "no_match" {
        format!("  reason {reason}")
    } else {
        String::new()
    };
    println!(
        "{}  score {}  threshold {threshold:.2}  liveness {}{reason_note}  {} ms",
        d["decision"].as_str().unwrap_or("?"),
        d["best_score"]
            .as_f64()
            .map(|s| format!("{s:.3}"))
            .unwrap_or("-".into()),
        d["liveness"]["live"]
            .as_bool()
            .map(|b| if b { "ok" } else { "failed" })
            .unwrap_or("-"),
        d["duration_ms"]
    );
}

fn decision_result(d: &Value) -> Result<(), Failure> {
    match d["decision"].as_str() {
        Some("match") => Ok(()),
        Some("spoof") => Err(Failure::new(ExitCode::Spoof, "liveness check failed")),
        _ => {
            let msg = match d["reason"].as_str() {
                Some("eyes_closed") => "eyes closed",
                Some("looking_away") => "looking away",
                Some("head_turned") => "head turned",
                _ => "no match",
            };
            Err(Failure::new(ExitCode::NoMatch, msg))
        }
    }
}

fn run_json(
    out: &Output,
    r: &mut BufReader<std::os::unix::net::UnixStream>,
    cam: Value,
    once: bool,
) -> Result<(), Failure> {
    if !out.json_line(&cam) {
        return Ok(());
    }
    while let Some((mut ev, _img)) = read_event(r) {
        if let Some(o) = ev.as_object_mut() {
            o.remove("image");
        }
        if !out.json_line(&ev) {
            return Ok(());
        }
        if once && ev["kind"] == "decision" {
            return decision_result(&ev["outcome"]);
        }
    }
    Err(Failure::new(
        ExitCode::Unavailable,
        "the daemon closed the stream",
    ))
}
