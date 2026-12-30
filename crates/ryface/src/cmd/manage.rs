//! `ryface status`, `list`, `remove`, `clear`, `enroll`.

use crate::client::Client;
use crate::{Failure, Output};
use ryface_proto::ExitCode;
use std::io::{IsTerminal, Write};
use std::time::Duration;

fn user(u: &Option<String>) -> String {
    u.clone().unwrap_or_default()
}

pub fn status(out: &Output) -> Result<(), Failure> {
    let c = Client::connect(Duration::from_secs(10))?;
    let s = c.status()?;
    if out.json {
        out.json_doc(&s);
        return Ok(());
    }
    let cam = &s["camera"];
    println!("ryfaced     {}", s["version"].as_str().unwrap_or("?"));
    if cam.is_null() {
        println!("camera      none found (see `ryface devices`)");
    } else {
        println!(
            "camera      {} ({}, {})",
            cam["path"].as_str().unwrap_or("?"),
            cam["kind"].as_str().unwrap_or("?"),
            cam["stable_name"].as_str().unwrap_or("?")
        );
    }
    println!(
        "user        {} — {} face model(s){}",
        s["user"].as_str().unwrap_or("?"),
        s["enrolled_models"],
        if s["locked_out"].as_bool() == Some(true) {
            ", LOCKED OUT (use your password)"
        } else {
            ""
        }
    );
    println!(
        "threshold   {:.2} similarity, liveness required, attention {}, timeout {} ms",
        s["threshold"].as_f64().unwrap_or(0.0),
        s["attention_mode"].as_str().unwrap_or("off"),
        s["timeout_ms"]
    );
    Ok(())
}

pub fn list(out: &Output, u: &Option<String>) -> Result<(), Failure> {
    let c = Client::connect(Duration::from_secs(10))?;
    let l = c.list(&user(u))?;
    if out.json {
        out.json_doc(&serde_json::json!({"v": 1, "kind": "templates", "templates": l}));
        return Ok(());
    }
    let items = l.as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        println!("No face models enrolled. Add one with `ryface enroll`.");
    }
    for t in items {
        println!(
            "{}  {:<16} {} samples  created {}  ({})",
            t["id"].as_str().unwrap_or("?"),
            t["label"].as_str().unwrap_or("?"),
            t["samples"],
            fmt_time(t["created"].as_u64().unwrap_or(0)),
            t["camera"].as_str().unwrap_or("?")
        );
    }
    Ok(())
}

