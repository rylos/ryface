//! A schematic face for `ryface enroll`: shows which way to move the head without reading.
//! Mirror view, as in a camera preview: turning to your left moves the face to the left of
//! the screen.

/// Lines drawn by [`draw`] (constant, so the drawing can be redrawn in place).
pub const HEIGHT: usize = 9;

const CONTENT_W: usize = 11;
const CONTENT_H: usize = 5;

const RESET: &str = "\x1b[0m";
const ARROW: &str = "\x1b[1;33m";
const GOOD: &str = "\x1b[1;32m";

/// Draws the face for `pose` (`center`, `left`, `right`, `up`, `down`, `hold`, `ok`).
/// `turned` alternates between the straight face and the face turned toward the target,
/// so the movement reads as an animation. `color` enables ANSI colours.
pub fn draw(pose: &str, turned: bool, color: bool) -> Vec<String> {
    let (dx, dy): (i32, i32) = if turned {
        match pose {
            "left" => (-2, 0),
            "right" => (2, 0),
            "up" => (0, -1),
            "down" => (0, 1),
            _ => (0, 0),
        }
    } else {
        (0, 0)
    };
    let mut grid = [[' '; CONTENT_W]; CONTENT_H];
    let mut put = |x: i32, y: i32, c: char| {
        if (0..CONTENT_W as i32).contains(&x) && (0..CONTENT_H as i32).contains(&y) {
            grid[y as usize][x as usize] = c;
        }
    };
    let eye = if pose == "hold" { '◉' } else { '●' };
    put(2 + dx, 1 + dy, eye);
    put(8 + dx, 1 + dy, eye);
    put(5 + dx, 2 + dy, '▾');
    put(4 + dx, 3 + dy, '╰');
    put(5 + dx, 3 + dy, '─');
    put(6 + dx, 3 + dy, '╯');

    let paint = |s: &str, c: &str| {
        if color {
            format!("{c}{s}{RESET}")
        } else {
            s.to_string()
        }
    };
    let face_color = if pose == "ok" { GOOD } else { "" };
    let arrow_on = matches!(pose, "left" | "right" | "up" | "down");
    let side = |which: &str, glyph: &str| {
        if arrow_on && pose == which {
            paint(glyph, ARROW)
        } else {
            " ".repeat(glyph.chars().count())
        }
    };
    let pad = "  ";
    let mut lines = Vec::with_capacity(HEIGHT);
    let center_col = 2 + 1 + CONTENT_W / 2; // left arrow column + border
    lines.push(format!(
        "{pad}{}{}",
        " ".repeat(center_col),
        side("up", "▲")
    ));
    let border = |l: char, r: char| paint(&format!("{l}{}{r}", "─".repeat(CONTENT_W)), face_color);
    lines.push(format!("{pad}  {}", border('╭', '╮')));
    for (y, row) in grid.iter().enumerate() {
        let inner: String = row.iter().collect();
        let body = paint(&format!("│{inner}│"), face_color);
        let (l, r) = if y == CONTENT_H / 2 {
            (side("left", "◀"), side("right", "▶"))
        } else {
            (" ".into(), " ".into())
        };
        lines.push(format!("{pad}{l} {body} {r}"));
    }
    lines.push(format!("{pad}  {}", border('╰', '╯')));
    lines.push(format!(
        "{pad}{}{}",
        " ".repeat(center_col),
        side("down", "▼")
    ));
    debug_assert_eq!(lines.len(), HEIGHT);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(pose: &str, turned: bool) -> String {
        draw(pose, turned, false).join("\n")
    }

    #[test]
    fn constant_height_and_width() {
        for pose in ["center", "left", "right", "up", "down", "hold", "ok", ""] {
            for turned in [false, true] {
                let lines = draw(pose, turned, false);
                assert_eq!(lines.len(), HEIGHT);
                assert!(
                    lines
                        .iter()
                        .all(|l| l.chars().count() <= 2 + 2 + CONTENT_W + 4)
                );
            }
        }
    }

    #[test]
    fn arrows_point_the_right_way() {
        assert!(plain("left", false).contains('◀'));
        assert!(!plain("left", false).contains('▶'));
        assert!(plain("right", true).contains('▶'));
        assert!(
            plain("up", true)
                .lines()
                .next()
                .expect("line")
                .contains('▲')
        );
        assert!(
            plain("down", true)
                .lines()
                .last()
                .expect("line")
                .contains('▼')
        );
        assert!(!plain("center", true).contains(['◀', '▶', '▲', '▼']));
    }

    #[test]
    fn turned_face_moves() {
        let eyes_col = |s: &str| s.lines().find(|l| l.contains('●')).expect("line").find('●');
        let straight = eyes_col(&plain("left", false));
        let turned = eyes_col(&plain("left", true));
        assert!(turned < straight);
        let turned_right = eyes_col(&plain("right", true));
        assert!(turned_right > straight);
    }
}
