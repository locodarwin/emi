//! The kitty graphics protocol: the bytes that put a picture on a terminal
//! that speaks it.
//!
//! An image is transmitted once, by id, as RGBA in base64 chunks, and then
//! placed by id wherever its reservation sits on screen, scaled by the
//! terminal into the cell box the layout reserved. Every placement is
//! deleted and the visible ones placed again whenever the set changes: a
//! scroll, a resize, a split. The terminal keeps the pixels, so a re-place
//! is one short escape.
//!
//! Nothing here reads a terminal response. Whether the terminal speaks the
//! protocol is decided by [`detect`] from the environment, because the
//! query form needs a reply read back through the same input the key
//! events come through, and a wrong guess there costs a hung start.

use std::io::Write;

/// Whether the terminal, as the environment describes it, draws kitty
/// graphics. kitty, Ghostty, WezTerm and Konsole do; tmux does not pass the
/// sequences through without a setting emi cannot see, so under it the
/// answer is no whatever the outer terminal is.
pub fn detect(env: impl Fn(&str) -> Option<String>) -> bool {
    if env("TMUX").is_some_and(|value| !value.is_empty()) {
        return false;
    }
    if env("TERM").is_some_and(|term| term == "xterm-kitty" || term == "xterm-ghostty") {
        return true;
    }
    if env("KITTY_WINDOW_ID").is_some() || env("KONSOLE_VERSION").is_some() {
        return true;
    }
    env("TERM_PROGRAM")
        .is_some_and(|program| matches!(program.as_str(), "WezTerm" | "ghostty" | "kitty"))
}

/// Whether the terminal, as the environment describes it, speaks the kitty
/// keyboard protocol: kitty, Ghostty, WezTerm and foot do. Under it every
/// modified key arrives unambiguously - `Shift-F3`, which a terminal's own
/// encoding makes indistinguishable from a cursor-position report, a lone
/// `Esc`, `Shift-Tab`. Asked for from the environment rather than queried,
/// for the reason [`detect`] is: the reply would come through the key
/// input, and a terminal that never answers would hold the start.
pub fn keyboard_protocol(env: impl Fn(&str) -> Option<String>) -> bool {
    if env("TMUX").is_some_and(|value| !value.is_empty()) {
        return false;
    }
    if env("TERM").is_some_and(|term| {
        term == "xterm-kitty" || term == "xterm-ghostty" || term == "foot" || term == "foot-extra"
    }) {
        return true;
    }
    if env("KITTY_WINDOW_ID").is_some() {
        return true;
    }
    env("TERM_PROGRAM")
        .is_some_and(|program| matches!(program.as_str(), "WezTerm" | "ghostty" | "kitty"))
}

/// One image on screen: which, where, how big, and how much of its top is
/// cut off by the scroll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub id: u32,
    /// Screen column and row of the top-left cell, 0-based.
    pub col: u16,
    pub row: u16,
    /// The cell box the image is scaled into.
    pub cols: u16,
    pub rows: u16,
    /// The source rectangle in pixels: `x, y, width, height`.
    pub crop: (u32, u32, u32, u32),
}

/// The largest payload one chunk carries, from the protocol.
const CHUNK: usize = 4096;

/// What a picture is sent as: raw RGBA, or the PNG file itself when it
/// is one and needed no scaling, which is a quarter of the bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Rgba,
    Png,
}

/// Transmit `data` as image `id`, in chunks, without displaying it.
pub fn transmit(out: &mut Vec<u8>, id: u32, format: Format, width: u32, height: u32, data: &[u8]) {
    let data = base64(data);
    let chunks: Vec<&[u8]> = data.chunks(CHUNK).collect();
    let last = chunks.len().saturating_sub(1);
    let f = match format {
        Format::Rgba => 32,
        Format::Png => 100,
    };
    for (index, chunk) in chunks.iter().enumerate() {
        let more = if index == last { 0 } else { 1 };
        out.extend_from_slice(b"\x1b_G");
        if index == 0 {
            let _ = write!(out, "a=t,f={f},s={width},v={height},i={id},q=2,m={more}");
        } else {
            let _ = write!(out, "m={more}");
        }
        out.push(b';');
        out.extend_from_slice(chunk);
        out.extend_from_slice(b"\x1b\\");
    }
}

