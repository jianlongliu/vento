// SPDX-License-Identifier: GPL-3.0-or-later
//
//! GPUI keystrokes as the far end wants them: an X11 keysym plus a stable
//! identity per logical key, and the modifier keys a chord implies.
//!
//! GPUI's Linux backends do not deliver key events for modifier keys; they
//! report the modifier state instead. Shift is sent from that state, since a
//! tap of it has to reach the far end even when no other key is pressed;
//! Ctrl, Alt and Super are replayed around each key they modify. Everything
//! else arrives as a logical key with its modifiers resolved (Ctrl+C arrives
//! as key `c` with `control`).
//!
//! A key is identified by its logical name. The name can change while the
//! key is held (releasing Shift first turns `!` into `1`), so a release also
//! names the other character of a US-layout pair and the session releases
//! whichever one it has down.

use gpui::Keystroke;

pub const SHIFT_L: u32 = 0xffe1;
pub const CONTROL_L: u32 = 0xffe3;
pub const ALT_L: u32 = 0xffe9;
pub const SUPER_L: u32 = 0xffeb;
pub const DELETE: u32 = 0xffff;

pub const SHIFT_ID: i64 = 1_000_001;
const CONTROL_ID: i64 = 1_000_002;
const ALT_ID: i64 = 1_000_003;
const SUPER_ID: i64 = 1_000_004;

/// The modifier keys a chord needs replayed, as `(key_id, keysym)`. Shift is
/// not here: it is sent from the modifier state, because a tap of Shift has
/// to reach the far end even when no other key is pressed. Ctrl, Alt and
/// Super are replayed around each key they modify.
pub fn chord_modifiers(keystroke: &Keystroke) -> Vec<(i64, u32)> {
    let mut mods = Vec::new();
    if keystroke.modifiers.control && !is_modifier_key(&keystroke.key) {
        mods.push((CONTROL_ID, CONTROL_L));
    }
    if keystroke.modifiers.alt && !is_modifier_key(&keystroke.key) {
        mods.push((ALT_ID, ALT_L));
    }
    if keystroke.modifiers.platform && !is_modifier_key(&keystroke.key) {
        mods.push((SUPER_ID, SUPER_L));
    }
    mods
}

fn is_modifier_key(key: &str) -> bool {
    matches!(
        key,
        "shift"
            | "control"
            | "ctrl"
            | "alt"
            | "option"
            | "platform"
            | "super"
            | "meta"
            | "function"
            | "fn"
            | "capslock"
            | "caps_lock"
    )
}

/// The other character the same US-layout key types with Shift. GPUI names
/// a key after the character it currently types, so when Shift changes
/// between a press and its release the release arrives under the twin's
/// name.
pub fn shift_twin(key: &str) -> Option<&'static str> {
    const PAIRS: [(&str, &str); 21] = [
        ("`", "~"),
        ("1", "!"),
        ("2", "@"),
        ("3", "#"),
        ("4", "$"),
        ("5", "%"),
        ("6", "^"),
        ("7", "&"),
        ("8", "*"),
        ("9", "("),
        ("0", ")"),
        ("-", "_"),
        ("=", "+"),
        ("[", "{"),
        ("]", "}"),
        ("\\", "|"),
        (";", ":"),
        ("'", "\""),
        (",", "<"),
        (".", ">"),
        ("/", "?"),
    ];
    for (plain, shifted) in PAIRS {
        if key == plain {
            return Some(shifted);
        }
        if key == shifted {
            return Some(plain);
        }
    }
    None
}

/// The keysym to send for the key itself.
pub fn keysym(keystroke: &Keystroke) -> Option<u32> {
    let chord =
        keystroke.modifiers.control || keystroke.modifiers.alt || keystroke.modifiers.platform;
    if chord || keystroke.key_char.is_none() {
        return name_to_keysym(&keystroke.key);
    }
    let c = keystroke.key_char.as_ref()?.chars().next()?;
    Some(char_keysym(c))
}

/// A stable identity for this logical key within the process.
pub fn key_id(key: &str) -> i64 {
    // FNV-1a; the only requirement is that a release finds its press.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.bytes() {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    (hash & 0x0fff_ffff_ffff_ffff) as i64
}

fn char_keysym(c: char) -> u32 {
    let cp = c as u32;
    if cp <= 0xff { cp } else { 0x0100_0000 | cp }
}

