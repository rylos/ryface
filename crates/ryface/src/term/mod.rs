//! Drawing camera images in a terminal: kitty graphics protocol, sixel, or Unicode
//! half-blocks. No external image or terminal-graphics libraries.

mod canvas;
mod encode;
pub mod face;

pub use canvas::{Canvas, Rgb};
pub use encode::{Protocol, detect_protocol, encode};

/// Size of one terminal cell in pixels (TIOCGWINSZ), with a sane fallback.
pub fn cell_pixels() -> (u32, u32) {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    // SAFETY: TIOCGWINSZ fills a winsize struct.
    let ok = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) } == 0;
    if ok && ws.ws_col > 0 && ws.ws_row > 0 && ws.ws_xpixel > 0 && ws.ws_ypixel > 0 {
        (
            (ws.ws_xpixel / ws.ws_col) as u32,
            (ws.ws_ypixel / ws.ws_row) as u32,
        )
    } else {
        (8, 16)
    }
}

/// Largest cell area with the image's aspect ratio inside `max_cols` x `max_rows`.
pub fn fit_cells(
    img_w: u32,
    img_h: u32,
    max_cols: u16,
    max_rows: u16,
    cell: (u32, u32),
) -> (u16, u16) {
    let (cw, ch) = (cell.0.max(1) as f64, cell.1.max(1) as f64);
    let aspect = img_w as f64 / img_h.max(1) as f64;
    let mut cols = max_cols as f64;
    let mut rows = cols * cw / aspect / ch;
    if rows > max_rows as f64 {
        rows = max_rows as f64;
        cols = rows * ch * aspect / cw;
    }
    (cols.floor().max(1.0) as u16, rows.floor().max(1.0) as u16)
}
