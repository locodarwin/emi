//! Parsing key names and the bindings a user can override.
//!
//! A config file that can change a keybinding needs to name keys in text, and
//! the spellings have to be the ones people actually type. These are the ones
//! accepted:
//!
//! | Written | Means |
//! | --- | --- |
//! | `j`, `space`, `enter`, `esc`, `tab`, `backspace` | a plain key |
//! | `f1` .. `f12` | a function key |
//! | `up`, `down`, `left`, `right`, `home`, `end`, `pgup`, `pgdn` | a cursor key |
//! | `Ctrl-S`, `alt-x`, `shift-tab` | a chord, modifiers first |
//!
//! Names are case-insensitive and separators are ignored, so `ctrl_s`,
//! `CTRL-S` and `ctrls` are the same key. That is deliberate: a keybinding
//! config is edited by hand, and rejecting a plausible spelling over a hyphen
//! teaches the user nothing about the key it was meant to describe.

use crossterm::event::{KeyCode, KeyModifiers};

/// A key as written in a config file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub code: KeyCode,
    pub modifiers: KeyModifiers,
}

impl Key {
    pub fn new(code: KeyCode, modifiers: KeyModifiers) -> Self {
        Self { code, modifiers }
    }

    /// Parse one key name. `None` for anything not recognised.
    pub fn parse(text: &str) -> Option<Key> {
        let cleaned: String = text
            .chars()
            .filter(|ch| !matches!(ch, '-' | '_' | '+' | ' '))
            .collect();
        if cleaned.is_empty() {
            return None;
        }
        let lowered = cleaned.to_ascii_lowercase();

        // Modifiers first, so what is left is the key itself.
        let mut modifiers = KeyModifiers::NONE;
        let mut rest = lowered.as_str();
        for (prefix, modifier) in [
            ("ctrl", KeyModifiers::CONTROL),
            ("alt", KeyModifiers::ALT),
            ("shift", KeyModifiers::SHIFT),
        ] {
            if let Some(stripped) = rest.strip_prefix(prefix) {
                modifiers |= modifier;
                rest = stripped;
            }
        }
        // "shift-tab" removes the separator before filtering, so `shift-tab`
        // and `shifttab` both work; nothing above strips a bare "shift".
        let code = match rest {
            "space" => KeyCode::Char(' '),
            "enter" | "return" => KeyCode::Enter,
            "esc" | "escape" => KeyCode::Esc,
            "tab" => KeyCode::Tab,
            "backtab" => KeyCode::BackTab,
            "backspace" | "bs" => KeyCode::Backspace,
            "delete" | "del" => KeyCode::Delete,
            "insert" | "ins" => KeyCode::Insert,
            "home" => KeyCode::Home,
            "end" => KeyCode::End,
            "pageup" | "pgup" => KeyCode::PageUp,
            "pagedown" | "pgdn" => KeyCode::PageDown,
            "up" => KeyCode::Up,
            "down" => KeyCode::Down,
            "left" => KeyCode::Left,
            "right" => KeyCode::Right,
            "null" => KeyCode::Null,
            other => parse_function(other).or_else(|| parse_char(other))?,
        };
        Some(Key { code, modifiers })
    }
}

/// `f1` through `f12`.
fn parse_function(text: &str) -> Option<KeyCode> {
    let number: u8 = text.strip_prefix('f')?.parse().ok()?;
    if (1..=12).contains(&number) {
        Some(KeyCode::F(number))
    } else {
        None
    }
}

/// A single character, which is any single character that is not a modifier
/// name on its own.
fn parse_char(text: &str) -> Option<KeyCode> {
    let mut chars = text.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    // A bare modifier name is not a key.
    if matches!(ch, 'c' | 'a' | 's') && matches!(text, "ctrl" | "alt" | "shift") {
        return None;
    }
    Some(KeyCode::Char(ch))
}

impl Key {
    /// Whether this key matches a key event.
    ///
    /// Two allowances, both because terminals disagree:
    ///
    /// - Only the modifiers the binding names must be present. A terminal
    ///   that reports SHIFT or NONE of its own should not stop a binding
    ///   matching.
    /// - On a chord, case is not meaningful. `Ctrl-S` arrives as `s` on most
    ///   terminals and `S` on some, and a config file should not care which.
    ///   Plain letter keys keep their case, so `j` and `J` stay distinct.
    pub fn matches(&self, code: KeyCode, modifiers: KeyModifiers) -> bool {
        let chord = self
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let same_code = match (self.code, code) {
            (KeyCode::Char(bound), KeyCode::Char(given)) if chord => {
                bound.eq_ignore_ascii_case(&given)
            }
            (bound, given) => bound == given,
        };
        if !same_code {
            return false;
        }
        let mut wanted = self.modifiers;
        if let KeyCode::Char(ch) = self.code
            && ch.is_ascii_uppercase()
        {
            wanted.remove(KeyModifiers::SHIFT);
        }
        wanted & modifiers == wanted
    }
}

#[cfg(test)]
mod tests {
    use super::Key;
    use crossterm::event::{KeyCode, KeyModifiers};

