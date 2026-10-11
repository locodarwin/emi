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
//! Separators are ignored and the words are case-insensitive, so `ctrl_s`,
//! `CTRL-S` and `ctrls` are the same key. That is deliberate: a keybinding
//! config is edited by hand, and rejecting a plausible spelling over a hyphen
//! teaches the user nothing about the key it was meant to describe.
//!
//! A single character is the exception: `j` and `J` are different keys, which
//! they have to be, because the reader binds `S`, `D`, `L`, `R` and `G`
//! alongside their lowercase counterparts. `shift-j` is accepted as another
//! way of writing `J`, since that is the key a terminal reports for it.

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

        // Modifiers first, so what is left is the key itself. They are
        // matched without regard to case, but the remainder keeps the case it
        // was written with: `S` and `s` are two different keys, and emi binds
        // several uppercase ones (`S`, `D`, `L`, `R`, `G`), so a parser that
        // lowercased everything could not express half the keymap it exists
        // to override.
        let mut modifiers = KeyModifiers::NONE;
        let mut rest = cleaned.as_str();
        for (prefix, modifier) in [
            ("ctrl", KeyModifiers::CONTROL),
            ("alt", KeyModifiers::ALT),
            ("shift", KeyModifiers::SHIFT),
        ] {
            if rest
                .get(..prefix.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
            {
                modifiers |= modifier;
                rest = &rest[prefix.len()..];
            }
        }
        // Named and function keys are spelled in words, so they match
        // case-insensitively; a single character is matched as written.
        let lowered = rest.to_ascii_lowercase();
        // "shift-tab" removes the separator before filtering, so `shift-tab`
        // and `shifttab` both work; nothing above strips a bare "shift".
        let code = match lowered.as_str() {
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
            other => parse_function(other).or_else(|| parse_char(rest))?,
        };
        Some(normalize(Key { code, modifiers }))
    }
}

/// Settle the two spellings a terminal might send for the same key onto one.
///
/// Both rules exist because a key event and a config file do not describe a
/// shifted letter the same way, and the binding has to match the event.
fn normalize(key: Key) -> Key {
    let KeyCode::Char(ch) = key.code else {
        return key;
    };
    // On a chord, case is not meaningful: `Ctrl-S` arrives as `s` on most
    // terminals and `S` on some, so one spelling has to stand for both.
    if key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        return Key::new(KeyCode::Char(ch.to_ascii_lowercase()), key.modifiers);
    }
    // `shift-j` is how a person writes the key a terminal reports as `J`.
    // Recorded as written it would bind a lowercase `j` that the shifted key
    // never produces, so it becomes `J` and gives the shift back.
    if key.modifiers.contains(KeyModifiers::SHIFT) && ch.is_ascii_lowercase() {
        return Key::new(
            KeyCode::Char(ch.to_ascii_uppercase()),
            key.modifiers.difference(KeyModifiers::SHIFT),
        );
    }
    key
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
            Key::parse("1"),
            Some(Key::new(KeyCode::Char('1'), KeyModifiers::NONE))
        );
    }

    #[test]
    fn an_uppercase_letter_is_its_own_key() {
        // emi binds `S`, `D`, `L`, `R` and `G` in the reader, so a config
        // file that could not name them could not remap them either.
        assert_eq!(
            Key::parse("J"),
            Some(Key::new(KeyCode::Char('J'), KeyModifiers::NONE))
        );
        assert_ne!(Key::parse("J"), Key::parse("j"), "two different keys");
        for name in ["S", "D", "L", "R", "G"] {
            let key = Key::parse(name).expect(name);
            assert_eq!(
                key.code,
                KeyCode::Char(name.chars().next().unwrap()),
                "{name}"
            );
        }
    }

    #[test]
    fn an_uppercase_binding_matches_the_shifted_key_a_terminal_reports() {
        let bound = Key::parse("G").expect("G");
        // A terminal sends the shifted letter with SHIFT set; the binding
        // names neither, and must match anyway.
        assert!(bound.matches(KeyCode::Char('G'), KeyModifiers::SHIFT));
        assert!(bound.matches(KeyCode::Char('G'), KeyModifiers::NONE));
        assert!(
            !bound.matches(KeyCode::Char('g'), KeyModifiers::NONE),
            "the unshifted key is a different binding"
        );
    }

    #[test]
    fn shift_plus_a_letter_is_the_uppercase_key() {
        // `shift-j` is how a person writes `J`; recorded literally it would
        // bind a lowercase `j` the shifted key never produces.
        assert_eq!(Key::parse("shift-j"), Key::parse("J"));
        assert_eq!(
            Key::parse("shift-j"),
            Some(Key::new(KeyCode::Char('J'), KeyModifiers::NONE))
        );
    }

    #[test]
    fn a_chord_is_case_insensitive_either_way_it_is_written() {
        // Unlike a plain letter: `Ctrl-S` and `ctrl-s` are one chord, because
        // terminals disagree about which case they report for it.
        assert_eq!(Key::parse("Ctrl-S"), Key::parse("ctrl-s"));
        assert_eq!(Key::parse("Alt-X"), Key::parse("alt-x"));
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
