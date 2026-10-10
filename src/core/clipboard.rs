//! Copying text to the terminal's clipboard, and reading one back.
//!
//! Copying is done entirely in-band: OSC 52 tells the surrounding terminal (or
//! tmux, with `set-clipboard on`) to write its own clipboard, so emi opens no
//! browser and shells out to nothing. If the terminal does not support OSC 52
//! the sequence is simply ignored.
//!
//! Reading is the one place emi cannot stay in-band. There is no escape
//! sequence that returns clipboard *contents* - the terminal only ever writes
//! - so paste has to ask an external helper. It is deliberately narrow:
//!
//! - A fixed table of known clipboard programs is tried in order, macOS first,
//!   then Wayland, then X11. Nothing about the program is derived from the
//!   document, the environment beyond `WAYLAND_DISPLAY`/`DISPLAY`, or the user.
//! - Each is run directly, never through a shell, so nothing in the buffer can
//!   be interpreted as a command.
//! - Failure is `None`, not an error message on screen: a terminal with no
//!   clipboard helper simply does not have paste.
//!
//! This is the single deliberate exception to "emi never shells out", and it
//! exists because the alternative is shipping copy without paste.

use std::process::Command;

const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 (RFC 4648, with `=` padding).
fn base64(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let first = chunk[0] as u32;
        let second = *chunk.get(1).unwrap_or(&0) as u32;
        let third = *chunk.get(2).unwrap_or(&0) as u32;
        let word = (first << 16) | (second << 8) | third;
        out.push(TABLE[(word >> 18) as usize & 63] as char);
        out.push(TABLE[(word >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(word >> 6) as usize & 63] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[word as usize & 63] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// The OSC 52 sequence that copies `text` to the terminal's clipboard.
pub fn osc52(text: &str) -> String {
    format!("\x1b]52;c;{}\x07", base64(text.as_bytes()))
}

/// One candidate clipboard reader: a program and the arguments that make it
/// print the clipboard to stdout.
const READERS: &[(&str, &[&str])] = &[
    ("pbpaste", &[]),
    ("wl-paste", &["--no-newline"]),
    ("xclip", &["-selection", "clipboard", "-out"]),
    ("xsel", &["--clipboard", "--output"]),
];

/// Read the system clipboard, or `None` when no helper is available or none of
/// them produced output.
///
/// The program is executed directly rather than through a shell, so text in
/// the clipboard is never parsed as a command.
pub fn read() -> Option<String> {
    for (program, args) in READERS {
        let Ok(output) = Command::new(program).args(*args).output() else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        if text.is_empty() {
            continue;
        }
        // Clipboard helpers often end their output with a newline that the
        // user did not copy; dropping it keeps a single paste from injecting a
        // stray line into the document.
        return Some(text.trim_end_matches(['\n', '\r']).to_string());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_rfc_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
        assert_eq!(base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn osc52_wraps_the_base64_payload() {
        assert_eq!(
            osc52("https://example.com"),
            "\x1b]52;c;aHR0cHM6Ly9leGFtcGxlLmNvbQ==\x07"
        );
    }

    #[test]
    fn base64_pads_to_the_right_length() {
        // One and two byte payloads take two and one pad characters; a whole
        // triple takes none.
        assert!(base64(b"a").ends_with("=="));
        assert!(base64(b"ab").ends_with('='));
        assert!(!base64(b"abc").ends_with('='));
        // Every payload length encodes to a multiple of four characters.
        for len in 0..24usize {
            assert_eq!(
                base64(&vec![b'a'; len]).len().div_ceil(4) * 4,
                base64(&vec![b'a'; len]).len()
            );
            assert_eq!(base64(&vec![b'a'; len]).len() % 4, 0);
        }
    }

    #[test]
    fn the_reader_table_is_a_fixed_allowlist() {
        // Nothing in the table may be built from user input, and each entry is
        // a bare program name with literal arguments.
        for (program, args) in READERS {
            assert!(
                !program.is_empty() && !program.contains('/') && !program.contains(' '),
                "{program} should be a bare program name"
            );
            for arg in *args {
                assert!(!arg.contains(';'), "{arg} should not look shell-ish");
            }
        }
    }

    #[test]
    fn reading_a_clipboard_never_panics_and_is_optional() {
        // Whether this returns Some or None depends on the machine; the point
        // is that asking is always safe.
        let _ = read();
    }
}
