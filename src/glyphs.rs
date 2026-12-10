//! The fixed glyph table. Every glyph the program can draw has a one-byte
//! index here: printable ASCII first (so index 0 is the space), then the
//! block, shade and box-drawing characters the looks use.

/// Default ramp, darkest to brightest.
pub const DEFAULT_RAMP: &str = " .:-=+*vxzucnoQ0$8B%#@";

/// Named character sets, darkest glyph first.
pub const PRESETS: &[(&str, &str)] = &[
    ("classic", DEFAULT_RAMP),
    ("simple", " .:-=+*#%@"),
    ("dense", " .'`^\",:;Il!i><~+_-?][}{1)(|/tfjrxnuvczXYUJCLQ0OZmwqpdbkhao*#MW&8%B@$"),
    ("blocks", " ·░▒▓█"),
    ("lines", " .-~=═#"),
    ("binary", " .01"),
];

/// The glyphs of a preset, by name.
pub fn preset(name: &str) -> Option<&'static str> {
    PRESETS.iter().find(|(n, _)| n.eq_ignore_ascii_case(name.trim())).map(|(_, r)| *r)
}

/// A preset name, or a ramp spelled out, as glyph indices.
pub fn charset(s: &str) -> Result<Vec<u8>, String> {
    parse_ramp(preset(s).unwrap_or(s))
}

const EXTRA: &str = "░▒▓█▀▄▌▐▖▗▘▙▚▛▜▝▞▟─│┌┐└┘├┤┬┴┼═║╭╮╯╰╱╲·";

/// Number of glyphs in the table.
pub fn count() -> usize {
    95 + EXTRA.chars().count()
}

/// The character for a glyph index (unknown indices draw as a space).
pub fn char_of(idx: u8) -> char {
    let i = idx as usize;
    if i < 95 {
        (b' ' + i as u8) as char
    } else {
        EXTRA.chars().nth(i - 95).unwrap_or(' ')
    }
}

/// The glyph index of a character, if the table has it.
pub fn index_of(c: char) -> Option<u8> {
    if (' '..='~').contains(&c) {
        return Some(c as u8 - b' ');
    }
    EXTRA.chars().position(|e| e == c).map(|p| (95 + p) as u8)
}

/// Same as `index_of` but falls back to a space; for static tables in looks.
pub fn g(c: char) -> u8 {
    index_of(c).unwrap_or(0)
}

/// Glyph indices for each character of a string.
pub fn indices(s: &str) -> Vec<u8> {
    s.chars().map(g).collect()
}

/// Parses a ramp, rejecting characters the table can't draw.
pub fn parse_ramp(s: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for c in s.chars() {
        match index_of(c) {
            Some(i) => out.push(i),
            None => return Err(format!("glyph {c:?} is not in lunascii's glyph table")),
        }
    }
    if out.len() < 2 {
        return Err("a ramp needs at least two glyphs".into());
    }
    if out.len() > 255 {
        return Err("a ramp can have at most 255 glyphs".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn table_round_trips() {
        assert!(count() < 256);
        for i in 0..count() as u8 {
            assert_eq!(index_of(char_of(i)), Some(i), "glyph {i}");
        }
        assert_eq!(index_of(' '), Some(0));
        assert_eq!(index_of('€'), None);
    }
    #[test]
    fn default_ramp_parses() {
        let r = parse_ramp(DEFAULT_RAMP).unwrap();
        assert_eq!(r.len(), DEFAULT_RAMP.chars().count());
        assert_eq!(r[0], 0);
        assert!(parse_ramp("x").is_err());
        assert!(parse_ramp(" €").is_err());
    }
    #[test]
    fn presets_parse_and_start_dark() {
        for (name, r) in PRESETS {
            let g = charset(name).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(g.len(), r.chars().count());
            assert_eq!(g[0], 0, "{name} starts with a space");
        }
        assert_eq!(charset("Blocks").unwrap(), parse_ramp(" ·░▒▓█").unwrap());
        assert_eq!(charset(" #").unwrap(), vec![0, g('#')]);
    }
}
