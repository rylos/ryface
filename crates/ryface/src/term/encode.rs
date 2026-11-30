//! Image encoders for the three terminal output protocols.

use super::Canvas;
use std::fmt::Write;

/// How images are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Kitty,
    Sixel,
    Blocks,
}

/// Picks the best protocol the terminal offers: it is asked directly (kitty graphics query
/// and primary device attributes, which list sixel as attribute 4). The environment is only
/// a fallback for terminals that do not answer.
pub fn detect_protocol() -> Protocol {
    probe().unwrap_or_else(guess_from_env)
}

/// Asks the terminal on `/dev/tty`. `None` when there is no terminal or no answer.
fn probe() -> Option<Protocol> {
    let reply = query_tty(
        // kitty graphics query (1x1 RGB pixel, answered only by terminals that implement
        // the protocol), then DA1, which every terminal answers: its reply ends the wait.
        b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[c",
        std::time::Duration::from_millis(300),
    )?;
    Some(parse_reply(&reply))
}

/// Kitty if the graphics query was acknowledged, sixel if DA1 lists attribute 4.
fn parse_reply(reply: &[u8]) -> Protocol {
    let text = String::from_utf8_lossy(reply);
    if text.contains("_Gi=31;OK") {
        return Protocol::Kitty;
    }
    if let Some(start) = text.find("\x1b[?")
        && let Some(len) = text[start..].find('c')
        && text[start + 3..start + len].split(';').any(|a| a == "4")
    {
        return Protocol::Sixel;
    }
    Protocol::Blocks
}

/// Writes `query` to the controlling terminal in raw mode and reads until the DA1 reply
/// (`ESC [ ? … c`) or the timeout.
fn query_tty(query: &[u8], timeout: std::time::Duration) -> Option<Vec<u8>> {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    let mut tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .ok()?;
    let fd = tty.as_raw_fd();
    // SAFETY: termios is a plain C struct filled by tcgetattr.
    let mut saved: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: valid fd and pointer.
    if unsafe { libc::tcgetattr(fd, &mut saved) } != 0 {
        return None;
    }
    let mut raw = saved;
    // SAFETY: raw is a valid termios.
    unsafe { libc::cfmakeraw(&mut raw) };
    // SAFETY: valid fd and pointer.
    if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &raw) } != 0 {
        return None;
    }
    let mut reply = Vec::new();
    if tty.write_all(query).and_then(|_| tty.flush()).is_ok() {
        read_until_da1(&mut tty, &mut reply, timeout);
    }
    // SAFETY: restore what tcgetattr returned.
    unsafe { libc::tcsetattr(fd, libc::TCSANOW, &saved) };
    (!reply.is_empty()).then_some(reply)
}

fn read_until_da1(tty: &mut std::fs::File, reply: &mut Vec<u8>, timeout: std::time::Duration) {
    use std::io::Read;
    use std::os::fd::AsRawFd;
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return;
        }
        let mut pfd = libc::pollfd {
            fd: tty.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd.
        if unsafe { libc::poll(&mut pfd, 1, left.as_millis().max(1) as i32) } <= 0 {
            return;
        }
        let mut buf = [0u8; 256];
        match tty.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(k) => reply.extend_from_slice(&buf[..k]),
        }
        if da1_complete(reply) {
            return;
        }
    }
}

fn da1_complete(reply: &[u8]) -> bool {
    reply
        .windows(3)
        .position(|w| w == b"\x1b[?")
        .is_some_and(|i| reply[i..].contains(&b'c'))
}

/// Fallback when the terminal does not answer. Inside tmux/screen graphics need passthrough
/// configuration, so half-blocks are used.
fn guess_from_env() -> Protocol {
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    let term = var("TERM");
    let prog = var("TERM_PROGRAM");
    if !var("TMUX").is_empty() || term.starts_with("screen") || term.starts_with("tmux") {
        return Protocol::Blocks;
    }
    if !var("KITTY_WINDOW_ID").is_empty()
        || term.contains("kitty")
        || term.contains("ghostty")
        || prog.eq_ignore_ascii_case("ghostty")
        || prog.eq_ignore_ascii_case("WezTerm")
        || !var("KONSOLE_VERSION").is_empty()
    {
        return Protocol::Kitty;
    }
    if term.starts_with("foot")
        || term.contains("mlterm")
        || term.contains("sixel")
        || prog.eq_ignore_ascii_case("contour")
    {
        return Protocol::Sixel;
    }
    Protocol::Blocks
}

