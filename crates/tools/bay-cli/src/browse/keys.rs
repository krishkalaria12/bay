//! Key presses for `bay browse press`: names such as `Enter` and `a`, and chords such as `Meta+Shift+ArrowLeft`, as the
//! events a US keyboard sends. A page reads `code` and the key code, and Blink acts on the key code, so a bare name
//! presses nothing.

use serde_json::{Value, json};

use super::cdp::BrowseError;

/// Name, `code`, Windows key code, typed text.
const NAMED_KEYS: &[(&str, &str, u32, &str)] = &[
    ("Enter", "Enter", 13, "\r"),
    ("Tab", "Tab", 9, ""),
    ("Escape", "Escape", 27, ""),
    ("Backspace", "Backspace", 8, ""),
    ("Delete", "Delete", 46, ""),
    ("Insert", "Insert", 45, ""),
    ("ArrowLeft", "ArrowLeft", 37, ""),
    ("ArrowUp", "ArrowUp", 38, ""),
    ("ArrowRight", "ArrowRight", 39, ""),
    ("ArrowDown", "ArrowDown", 40, ""),
    ("Home", "Home", 36, ""),
    ("End", "End", 35, ""),
    ("PageUp", "PageUp", 33, ""),
    ("PageDown", "PageDown", 34, ""),
    ("Shift", "ShiftLeft", 16, ""),
    ("Control", "ControlLeft", 17, ""),
    ("Alt", "AltLeft", 18, ""),
    ("Meta", "MetaLeft", 91, ""),
];

/// Other names people use for the keys above.
const ALIASES: &[(&str, &str)] = &[
    ("Return", "Enter"),
    ("Esc", "Escape"),
    ("Del", "Delete"),
    ("Left", "ArrowLeft"),
    ("Up", "ArrowUp"),
    ("Right", "ArrowRight"),
    ("Down", "ArrowDown"),
    ("Ctrl", "Control"),
    ("Option", "Alt"),
    ("Cmd", "Meta"),
    ("Command", "Meta"),
];

/// Unshifted and shifted character, `code`, Windows key code.
const PUNCTUATION: &[(char, char, &str, u32)] = &[
    ('`', '~', "Backquote", 192),
    ('-', '_', "Minus", 189),
    ('=', '+', "Equal", 187),
    ('[', '{', "BracketLeft", 219),
    (']', '}', "BracketRight", 221),
    ('\\', '|', "Backslash", 220),
    (';', ':', "Semicolon", 186),
    ('\'', '"', "Quote", 222),
    (',', '<', "Comma", 188),
    ('.', '>', "Period", 190),
    ('/', '?', "Slash", 191),
];

const SHIFTED_DIGITS: &str = ")!@#$%^&*(";

const ALT: u32 = 1;
const CONTROL: u32 = 2;
const META: u32 = 4;
const SHIFT: u32 = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    name: String,
    code: String,
    key_code: u32,
    text: String,
}

impl Key {
    /// One key, under the name or character given.
    pub fn parse(raw: &str) -> Result<Self, BrowseError> {
        let name = ALIASES
            .iter()
            .find(|(alias, _)| alias.eq_ignore_ascii_case(raw))
            .map_or(raw, |(_, name)| name);
        if let Some((name, code, key_code, text)) = NAMED_KEYS
            .iter()
            .find(|(known, ..)| known.eq_ignore_ascii_case(name))
        {
            return Ok(Self::new(name, code, *key_code, text));
        }
        if name.eq_ignore_ascii_case("Space") {
            return Ok(Self::new(" ", "Space", 32, " "));
        }
        if let Some(number) = function_key(name) {
            return Ok(Self::new(
                &format!("F{number}"),
                &format!("F{number}"),
                111 + number,
                "",
            ));
        }
        let mut characters = name.chars();
        match (characters.next(), characters.next()) {
            (Some(character), None) => Ok(Self::character(character)),
            _ => Err(BrowseError::bad_request(format!(
                "Unknown key '{raw}'. Use a name such as Enter, Tab, Escape or ArrowDown, one character, or a chord such as Meta+a."
            ))),
        }
    }