fn fmt_time(secs: u64) -> String {
    // UTC date without pulling a time crate: days since epoch → civil date.
    let days = (secs / 86_400) as i64;
    let (h, m) = ((secs % 86_400) / 3600, (secs % 3600) / 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{m:02} UTC")
}

pub fn remove(
    out: &Output,
    u: &Option<String>,
    id: Option<&str>,
    yes: bool,
) -> Result<(), Failure> {
    if id.is_none() && !yes {
        if out.json || !std::io::stdin().is_terminal() {
            return Err(Failure::new(
                ExitCode::Usage,
                "`clear` removes every face model: confirm with --yes",
            ));
        }
        print!("Remove ALL face models? [y/N] ");
        let _ = std::io::stdout().flush();
        let mut a = String::new();
        let _ = std::io::stdin().read_line(&mut a);
        if !matches!(a.trim(), "y" | "Y" | "yes" | "s" | "si" | "sì") {
            return Err(Failure::new(ExitCode::Usage, "cancelled"));
        }
    }
    let _agent = crate::polkit_agent::start();
    let c = Client::connect(Duration::from_secs(120))?;
    let n = c.remove(&user(u), id.unwrap_or(""))?;
    if out.json {
        out.json_doc(&serde_json::json!({"v": 1, "kind": "removed", "count": n}));
    } else if !out.quiet {
        println!("Removed {n} face model(s).");
    }
    Ok(())
}

pub fn enroll(
    out: &Output,
    u: &Option<String>,
    label: Option<&str>,
    calibrate: bool,
) -> Result<(), Failure> {
    let _agent = crate::polkit_agent::start();
    let c = Client::connect(Duration::from_secs(120))?;
    let json = out.json;
    let quiet = out.quiet;
    if !json && !quiet {
        println!(
            "Look at the camera from your usual distance. Liveness is checked: photos and screens are refused."
        );
    }
    let animate = !json && !quiet && std::io::stdout().is_terminal();
    let state = std::sync::Arc::new(std::sync::Mutex::new(Progress::default()));
    let painter = animate.then(|| FacePainter::start(state.clone()));
    let shared = state.clone();
    let res = c.enroll(&user(u), label.unwrap_or("default"), calibrate, move |hint, pose, done, total| {
        if json {
            println!("{}", serde_json::json!({"v": 1, "kind": "progress", "hint": hint, "pose": pose, "done": done, "total": total}));
        } else if animate {
            let mut p = shared.lock().unwrap_or_else(|e| e.into_inner());
            *p = Progress { hint: hint.to_string(), pose: pose.to_string(), done, total };
        } else if !quiet {
            let bar: String = (0..total).map(|i| if i < done { '█' } else { '░' }).collect();
            print!("\r\x1b[2K {bar}  {hint}");
            let _ = std::io::stdout().flush();
        }
    });
    if let Some(p) = painter {
        p.stop();
    }
    let id = res?;
    if json {
        out.json_doc(&serde_json::json!({"v": 1, "kind": "enrolled", "id": id}));
    } else if !quiet {
        println!("\r\x1b[2K Face model {id} enrolled. Try it with `ryface test`.");
    }
    Ok(())
}

#[derive(Default, Clone)]
struct Progress {
    hint: String,
    pose: String,
    done: u32,
    total: u32,
}

/// Redraws the schematic face below the prompt twice a second, alternating the straight
/// and the turned face so the movement to make is visible at a glance.
struct FacePainter {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

impl FacePainter {
    const LINES: usize = crate::term::face::HEIGHT + 1;

    fn start(state: std::sync::Arc<std::sync::Mutex<Progress>>) -> Self {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut out = std::io::stdout();
            let _ = write!(out, "\x1b[?25l"); // hide the cursor
            let mut first = true;
            let mut turned = false;
            while !flag.load(std::sync::atomic::Ordering::SeqCst) {
                let p = state.lock().unwrap_or_else(|e| e.into_inner()).clone();
                Self::paint(&mut out, &p, turned, first);
                first = false;
                turned = !turned;
                std::thread::sleep(Duration::from_millis(500));
            }
            // erase the drawing, leave the cursor where it started
            let _ = write!(out, "\x1b[{}F", Self::LINES);
            for _ in 0..Self::LINES {
                let _ = writeln!(out, "\x1b[2K");
            }
            let _ = write!(out, "\x1b[{}F\x1b[?25h", Self::LINES);
            let _ = out.flush();
        });
        Self { stop, thread }
    }

    fn paint(out: &mut std::io::Stdout, p: &Progress, turned: bool, first: bool) {
        if !first {
            let _ = write!(out, "\x1b[{}F", Self::LINES);
        }
        let pose = if p.pose.is_empty() {
            "center"
        } else {
            p.pose.as_str()
        };
        for line in crate::term::face::draw(pose, turned, true) {
            let _ = writeln!(out, "\x1b[2K{line}");
        }
        let bar: String = (0..p.total)
            .map(|i| if i < p.done { '█' } else { '░' })
            .collect();
        let _ = writeln!(out, "\x1b[2K {bar}  {}", p.hint);
        let _ = out.flush();
    }

    fn stop(self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = self.thread.join();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates() {
        assert_eq!(super::fmt_time(0), "1970-01-01 00:00 UTC");
        assert_eq!(super::fmt_time(1_796_036_400), "2026-11-30 11:00 UTC");
    }
}
