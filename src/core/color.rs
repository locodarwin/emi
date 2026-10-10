//! Turning a palette's 24-bit colours into what a terminal can actually show.
//!
//! Palettes are written in hex, because that is how palettes are written.
//! Terminals are not always 24-bit: a tmux session over a serial line, a CI
//! log, an old console, anything. So every colour is reduced to the depth in
//! hand, and the reduction is the difference between "roughly the right
//! shade" and "obviously wrong".
//!
//! This is pure arithmetic over bytes - no terminal types - so the whole
//! reduction is unit-testable headless. Discovering the terminal's depth is a
//! terminal question and lives in the ui layer.

/// How many colours the terminal can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Depth {
    /// The 16 basic colours.
    Ansi16,
    /// The xterm 256-colour palette.
    Ansi256,
    /// 24-bit colour.
    TrueColor,
}

impl Depth {
    /// Classify crossterm's colour count. It reports `u16::MAX` for a
    /// 24-bit terminal, which is why this is a range match and not equality.
    pub fn from_count(count: u16) -> Depth {
        match count {
            0..=16 => Depth::Ansi16,
            17..=256 => Depth::Ansi256,
            _ => Depth::TrueColor,
        }
    }
}

/// Split a hex literal into its channels. `0xRRGGBB`, as palettes write them.
pub fn hex(value: u32) -> (u8, u8, u8) {
    (
        ((value >> 16) & 0xff) as u8,
        ((value >> 8) & 0xff) as u8,
        (value & 0xff) as u8,
    )
}

/// Join channels back into a hex literal.
pub fn to_hex(red: u8, green: u8, blue: u8) -> u32 {
    (u32::from(red) << 16) | (u32::from(green) << 8) | u32::from(blue)
}

/// The RGB of one entry in the xterm 256-colour palette.
///
/// The 16 system entries are the common xterm defaults; a terminal may define
/// its own, but these are what a palette is reduced against in practice. The
/// 6x6x6 cube has evenly spaced levels and the 24 grey steps run from near
/// black to near white.
pub fn xterm_rgb(index: u8) -> (u8, u8, u8) {
    const SYSTEM: [(u8, u8, u8); 16] = [
        (0x00, 0x00, 0x00),
        (0xcd, 0x00, 0x00),
        (0x00, 0xcd, 0x00),
        (0xcd, 0xcd, 0x00),
        (0x00, 0x00, 0xee),
        (0xcd, 0x00, 0xcd),
        (0x00, 0xcd, 0xcd),
        (0xe5, 0xe5, 0xe5),
        (0x7f, 0x7f, 0x7f),
        (0xff, 0x00, 0x00),
        (0x00, 0xff, 0x00),
        (0xff, 0xff, 0x00),
        (0x5c, 0x5c, 0xff),
        (0xff, 0x00, 0xff),
        (0x00, 0xff, 0xff),
        (0xff, 0xff, 0xff),
    ];
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    match index {
        0..=15 => SYSTEM[usize::from(index)],
        16..=231 => {
            let offset = usize::from(index) - 16;
            (
                LEVELS[offset / 36],
                LEVELS[(offset / 6) % 6],
                LEVELS[offset % 6],
            )
        }
        232..=255 => {
            let level = 8 + 10 * (u16::from(index) - 232);
            let level = level as u8;
            (level, level, level)
        }
    }
}

/// Squared distance between two colours.
///
/// Squared rather than square-rooted because the ordering is all that matters
/// and this is called for every candidate.
fn distance(target: (u8, u8, u8), candidate: (u8, u8, u8)) -> u32 {
    let dr = i32::from(target.0) - i32::from(candidate.0);
    let dg = i32::from(target.1) - i32::from(candidate.1);
    let db = i32::from(target.2) - i32::from(candidate.2);
    (dr * dr + dg * dg + db * db) as u32
}