    #[test]
    fn plain_keys_parse() {
        assert_eq!(
            Key::parse("j"),
            Some(Key::new(KeyCode::Char('j'), KeyModifiers::NONE))
        );
        assert_eq!(
            Key::parse("J"),
            Some(Key::new(KeyCode::Char('j'), KeyModifiers::NONE))
        );
        assert_eq!(
            Key::parse("1"),
            Some(Key::new(KeyCode::Char('1'), KeyModifiers::NONE))
        );
    }

    #[test]
    fn named_keys_parse() {
        for (text, code) in [
            ("space", KeyCode::Char(' ')),
            ("enter", KeyCode::Enter),
            ("esc", KeyCode::Esc),
            ("escape", KeyCode::Esc),
            ("tab", KeyCode::Tab),
            ("backspace", KeyCode::Backspace),
            ("delete", KeyCode::Delete),
            ("home", KeyCode::Home),
            ("end", KeyCode::End),
            ("pgup", KeyCode::PageUp),
            ("pgdn", KeyCode::PageDown),
            ("pageup", KeyCode::PageUp),
            ("up", KeyCode::Up),
            ("down", KeyCode::Down),
        ] {
            assert_eq!(
                Key::parse(text),
                Some(Key::new(code, KeyModifiers::NONE)),
                "{text}"
            );
        }
    }

    #[test]
    fn function_keys_parse() {
        assert_eq!(
            Key::parse("f1"),
            Some(Key::new(KeyCode::F(1), KeyModifiers::NONE))
        );
        assert_eq!(
            Key::parse("F12"),
            Some(Key::new(KeyCode::F(12), KeyModifiers::NONE))
        );
        assert_eq!(Key::parse("f13"), None, "there is no F13 in the table");
        assert_eq!(Key::parse("f0"), None);
    }

    #[test]
    fn chords_parse_with_every_modifier() {
        assert_eq!(
            Key::parse("Ctrl-S"),
            Some(Key::new(KeyCode::Char('s'), KeyModifiers::CONTROL))
        );
        assert_eq!(
            Key::parse("ctrl-w"),
            Some(Key::new(KeyCode::Char('w'), KeyModifiers::CONTROL))
        );
        assert_eq!(
            Key::parse("alt-x"),
            Some(Key::new(KeyCode::Char('x'), KeyModifiers::ALT))
        );
        assert_eq!(
            Key::parse("shift-tab"),
            Some(Key::new(KeyCode::Tab, KeyModifiers::SHIFT))
        );
    }

    #[test]
    fn separators_are_optional_so_a_typo_is_not_fatal() {
        // The same key, written the three plausible ways.
        let expected = Key::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
        assert_eq!(Key::parse("ctrl-s"), Some(expected));
        assert_eq!(Key::parse("ctrl_s"), Some(expected));
        assert_eq!(Key::parse("ctrl s"), Some(expected));
        assert_eq!(Key::parse("ctrls"), Some(expected));
        assert_eq!(Key::parse("CTRL-S"), Some(expected));
    }

    #[test]
    fn a_chord_with_a_named_key_still_parses() {
        assert_eq!(
            Key::parse("Ctrl-Enter"),
            Some(Key::new(KeyCode::Enter, KeyModifiers::CONTROL))
        );
        assert_eq!(
            Key::parse("alt-f1"),
            Some(Key::new(KeyCode::F(1), KeyModifiers::ALT))
        );
    }

    #[test]
    fn an_unknown_key_does_not_parse() {
        assert_eq!(Key::parse(""), None);
        assert_eq!(Key::parse("-"), None);
        assert_eq!(Key::parse("qq"), None, "two characters is not one key");
        assert_eq!(Key::parse("nonsense"), None);
        assert_eq!(Key::parse("ctrl-nonsense"), None);
    }

    #[test]
    fn a_bare_modifier_name_is_not_a_key() {
        assert_eq!(Key::parse("ctrl"), None);
        assert_eq!(Key::parse("alt"), None);
        assert_eq!(Key::parse("shift"), None);
        // But they are still keys when something is on them.
        assert!(Key::parse("ctrl-a").is_some());
    }

    #[test]
    fn matching_ignores_shift_the_terminal_added() {
        // Ctrl-S arrives as 's' on most terminals and 'S' on some.
        let binding = Key::parse("Ctrl-S").expect("parses");
        assert!(binding.matches(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert!(binding.matches(KeyCode::Char('S'), KeyModifiers::CONTROL));
        assert!(
            !binding.matches(KeyCode::Char('s'), KeyModifiers::NONE),
            "an unbound modifier should not match"
        );
    }

    #[test]
    fn matching_requires_the_modifiers_a_binding_names() {
        let plain = Key::parse("j").expect("parses");
        assert!(plain.matches(KeyCode::Char('j'), KeyModifiers::NONE));
        assert!(plain.matches(KeyCode::Char('j'), KeyModifiers::SHIFT));

        let ctrl = Key::parse("ctrl-b").expect("parses");
        assert!(ctrl.matches(KeyCode::Char('b'), KeyModifiers::CONTROL));
        assert!(!ctrl.matches(KeyCode::Char('b'), KeyModifiers::ALT));
    }
}