/// Place image `placed.id` at its cell, scaled into its box, showing only
/// its crop. The cursor is saved and restored around the move, so the
/// editor's caret stays where the frame put it.
pub fn place(out: &mut Vec<u8>, placed: &Placed) {
    let (x, y, w, h) = placed.crop;
    let _ = write!(
        out,
        "\x1b7\x1b[{};{}H\x1b_Ga=p,i={},c={},r={},x={x},y={y},w={w},h={h},C=1,q=2\x1b\\\x1b8",
        placed.row + 1,
        placed.col + 1,
        placed.id,
        placed.cols,
        placed.rows,
    );
}

/// Delete every placement on screen. The pixels stay with the terminal.
pub fn delete_all(out: &mut Vec<u8>) {
    out.extend_from_slice(b"\x1b_Ga=d,q=2\x1b\\");
}

/// Delete image `id` and its pixels: the file changed, or emi is leaving.
pub fn delete_image(out: &mut Vec<u8>, id: u32) {
    let _ = write!(out, "\x1b_Ga=d,d=I,i={id},q=2\x1b\\");
}

/// The bytes that take the screen from `last` to `wanted`: nothing when
/// they are the same, otherwise every placement deleted and each wanted
/// one placed. Returns whether anything was written.
pub fn frame(out: &mut Vec<u8>, wanted: &[Placed], last: &[Placed]) -> bool {
    if wanted == last {
        return false;
    }
    delete_all(out);
    for placed in wanted {
        place(out, placed);
    }
    true
}