/// The xterm 256 index whose colour is nearest to `(red, green, blue)`.
///
/// Only entries 16-255 are searched. The first 16 are the *system* colours,
/// which a terminal is free to redefine - a palette that means "this blue"
/// should land on the fixed part of the palette, not on whatever the user's
/// colour scheme happens to have made index 4.
pub fn nearest_256(red: u8, green: u8, blue: u8) -> u8 {
    let target = (red, green, blue);
    let mut best = 16u8;
    let mut best_distance = u32::MAX;
    for index in 16..=255u8 {
        let candidate = xterm_rgb(index);
        let score = distance(target, candidate);
        if score < best_distance {
            best_distance = score;
            best = index;
        }
    }
    best
}

/// The basic ANSI index (0-15) whose colour is nearest to `(red, green, blue)`.
///
/// Unlike [`nearest_256`] this does search the system block, because on a
/// 16-colour terminal those are the only colours there are.
pub fn nearest_16(red: u8, green: u8, blue: u8) -> u8 {
    let target = (red, green, blue);
    let mut best = 0u8;
    let mut best_distance = u32::MAX;
    for index in 0..16u8 {
        let candidate = xterm_rgb(index);
        let score = distance(target, candidate);
        if score < best_distance {
            best_distance = score;
            best = index;
        }
    }
    best
}

/// Lighten a colour towards white by `amount` percent, for backgrounds that
/// need to sit behind text without competing with it.
pub fn lighten(red: u8, green: u8, blue: u8, amount: u8) -> (u8, u8, u8) {
    let amount = u32::from(amount);
    let mix = |channel: u8| {
        let value = u32::from(channel);
        (value + (255 - value) * amount / 100) as u8
    };
    (mix(red), mix(green), mix(blue))
}

/// Darken a colour towards black by `amount` percent.
pub fn darken(red: u8, green: u8, blue: u8, amount: u8) -> (u8, u8, u8) {
    let mix = |channel: u8| ((u32::from(channel) * (100 - u32::from(amount))) / 100) as u8;
    (mix(red), mix(green), mix(blue))
}

#[cfg(test)]
mod tests {
    use super::{
        Depth, darken, distance, hex, lighten, nearest_16, nearest_256, to_hex, xterm_rgb,
    };

    #[test]
    fn depth_is_classified_by_the_count_a_terminal_reports() {
        assert_eq!(Depth::from_count(0), Depth::Ansi16);
        assert_eq!(Depth::from_count(16), Depth::Ansi16);
        assert_eq!(Depth::from_count(17), Depth::Ansi256);
        assert_eq!(Depth::from_count(256), Depth::Ansi256);
        // crossterm reports u16::MAX for a 24-bit terminal.
        assert_eq!(Depth::from_count(u16::MAX), Depth::TrueColor);
    }

    #[test]
    fn hex_splits_and_joins() {
        assert_eq!(hex(0x89b4fa), (0x89, 0xb4, 0xfa));
        assert_eq!(hex(0x000000), (0, 0, 0));
        assert_eq!(hex(0xffffff), (255, 255, 255));
        assert_eq!(to_hex(0x89, 0xb4, 0xfa), 0x89b4fa);
    }

    #[test]
    fn the_xterm_palette_has_the_shape_it_is_documented_to_have() {
        // The cube's corners are the extremes.
        assert_eq!(xterm_rgb(16), (0, 0, 0));
        assert_eq!(xterm_rgb(231), (255, 255, 255));
        // The six cube levels.
        assert_eq!(xterm_rgb(17), (0, 0, 95));
        // The grey ramp runs from near black to near white.
        assert_eq!(xterm_rgb(232), (8, 8, 8));
        assert_eq!(xterm_rgb(255), (238, 238, 238));
        // Every entry is a colour, and the system block is the usual one.
        assert_eq!(xterm_rgb(0), (0, 0, 0));
        assert_eq!(xterm_rgb(15), (255, 255, 255));
    }