    fn new(name: &str, code: &str, key_code: u32, text: &str) -> Self {
        Self {
            name: name.to_owned(),
            code: code.to_owned(),
            key_code,
            text: text.to_owned(),
        }
    }

    fn character(character: char) -> Self {
        let (code, key_code) = if character.is_ascii_alphabetic() {
            let letter = character.to_ascii_uppercase();
            (format!("Key{letter}"), u32::from(letter))
        } else if let Some(digit) = character
            .to_digit(10)
            .or_else(|| SHIFTED_DIGITS.find(character).map(|index| index as u32))
        {
            (format!("Digit{digit}"), u32::from(b'0') + digit)
        } else if character == ' ' {
            ("Space".to_owned(), 32)
        } else if let Some((.., code, key_code)) = PUNCTUATION
            .iter()
            .find(|(plain, shifted, ..)| *plain == character || *shifted == character)
        {
            ((*code).to_owned(), *key_code)
        } else {
            // Not on a US keyboard: the page still gets the character.
            (String::new(), 0)
        };
        let text = character.to_string();
        Self::new(&text, &code, key_code, &text)
    }

    /// The character Shift makes of this key.
    fn shifted(self) -> Self {
        let Some(character) = self
            .text
            .chars()
            .next()
            .filter(|_| self.name.chars().count() == 1)
        else {
            return self;
        };
        let shifted = if character.is_ascii_lowercase() {
            character.to_ascii_uppercase()
        } else if let Some(digit) = character.to_digit(10) {
            SHIFTED_DIGITS
                .chars()
                .nth(digit as usize)
                .unwrap_or(character)
        } else {
            PUNCTUATION
                .iter()
                .find(|(plain, ..)| *plain == character)
                .map_or(character, |(_, shifted, ..)| *shifted)
        };
        Self {
            name: shifted.to_string(),
            text: shifted.to_string(),
            ..self
        }
    }

    fn modifier(&self) -> u32 {
        match self.name.as_str() {
            "Alt" => ALT,
            "Control" => CONTROL,
            "Meta" => META,
            "Shift" => SHIFT,
            _ => 0,
        }
    }

    /// `Input.dispatchKeyEvent` parameters for letting go of the key.
    pub fn up(&self, modifiers: u32) -> Value {
        self.event("keyUp", modifiers)
    }

    /// `Input.dispatchKeyEvent` parameters for pressing the key while `modifiers` are held.
    fn down(&self, modifiers: u32) -> Value {
        let types_text = !self.text.is_empty() && modifiers & (ALT | CONTROL | META) == 0;
        if types_text {
            let mut event = self.event("keyDown", modifiers);
            event["text"] = json!(self.text);
            event["unmodifiedText"] = json!(self.text);
            return event;
        }
        let mut event = self.event("rawKeyDown", modifiers);
        if cfg!(target_os = "macos")
            && let Some(command) = mac_editing_command(&self.name, modifiers)
        {
            event["commands"] = json!([command]);
        }
        event
    }

    fn event(&self, kind: &str, modifiers: u32) -> Value {
        json!({
            "type": kind,
            "key": self.name,
            "code": self.code,
            "windowsVirtualKeyCode": self.key_code,
            "nativeVirtualKeyCode": self.key_code,
            "modifiers": modifiers,
        })
    }
}

/// The keys of a chord, modifiers first, each with the event that presses it.
pub fn parse_chord(raw: &str) -> Result<Vec<(Key, Value)>, BrowseError> {
    // The last `+` of `Control++` is the key itself.
    let (modifiers, key) = match raw.strip_suffix('+') {
        Some(rest) => (rest.strip_suffix('+').unwrap_or(rest), "+"),
        None => raw.rsplit_once('+').unwrap_or(("", raw)),
    };
    let mut presses = Vec::new();
    let mut held = 0;
    for name in modifiers.split('+').filter(|name| !name.is_empty()) {
        let key = Key::parse(name)?;
        if key.modifier() == 0 {
            return Err(BrowseError::bad_request(format!(
                "'{name}' can't be held in '{raw}'; use Shift, Control, Alt or Meta."
            )));
        }
        held |= key.modifier();
        presses.push((key.clone(), key.down(held)));
    }
    let mut key = Key::parse(key)?;
    if held & SHIFT != 0 {
        key = key.shifted();
    }
    let down = key.down(held | key.modifier());
    presses.push((key, down));
    Ok(presses)
}