/// Encodes `img` to fill `cols` x `rows` cells at the current cursor position.
/// `cell` is the cell size in pixels; `truecolor` matters for half-blocks only.
pub fn encode(
    proto: Protocol,
    img: &Canvas,
    cols: u16,
    rows: u16,
    cell: (u32, u32),
    truecolor: bool,
) -> String {
    match proto {
        Protocol::Blocks => blocks(img, cols, rows, truecolor),
        Protocol::Kitty => kitty(img, cols, rows, cell),
        Protocol::Sixel => sixel(img, cols, rows, cell),
    }
}

fn blocks(img: &Canvas, cols: u16, rows: u16, truecolor: bool) -> String {
    let small = img.resized(cols as u32, rows as u32 * 2);
    let mut s = String::with_capacity(cols as usize * rows as usize * 40);
    for row in 0..rows as u32 {
        for x in 0..cols as u32 {
            let top = small.get(x, row * 2);
            let bot = small.get(x, row * 2 + 1);
            if truecolor {
                let _ = write!(
                    s,
                    "\x1b[38;2;{};{};{}m\x1b[48;2;{};{};{}m\u{2580}",
                    top.0, top.1, top.2, bot.0, bot.1, bot.2
                );
            } else {
                let _ = write!(
                    s,
                    "\x1b[38;5;{}m\x1b[48;5;{}m\u{2580}",
                    ansi256(top),
                    ansi256(bot)
                );
            }
        }
        s.push_str("\x1b[0m");
        if row + 1 < rows as u32 {
            s.push_str("\r\n");
        }
    }
    s
}

/// Nearest xterm-256 colour: grey ramp for neutral pixels, 6x6x6 cube otherwise.
fn ansi256(c: super::Rgb) -> u8 {
    let (r, g, b) = (c.0 as i32, c.1 as i32, c.2 as i32);
    let spread = r.max(g).max(b) - r.min(g).min(b);
    if spread < 24 {
        let v = (r + g + b) / 3;
        if v < 8 {
            return 16;
        }
        if v > 238 {
            return 231;
        }
        return 232 + ((v - 8) * 24 / 231) as u8;
    }
    let q = |v: i32| ((v * 5 + 127) / 255) as u8;
    16 + 36 * q(r) + 6 * q(g) + q(b)
}

fn kitty(img: &Canvas, cols: u16, rows: u16, cell: (u32, u32)) -> String {
    // Send at most the pixels the cells can show; the terminal scales to c x r cells.
    let (pw, ph) = (cols as u32 * cell.0, rows as u32 * cell.1);
    let src = if img.width > pw || img.height > ph {
        img.resized(pw, ph)
    } else {
        img.clone()
    };
    let payload = base64(&src.data);
    let mut s = String::with_capacity(payload.len() + 256);
    let chunks: Vec<&[u8]> = payload.as_bytes().chunks(4096).collect();
    for (i, chunk) in chunks.iter().enumerate() {
        let more = u8::from(i + 1 < chunks.len());
        if i == 0 {
            let _ = write!(
                s,
                "\x1b_Ga=T,f=24,s={},v={},c={},r={},i=1,q=2,C=1,m={more};",
                src.width, src.height, cols, rows
            );
        } else {
            let _ = write!(s, "\x1b_Gm={more};");
        }
        s.push_str(std::str::from_utf8(chunk).unwrap_or_default());
        s.push_str("\x1b\\");
    }
    s
}