    #[test]
    fn an_exact_palette_colour_reduces_to_itself() {
        // Colours that are already in the fixed part of the 256 palette must
        // not drift.
        for index in 16..=255u8 {
            let (r, g, b) = xterm_rgb(index);
            assert_eq!(nearest_256(r, g, b), index, "index {index} moved");
        }
    }

    #[test]
    fn reduction_never_lands_on_a_system_colour() {
        // 0-15 are the terminal's own; a palette should not depend on them.
        // Black happens to be index 16 as well as index 0.
        assert_eq!(nearest_256(0, 0, 0), 16);
        assert_eq!(nearest_256(255, 255, 255), 231);
        for (target, name) in [
            ((0x00u8, 0x00u8, 0xeeu8), "terminal blue"),
            ((0xffu8, 0x00u8, 0x00u8), "terminal red"),
            ((0x89u8, 0xb4u8, 0xfau8), "catppuccin blue"),
        ] {
            assert!(
                nearest_256(target.0, target.1, target.2) >= 16,
                "{name} reduced into the system block"
            );
        }
    }

    #[test]
    fn a_brand_new_shade_reduces_to_its_nearest_neighbour() {
        // The point of reduction: a colour the terminal cannot show still
        // lands on something recognisably like it.
        let blue = nearest_256(0x89, 0xb4, 0xfa);
        let (br, bg, bb) = xterm_rgb(blue);
        assert!(distance((0x89, 0xb4, 0xfa), (br, bg, bb)) < 30_000);
        // Pure primaries land on the cube entries for them.
        assert_eq!(nearest_256(0, 0, 0), 16);
        assert_eq!(nearest_256(255, 0, 0), 196);
        assert_eq!(nearest_256(255, 255, 255), 231);
    }

    #[test]
    fn greys_reduce_to_the_grey_ramp_not_the_cube() {
        // A mid grey should not turn into a saturated cube entry.
        let index = nearest_256(0x40, 0x40, 0x40);
        assert!(index >= 232, "expected the grey ramp, got {index}");
    }

    #[test]
    fn the_basic_sixteen_cover_the_primary_hues() {
        assert_eq!(nearest_16(0, 0, 0), 0);
        assert_eq!(nearest_16(255, 255, 255), 15);
        let red = nearest_16(0xff, 0x00, 0x00);
        let green = nearest_16(0x00, 0xff, 0x00);
        let blue = nearest_16(0x00, 0x00, 0xff);
        assert_ne!(red, green);
        assert_ne!(green, blue);
        assert_ne!(red, blue);
    }

    #[test]
    fn reduction_to_sixteen_is_never_worse_than_to_256() {
        // Coarser palette, so it can never be closer.
        let target = (0xcd, 0xd6, 0xf4);
        let at256 = distance(target, {
            let (r, g, b) = xterm_rgb(nearest_256(target.0, target.1, target.2));
            (r, g, b)
        });
        let at16 = distance(target, {
            let (r, g, b) = xterm_rgb(nearest_16(target.0, target.1, target.2));
            (r, g, b)
        });
        assert!(
            at16 >= at256,
            "16-colour distance {at16} beat 256-colour {at256}"
        );
    }

    #[test]
    fn lightening_and_darkening_move_in_the_expected_direction() {
        let (r, g, b) = (100, 150, 200);
        let (lr, lg, lb) = lighten(r, g, b, 50);
        assert!(lr > r && lg > g && lb > b);
        assert_eq!((lr, lg, lb), (177, 202, 227));
        let (dr, dg, db) = darken(r, g, b, 50);
        assert!(dr < r && dg < g && db < b);
        assert_eq!((dr, dg, db), (50, 75, 100));
    }

    #[test]
    fn mixing_at_the_extremes_is_a_no_op() {
        assert_eq!(lighten(10, 20, 30, 0), (10, 20, 30));
        assert_eq!(darken(10, 20, 30, 0), (10, 20, 30));
        assert_eq!(lighten(10, 20, 30, 100), (255, 255, 255));
        assert_eq!(darken(10, 20, 30, 100), (0, 0, 0));
    }
}
