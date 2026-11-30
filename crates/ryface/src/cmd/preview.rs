//! `ryface preview`: live camera image in the terminal.
//!
//! Milestone M1 opens the camera directly (the user needs access to the device, e.g. the
//! `video` group or the local session's ACL). From M3 the same view is fed by the daemon.

use crate::cli::Render;
use crate::term::{self, Canvas, Protocol};
use crate::{Failure, Output};
use crossterm::{cursor, event, execute, terminal};
use ryface_camera::{Camera, Illumination};
use ryface_proto::ExitCode;
use std::io::{IsTerminal, Write};
use std::time::{Duration, Instant};

pub fn protocol(render: Render) -> Protocol {
    match render {
        Render::Auto => term::detect_protocol(),
        Render::Kitty => Protocol::Kitty,
        Render::Sixel => Protocol::Sixel,
        Render::Blocks => Protocol::Blocks,
    }
}

/// Restores the terminal even on early return or panic unwinding.
struct TermGuard {
    proto: Protocol,
}

impl TermGuard {
    fn enter(proto: Protocol) -> Result<Self, Failure> {
        let io = |e: std::io::Error| Failure::new(ExitCode::Internal, e.to_string());
        terminal::enable_raw_mode().map_err(io)?;
        execute!(
            std::io::stdout(),
            terminal::EnterAlternateScreen,
            cursor::Hide,
            terminal::Clear(terminal::ClearType::All)
        )
        .map_err(io)?;
        Ok(Self { proto })
    }
}

impl Drop for TermGuard {
    fn drop(&mut self) {
        let mut o = std::io::stdout();
        if self.proto == Protocol::Kitty {
            let _ = write!(o, "\x1b_Ga=d,d=A,q=2\x1b\\");
        }
        let _ = execute!(o, cursor::Show, terminal::LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}

pub fn run(out: &Output, device: Option<&str>, render: Render) -> Result<(), Failure> {
    let cfg = super::load_config()?;
    let opts = super::open_options(&cfg, device)?;
    if out.json {
        return stream_json(out, &opts);
    }
    if !std::io::stdout().is_terminal() {
        return Err(Failure::new(
            ExitCode::Usage,
            "preview needs a terminal; use --json for frame metadata",
        ));
    }
    let mut cam = Camera::open(&opts).map_err(super::camera_error)?;
    let proto = protocol(render);
    let truecolor =
        std::env::var("COLORTERM").is_ok_and(|v| v.contains("truecolor") || v.contains("24bit"));
    let _guard = TermGuard::enter(proto)?;
    let mut o = std::io::stdout().lock();
    let fmt = cam.format();
    let (mut paused, mut show_unlit) = (false, false);
    let mut last: Option<Canvas> = None;
    let mut fps = Fps::default();
    let mut redraw_all = true;
    loop {
        while event::poll(Duration::ZERO).unwrap_or(false) {
            match event::read() {
                Ok(event::Event::Key(k)) if k.kind == event::KeyEventKind::Press => match k.code {
                    event::KeyCode::Char('q') | event::KeyCode::Esc => return Ok(()),
                    event::KeyCode::Char('c')
                        if k.modifiers.contains(event::KeyModifiers::CONTROL) =>
                    {
                        return Ok(());
                    }
                    event::KeyCode::Char(' ') => paused = !paused,
                    event::KeyCode::Char('u') => show_unlit = !show_unlit,
                    _ => {}
                },
                Ok(event::Event::Resize(..)) => {
                    redraw_all = true;
                }
                _ => {}
            }
        }
        let (frame, ill) = cam
            .next(Duration::from_secs(2))
            .map_err(super::camera_error)?;
        fps.tick();
        let wanted = match ill {
            Illumination::Unlit => show_unlit,
            Illumination::Lit => !show_unlit,
            Illumination::Steady => true,
        };
        if !paused && wanted {
            last = Some(match &frame.rgb {
                Some(rgb) => Canvas::from_rgb(frame.width, frame.height, rgb.clone()),
                None => Canvas::from_luma(frame.width, frame.height, &frame.luma),
            });
        }
        let Some(img) = &last else { continue };
        if paused && !redraw_all {
            continue;
        }
        let (cols, rows) = terminal::size().unwrap_or((80, 24));
        let cell = term::cell_pixels();
        let (w, h) = term::fit_cells(
            img.width,
            img.height,
            cols,
            rows.saturating_sub(2).max(1),
            cell,
        );
        if redraw_all {
            let _ = write!(o, "\x1b[2J");
            redraw_all = false;
        }
        let _ = write!(
            o,
            "\x1b[H{}",
            term::encode(proto, img, w, h, cell, truecolor)
        );
        let status = format!(
            " {}  {:?} {}x{}  {:>4.1} fps  {}  mean {:>5.1}{}   [q] quit  [space] pause  [u] lit/unlit",
            cam.info.path.display(),
            fmt.format,
            fmt.width,
            fmt.height,
            fps.value(),
            match ill {
                Illumination::Steady => "steady",
                Illumination::Lit => "lit",
                Illumination::Unlit => "unlit",
            },
            frame.mean(),
            if paused { "  PAUSED" } else { "" },
        );
        let _ = write!(
            o,
            "\x1b[{};1H\x1b[2K{}",
            h + 2,
            truncate(&status, cols as usize)
        );
        let _ = o.flush();
    }
}

fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn stream_json(out: &Output, opts: &ryface_camera::OpenOptions) -> Result<(), Failure> {
    let mut cam = Camera::open(opts).map_err(super::camera_error)?;
    let fmt = cam.format();
    out.json_doc(&serde_json::json!({
        "v": 1, "kind": "camera", "path": cam.info.path, "stable_name": cam.info.stable_name(),
        "format": fmt.format, "width": fmt.width, "height": fmt.height,
    }));
    let t0 = Instant::now();
    loop {
        let (f, ill) = cam
            .next(Duration::from_secs(2))
            .map_err(super::camera_error)?;
        let ok = out.json_line(&serde_json::json!({
            "v": 1, "kind": "frame", "sequence": f.sequence, "t_ms": t0.elapsed().as_millis() as u64,
            "width": f.width, "height": f.height, "mean": ((f.mean() as f64) * 10.0).round() / 10.0,
            "illumination": format!("{ill:?}").to_lowercase(),
        }));
        if !ok {
            return Ok(()); // reader went away (e.g. `| head`)
        }
    }
}

#[derive(Default)]
struct Fps {
    times: std::collections::VecDeque<Instant>,
}

impl Fps {
    fn tick(&mut self) {
        let now = Instant::now();
        self.times.push_back(now);
        while self
            .times
            .front()
            .is_some_and(|t| now.duration_since(*t) > Duration::from_secs(1))
        {
            self.times.pop_front();
        }
    }
    fn value(&self) -> f32 {
        self.times.len() as f32
    }
}