/// The modifiers that stay down while `keys` are held.
pub fn modifiers_of(keys: &[Key]) -> u32 {
    keys.iter().fold(0, |held, key| held | key.modifier())
}

fn function_key(name: &str) -> Option<u32> {
    name.strip_prefix(['F', 'f'])?
        .parse()
        .ok()
        .filter(|number| (1..=24).contains(number))
}

/// AppKit turns these shortcuts into editing commands before Blink sees the key; a key sent by DevTools skips AppKit.
fn mac_editing_command(name: &str, modifiers: u32) -> Option<String> {
    let selecting = modifiers & SHIFT != 0;
    let command = match (modifiers & !SHIFT, name.to_ascii_lowercase().as_str()) {
        (META, "a") => return Some("selectAll".to_owned()),
        (META, "z") => return Some(if selecting { "redo" } else { "undo" }.to_owned()),
        (META, "backspace") => return Some("deleteToBeginningOfLine".to_owned()),
        (ALT, "backspace") => return Some("deleteWordBackward".to_owned()),
        (ALT, "delete") => return Some("deleteWordForward".to_owned()),
        (META, "arrowleft") => "moveToBeginningOfLine",
        (META, "arrowright") => "moveToEndOfLine",
        (META, "arrowup") => "moveToBeginningOfDocument",
        (META, "arrowdown") => "moveToEndOfDocument",
        (ALT, "arrowleft") => "moveWordLeft",
        (ALT, "arrowright") => "moveWordRight",
        _ => return None,
    };
    Some(if selecting {
        format!("{command}AndModifySelection")
    } else {
        command.to_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn downs(chord: &str) -> Vec<Value> {
        parse_chord(chord)
            .unwrap()
            .into_iter()
            .map(|(_, down)| down)
            .collect()
    }

    #[test]
    fn enter_carries_its_code_and_return_character() {
        let event = &downs("enter")[0];

        assert_eq!(event["type"], "keyDown");
        assert_eq!(event["key"], "Enter");
        assert_eq!(event["windowsVirtualKeyCode"], 13);
        assert_eq!(event["text"], "\r");
    }

    #[test]
    fn characters_type_themselves() {
        for (raw, code, key_code) in [
            ("x", "KeyX", 88),
            ("7", "Digit7", 55),
            ("&", "Digit7", 55),
            ("?", "Slash", 191),
            ("+", "Equal", 187),
        ] {
            let event = &downs(raw)[0];
            assert_eq!(event["code"], code, "{raw}");
            assert_eq!(event["windowsVirtualKeyCode"], key_code, "{raw}");
            assert_eq!(event["text"], raw);
        }
        assert_eq!(downs("é")[0]["text"], "é");
    }

    #[test]
    fn a_chord_holds_its_modifiers_and_types_nothing() {
        let events = downs("Control+Shift+p");

        assert_eq!(events.len(), 3);
        assert_eq!(events[2]["modifiers"], CONTROL | SHIFT);
        assert_eq!(events[2]["key"], "P");
        assert_eq!(events[2].get("text"), None);
        assert_eq!(downs("Shift+a")[1]["text"], "A");
        assert_eq!(downs("Control++")[1]["key"], "+");
    }

    #[test]
    fn mac_shortcuts_name_their_editing_command() {
        let command = |name, modifiers| mac_editing_command(name, modifiers);

        assert_eq!(command("a", META).as_deref(), Some("selectAll"));
        assert_eq!(
            command("ArrowLeft", ALT | SHIFT).as_deref(),
            Some("moveWordLeftAndModifySelection")
        );
        assert_eq!(command("a", CONTROL), None);
    }

    #[test]
    fn names_that_are_no_key_are_refused() {
        assert!(parse_chord("Entr").is_err());
        assert!(parse_chord("a+b").is_err());
        assert!(parse_chord("").is_err());
    }
}
