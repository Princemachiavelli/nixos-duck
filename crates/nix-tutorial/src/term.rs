//! vt100 callbacks: answer terminal queries the way a real terminal would.
//!
//! systemd's serial getty sizes the terminal by parking the cursor at
//! 32766;32766 and sending a cursor-position request (`ESC[6n`); the clamped
//! position comes back as the size. Without an answer, login stalls.

#[derive(Default)]
pub struct Replies {
    /// Bytes to send back to the guest.
    pub pending: Vec<u8>,
}

impl vt100::Callbacks for Replies {
    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        i1: Option<u8>,
        _i2: Option<u8>,
        params: &[&[u16]],
        c: char,
    ) {
        if c != 'n' || i1.is_some() {
            return;
        }
        match params.first().and_then(|p| p.first()) {
            // Device status report: "OK".
            Some(5) => self.pending.extend_from_slice(b"\x1b[0n"),
            // Cursor position report (1-based).
            Some(6) => {
                let (row, col) = screen.cursor_position();
                self.pending
                    .extend_from_slice(format!("\x1b[{};{}R", row + 1, col + 1).as_bytes());
            }
            _ => {}
        }
    }
}

pub type Parser = vt100::Parser<Replies>;

pub fn new_parser(rows: u16, cols: u16) -> Parser {
    vt100::Parser::new_with_callbacks(rows, cols, 2000, Replies::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_size_probe_at_query_time() {
        let mut p = new_parser(30, 100);
        // Save cursor, park far away, query, restore: what systemd sends.
        p.process(b"hello\x1b7\x1b[32766;32766H\x1b[6n\x1b8");
        assert_eq!(p.callbacks().pending, b"\x1b[30;100R");
        // The cursor was restored afterwards.
        assert_eq!(p.screen().cursor_position(), (0, 5));
    }

    #[test]
    fn query_split_across_chunks() {
        let mut p = new_parser(24, 80);
        p.process(b"\x1b[");
        p.process(b"6n");
        assert_eq!(p.callbacks().pending, b"\x1b[1;1R");
    }

    #[test]
    fn status_report() {
        let mut p = new_parser(24, 80);
        p.process(b"\x1b[5n");
        assert_eq!(p.callbacks().pending, b"\x1b[0n");
    }
}
