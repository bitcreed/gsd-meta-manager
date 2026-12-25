//! The editing keys that the one-line text prompts share.

use crossterm::event::{KeyCode, KeyModifiers};

/// Apply an editing key to `text`, whose caret is always at the end. Returns whether the
/// key was one.
///
/// A character is appended when `accept` takes it after the present text, Backspace
/// removes one, Ctrl+U clears and Ctrl+W deletes the last word. Another character with
/// only Ctrl or only Alt is a command, not text. With both it is text: Windows reports
/// AltGr that way.
pub(super) fn edit_text(
    text: &mut String,
    code: KeyCode,
    modifiers: KeyModifiers,
    accept: impl Fn(&str, char) -> bool,
) -> bool {
    let ctrl = modifiers.contains(KeyModifiers::CONTROL);
    let alt = modifiers.contains(KeyModifiers::ALT);
    match code {
        KeyCode::Backspace => {
            text.pop();
        }
        KeyCode::Char('u' | 'U') if ctrl && !alt => text.clear(),
        KeyCode::Char('w' | 'W') if ctrl && !alt => delete_word(text),
        KeyCode::Char(c) if ctrl == alt && accept(text, c) => text.push(c),
        _ => return false,
    }
    true
}

/// Remove the last word and what separates it from the end. A word ends at white space
/// or at `/`, so one part of a path goes at a time.
fn delete_word(text: &mut String) {
    let separates = |c: char| c.is_whitespace() || c == '/';
    let word_end = text.trim_end_matches(separates).len();
    let word_start = text[..word_end]
        .rfind(separates)
        .and_then(|at| text[at..].chars().next().map(|c| at + c.len_utf8()));
    text.truncate(word_start.unwrap_or(0));
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: KeyModifiers = KeyModifiers::NONE;
    const CTRL: KeyModifiers = KeyModifiers::CONTROL;
    const ALT: KeyModifiers = KeyModifiers::ALT;

    /// `text` after `code`, and whether the key did something.
    fn edited(text: &str, code: KeyCode, modifiers: KeyModifiers) -> (String, bool) {
        let mut text = text.to_owned();
        let done = edit_text(&mut text, code, modifiers, |_, c| c != '!');
        (text, done)
    }

    #[test]
    fn the_editing_keys() {
        let key = KeyCode::Char;
        for (text, code, modifiers, after) in [
            ("a", key('b'), NONE, "ab"),
            ("a", key('B'), KeyModifiers::SHIFT, "aB"),
            ("a", key('@'), CTRL | ALT, "a@"),
            ("caf\u{e9}\u{4e16}", KeyCode::Backspace, NONE, "caf\u{e9}"),
            ("", KeyCode::Backspace, NONE, ""),
            ("one two", key('u'), CTRL, ""),
            ("/gsd-quick fix it", key('w'), CTRL, "/gsd-quick fix "),
            ("/gsd-quick fix ", key('w'), CTRL, "/gsd-quick "),
            ("~/projects/foo/", key('w'), CTRL, "~/projects/"),
            ("~/projects/f\u{4e16}o", key('w'), CTRL, "~/projects/"),
            ("one\u{3000}two", key('w'), CTRL, "one\u{3000}"),
            ("one", key('w'), CTRL, ""),
            ("/", key('w'), CTRL, ""),
            ("", key('w'), CTRL, ""),
        ] {
            let expected = (after.to_owned(), true);
            assert_eq!(edited(text, code, modifiers), expected, "{text:?} {code:?}");
        }
    }

    #[test]
    fn other_chords_and_refused_characters_change_nothing() {
        for (code, modifiers) in [
            (KeyCode::Char('x'), CTRL),
            (KeyCode::Char('x'), ALT),
            (KeyCode::Char('u'), ALT),
            (KeyCode::Char('w'), ALT),
            (KeyCode::Char('!'), NONE),
            (KeyCode::Enter, NONE),
            (KeyCode::Left, NONE),
        ] {
            let expected = ("one two".to_owned(), false);
            assert_eq!(edited("one two", code, modifiers), expected, "{code:?}");
        }
    }
}