fn sixel(img: &Canvas, cols: u16, rows: u16, cell: (u32, u32)) -> String {
    let (pw, ph) = (cols as u32 * cell.0, rows as u32 * cell.1);
    let src = img.resized(pw, ph);
    // Palette: 252 greys (the full IR range without visible banding), then the saturated
    // overlay colours on their own entries: 256 registers, what sixel terminals provide.
    const GREYS: u32 = 252;
    let overlay = [
        super::Rgb::GREEN,
        super::Rgb::RED,
        super::Rgb::AMBER,
        super::Rgb::CYAN,
    ];
    let index = |c: super::Rgb| -> u32 {
        if let Some(i) = overlay.iter().position(|o| *o == c) {
            return GREYS + i as u32;
        }
        let v = (c.0 as u32 * 77 + c.1 as u32 * 150 + c.2 as u32 * 29) >> 8;
        v * (GREYS - 1) / 255
    };
    let mut s = String::new();
    let _ = write!(s, "\x1bPq\"1;1;{};{}", src.width, src.height);
    for i in 0..GREYS {
        let p = i * 100 / (GREYS - 1);
        let _ = write!(s, "#{i};2;{p};{p};{p}");
    }
    for (i, c) in overlay.iter().enumerate() {
        let pct = |v: u8| v as u32 * 100 / 255;
        let _ = write!(
            s,
            "#{};2;{};{};{}",
            GREYS + i as u32,
            pct(c.0),
            pct(c.1),
            pct(c.2)
        );
    }
    let ncolors = (GREYS as usize) + overlay.len();
    let w = src.width as usize;
    let idx: Vec<u8> = (0..src.height)
        .flat_map(|y| (0..src.width).map(move |x| (x, y)))
        .map(|(x, y)| index(src.get(x, y)) as u8)
        .collect();
    let mut bits = vec![0u8; w * ncolors];
    let mut used = vec![false; ncolors];
    for band in (0..src.height as usize).step_by(6) {
        // clear only the rows the previous band used
        for c in 0..ncolors {
            if used[c] {
                bits[c * w..(c + 1) * w].iter_mut().for_each(|b| *b = 0);
                used[c] = false;
            }
        }
        for dy in 0..6 {
            let y = band + dy;
            if y >= src.height as usize {
                break;
            }
            for x in 0..w {
                let c = idx[y * w + x] as usize;
                bits[c * w + x] |= 1 << dy;
                used[c] = true;
            }
        }
        let mut first = true;
        for c in 0..ncolors {
            if !used[c] {
                continue;
            }
            if !first {
                s.push('$');
            }
            first = false;
            let _ = write!(s, "#{c}");
            let row = &bits[c * w..(c + 1) * w];
            let mut x = 0;
            while x < w {
                let v = row[x];
                let mut run = 1;
                while x + run < w && row[x + run] == v {
                    run += 1;
                }
                let ch = (63 + v) as char;
                if run > 3 {
                    let _ = write!(s, "!{run}{ch}");
                } else {
                    for _ in 0..run {
                        s.push(ch);
                    }
                }
                x += run;
            }
        }
        s.push('-');
    }
    s.push_str("\x1b\\");
    s
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_replies() {
        // kitty: graphics OK, DA1 without sixel
        assert_eq!(
            parse_reply(b"\x1b_Gi=31;OK\x1b\\\x1b[?62;22c"),
            Protocol::Kitty
        );
        // foot: no graphics reply, DA1 with attribute 4
        assert_eq!(parse_reply(b"\x1b[?62;4;22;28c"), Protocol::Sixel);
        // plain VT220-like terminal
        assert_eq!(parse_reply(b"\x1b[?62;1;6;22c"), Protocol::Blocks);
        // "4" must be a whole attribute, not part of "42"
        assert_eq!(parse_reply(b"\x1b[?64;42c"), Protocol::Blocks);
        assert!(da1_complete(b"junk\x1b[?62;4c"));
        assert!(!da1_complete(b"\x1b[?62;4"));
    }

    #[test]
    fn base64_matches_rfc4648() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn blocks_output_shape() {
        let c = Canvas::from_luma(4, 4, &[128; 16]);
        let s = blocks(&c, 2, 2, false);
        assert_eq!(s.matches('\u{2580}').count(), 4);
        assert_eq!(s.matches("\r\n").count(), 1);
    }

    #[test]
    fn sixel_is_well_formed() {
        let c = Canvas::from_luma(8, 12, &[200; 96]);
        let s = sixel(&c, 1, 1, (8, 12));
        assert!(s.starts_with("\x1bPq"));
        assert!(s.ends_with("\x1b\\"));
        assert_eq!(s.matches('-').count(), 2); // two 6-row bands
    }

    #[test]
    fn kitty_chunks() {
        let c = Canvas::from_luma(64, 64, &[1; 4096]);
        let s = kitty(&c, 8, 4, (8, 16));
        assert!(s.starts_with("\x1b_Ga=T,f=24,s=64,v=64,c=8,r=4"));
        assert!(s.contains("m=0;"));
    }

    #[test]
    fn grey_maps_to_grey_ramp() {
        assert_eq!(ansi256(super::super::Rgb(0, 0, 0)), 16);
        assert!((232..=255).contains(&ansi256(super::super::Rgb(128, 128, 128))));
    }
}