/// Standard base64 with padding. Twenty lines here against a crate for the
/// one caller that needs it.
fn base64(bytes: &[u8]) -> Vec<u8> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let n = match *group {
            [a, b, c] => (u32::from(a) << 16) | (u32::from(b) << 8) | u32::from(c),
            [a, b] => (u32::from(a) << 16) | (u32::from(b) << 8),
            [a] => u32::from(a) << 16,
            _ => unreachable!("chunks(3) yields one to three bytes"),
        };
        out.push(ALPHABET[(n >> 18) as usize & 63]);
        out.push(ALPHABET[(n >> 12) as usize & 63]);
        out.push(if group.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63]
        } else {
            b'='
        });
        out.push(if group.len() > 2 {
            ALPHABET[n as usize & 63]
        } else {
            b'='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Format, Placed, base64, delete_all, delete_image, detect, frame, place, transmit};
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        move |key: &str| map.get(key).cloned()
    }

    #[test]
    fn detection_reads_the_environment_and_refuses_tmux() {
        assert!(detect(env(&[("TERM", "xterm-kitty")])));
        assert!(detect(env(&[("TERM", "xterm-ghostty")])));
        assert!(detect(env(&[
            ("TERM", "xterm-256color"),
            ("KITTY_WINDOW_ID", "1")
        ])));
        assert!(detect(env(&[
            ("TERM", "xterm-256color"),
            ("TERM_PROGRAM", "WezTerm")
        ])));
        assert!(detect(env(&[("KONSOLE_VERSION", "230800")])));
        assert!(!detect(env(&[("TERM", "xterm-256color")])));
        assert!(!detect(env(&[
            ("TERM", "xterm-kitty"),
            ("TMUX", "/tmp/tmux-1000/default,1,0")
        ])));
        assert!(!detect(env(&[])));
    }

    #[test]
    fn the_keyboard_protocol_is_asked_for_where_it_is_spoken() {
        use super::keyboard_protocol;
        assert!(keyboard_protocol(env(&[("TERM", "xterm-kitty")])));
        assert!(keyboard_protocol(env(&[("TERM", "foot")])));
        assert!(keyboard_protocol(env(&[
            ("TERM", "xterm-256color"),
            ("TERM_PROGRAM", "WezTerm")
        ])));
        assert!(!keyboard_protocol(env(&[("TERM", "xterm-256color")])));
        assert!(!keyboard_protocol(env(&[
            ("TERM", "xterm-kitty"),
            ("TMUX", "/tmp/tmux-1000/default,1,0")
        ])));
        // Konsole draws pictures but does not speak the keyboard protocol.
        assert!(!keyboard_protocol(env(&[("KONSOLE_VERSION", "230800")])));
    }

    #[test]
    fn base64_matches_the_known_vectors() {
        assert_eq!(base64(b""), b"");
        assert_eq!(base64(b"f"), b"Zg==");
        assert_eq!(base64(b"fo"), b"Zm8=");
        assert_eq!(base64(b"foo"), b"Zm9v");
        assert_eq!(base64(b"foobar"), b"Zm9vYmFy");
        assert_eq!(base64(&[0xff, 0xff, 0xff]), b"////");
    }

    #[test]
    fn a_transmit_is_chunked_with_the_keys_on_the_first_chunk_only() {
        // 4000 pixels of RGBA is 16000 bytes, 21336 bytes of base64: six
        // chunks, five of 4096 and the last of 856.
        let rgba = vec![0u8; 4000 * 4];
        let mut out = Vec::new();
        transmit(&mut out, 7, Format::Rgba, 80, 50, &rgba);
        let text = String::from_utf8(out).unwrap();
        let chunks: Vec<&str> = text.split("\x1b\\").filter(|c| !c.is_empty()).collect();
        assert_eq!(chunks.len(), 6);
        assert!(
            chunks[0].starts_with("\x1b_Ga=t,f=32,s=80,v=50,i=7,q=2,m=1;"),
            "{}",
            &chunks[0][..40]
        );
        assert_eq!(
            chunks[0].len(),
            "\x1b_Ga=t,f=32,s=80,v=50,i=7,q=2,m=1;".len() + 4096
        );
        for chunk in &chunks[1..5] {
            assert!(chunk.starts_with("\x1b_Gm=1;"));
            assert_eq!(chunk.len(), "\x1b_Gm=1;".len() + 4096);
        }
        assert!(chunks[5].starts_with("\x1b_Gm=0;"));
        assert_eq!(chunks[5].len(), "\x1b_Gm=0;".len() + 856);
        // One small image is one chunk, with m=0 on it.
        let mut out = Vec::new();
        transmit(&mut out, 1, Format::Rgba, 1, 1, &[1, 2, 3, 4]);
        assert_eq!(out, b"\x1b_Ga=t,f=32,s=1,v=1,i=1,q=2,m=0;AQIDBA==\x1b\\");
        // A PNG goes as itself.
        let mut out = Vec::new();
        transmit(&mut out, 2, Format::Png, 9, 9, b"\x89PNG");
        assert_eq!(out, b"\x1b_Ga=t,f=100,s=9,v=9,i=2,q=2,m=0;iVBORw==\x1b\\");
    }

    #[test]
    fn a_placement_moves_the_cursor_there_and_back() {
        let mut out = Vec::new();
        place(
            &mut out,
            &Placed {
                id: 3,
                col: 4,
                row: 9,
                cols: 40,
                rows: 12,
                crop: (0, 25, 400, 275),
            },
        );
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "\x1b7\x1b[10;5H\x1b_Ga=p,i=3,c=40,r=12,x=0,y=25,w=400,h=275,C=1,q=2\x1b\\\x1b8"
        );
        let mut out = Vec::new();
        delete_all(&mut out);
        assert_eq!(out, b"\x1b_Ga=d,q=2\x1b\\");
        let mut out = Vec::new();
        delete_image(&mut out, 3);
        assert_eq!(out, b"\x1b_Ga=d,d=I,i=3,q=2\x1b\\");
    }

    #[test]
    fn a_frame_writes_nothing_while_nothing_moved() {
        let one = Placed {
            id: 1,
            col: 0,
            row: 1,
            cols: 10,
            rows: 5,
            crop: (0, 0, 100, 50),
        };
        let mut out = Vec::new();
        let some = std::slice::from_ref(&one);
        assert!(!frame(&mut out, some, some));
        assert!(out.is_empty());
        assert!(frame(&mut out, some, &[]));
        assert!(out.starts_with(b"\x1b_Ga=d,q=2\x1b\\\x1b7"));
        let mut out = Vec::new();
        assert!(frame(&mut out, &[], some));
        assert_eq!(out, b"\x1b_Ga=d,q=2\x1b\\");
    }
}