fn name_to_keysym(key: &str) -> Option<u32> {
    if let Some(c) = single_char(key) {
        return Some(char_keysym(c));
    }
    let sym = match key {
        "return" | "enter" => 0xff0d,
        "tab" => 0xff09,
        "backspace" => 0xff08,
        "escape" | "esc" => 0xff1b,
        "delete" => DELETE,
        "insert" => 0xff63,
        "home" => 0xff50,
        "end" => 0xff57,
        "pageup" | "page_up" => 0xff55,
        "pagedown" | "page_down" => 0xff56,
        "left" | "arrowleft" | "arrow_left" => 0xff51,
        "up" | "arrowup" | "arrow_up" => 0xff52,
        "right" | "arrowright" | "arrow_right" => 0xff53,
        "down" | "arrowdown" | "arrow_down" => 0xff54,
        "space" => 0x20,
        "f1" => 0xffbe,
        "f2" => 0xffbf,
        "f3" => 0xffc0,
        "f4" => 0xffc1,
        "f5" => 0xffc2,
        "f6" => 0xffc3,
        "f7" => 0xffc4,
        "f8" => 0xffc5,
        "f9" => 0xffc6,
        "f10" => 0xffc7,
        "f11" => 0xffc8,
        "f12" => 0xffc9,
        "shift" => SHIFT_L,
        "control" | "ctrl" => CONTROL_L,
        "alt" | "option" => ALT_L,
        "platform" | "super" | "meta" | "cmd" | "command" => SUPER_L,
        "capslock" | "caps_lock" => 0xffe5,
        "numlock" | "num_lock" => 0xff7f,
        "menu" => 0xff67,
        "print" | "printscreen" => 0xff61,
        "pause" => 0xff13,
        "kp_enter" => 0xff8d,
        _ => return None,
    };
    Some(sym)
}

fn single_char(key: &str) -> Option<char> {
    let mut chars = key.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    if c.is_ascii_uppercase() {
        Some(c.to_ascii_lowercase())
    } else {
        Some(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Modifiers;

    fn stroke(
        key: &str,
        key_char: Option<&str>,
        control: bool,
        alt: bool,
        shift: bool,
        platform: bool,
    ) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                control,
                alt,
                shift,
                platform,
                function: false,
            },
            key: key.to_string(),
            key_char: key_char.map(str::to_string),
        }
    }

    #[test]
    fn characters_and_named_keys_become_keysyms() {
        assert_eq!(
            keysym(&stroke("a", Some("a"), false, false, false, false)),
            Some(0x61)
        );
        assert_eq!(
            keysym(&stroke("a", Some("A"), false, false, true, false)),
            Some(0x41)
        );
        assert_eq!(
            keysym(&stroke("return", None, false, false, false, false)),
            Some(0xff0d)
        );
        assert_eq!(
            keysym(&stroke("left", None, false, false, false, false)),
            Some(0xff51)
        );
        assert_eq!(
            keysym(&stroke("f12", None, false, false, false, false)),
            Some(0xffc9)
        );
    }

    #[test]
    fn a_chord_uses_the_key_name() {
        let ctrl_c = stroke("c", Some("c"), true, false, false, false);
        assert_eq!(keysym(&ctrl_c), Some(0x63));
    }

    #[test]
    fn a_chord_replays_ctrl_alt_and_super_but_not_shift() {
        let ctrl_c = stroke("c", Some("c"), true, false, false, false);
        assert_eq!(chord_modifiers(&ctrl_c), vec![(CONTROL_ID, CONTROL_L)]);

        let ctrl_shift_c = stroke("c", Some("C"), true, false, true, false);
        assert_eq!(
            chord_modifiers(&ctrl_shift_c),
            vec![(CONTROL_ID, CONTROL_L)]
        );

        let alt_super_c = stroke("c", Some("c"), false, true, false, true);
        assert_eq!(
            chord_modifiers(&alt_super_c),
            vec![(ALT_ID, ALT_L), (SUPER_ID, SUPER_L)]
        );

        let shift_c = stroke("c", Some("C"), false, false, true, false);
        assert!(chord_modifiers(&shift_c).is_empty());
    }

    #[test]
    fn a_release_finds_the_shift_level_it_was_pressed_at() {
        assert_eq!(shift_twin("1"), Some("!"));
        assert_eq!(shift_twin("!"), Some("1"));
        assert_eq!(shift_twin(","), Some("<"));
        assert_eq!(shift_twin("\\"), Some("|"));
        assert_eq!(shift_twin("a"), None);
        assert_eq!(shift_twin("left"), None);
    }

    #[test]
    fn named_keys_have_no_shift_twin() {
        for key in ["enter", "tab", "pageup", "f1", "space"] {
            assert_eq!(shift_twin(key), None, "{key}");
        }
    }

    #[test]
    fn unicode_becomes_a_unicode_keysym() {
        assert_eq!(
            keysym(&stroke("é", Some("é"), false, false, false, false)),
            Some(0xe9)
        );
        assert_eq!(
            keysym(&stroke("中", Some("中"), false, false, false, false)),
            Some(0x0100_0000 | 0x4e2d)
        );
    }

    #[test]
    fn key_identities_are_stable_and_distinct() {
        assert_eq!(key_id("a"), key_id("a"));
        assert_ne!(key_id("a"), key_id("b"));
        assert_ne!(key_id("left"), key_id("right"));
    }
}
