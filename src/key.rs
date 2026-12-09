//! Reading a key that was typed, in the notation the inspector prints keys in.
//!
//! What is typed never reaches the ship as Hoon. Its shape is read here, text
//! becomes atoms here, and any other atom goes as the bytes of its text for the
//! ship to read as a literal, which parses it and evaluates nothing.

use crate::aura;
use crate::noun::Atom;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Atom(Atom),
    /// The text of a literal such as `~zod` or `1.024`, for the ship to read.
    Literal(String),
    Cell(Box<Key>, Box<Key>),
}

/// What the type of a key says about text typed without its marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hint {
    None,
    /// The key is text (`@t`, `@ta` or `@tas`), so anything unmarked is the text itself.
    Text,
    /// The key is a ship, which may be typed without its `~`.
    Ship,
}

impl Key {
    fn text(text: &str) -> Key {
        Key::Atom(Atom::from_str(text))
    }

    fn null() -> Key {
        Key::Atom(Atom::from_u64(0))
    }

    fn cell(head: Key, tail: Key) -> Key {
        Key::Cell(Box::new(head), Box::new(tail))
    }

    /// Whether the ship has to read part of it.
    pub fn has_literals(&self) -> bool {
        match self {
            Key::Atom(_) => false,
            Key::Literal(_) => true,
            Key::Cell(head, tail) => head.has_literals() || tail.has_literals(),
        }
    }

    /// The key as Hoon made of atoms, cells and calls to `read`, an arm that
    /// takes the text of a literal as an atom.
    pub fn hoon(&self, read: &str) -> String {
        match self {
            Key::Atom(atom) => aura::fmt("ux", atom),
            Key::Literal(text) => format!("({read} {})", aura::fmt("ux", &Atom::from_str(text))),
            Key::Cell(head, tail) => format!("[{} {}]", head.hoon(read), tail.hoon(read)),
        }
    }
}

/// Read `text` as one key.
pub fn read(text: &str, hint: Hint) -> Result<Key, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("there is no key to look up".into());
    }
    if hint == Hint::Text && !marked(text) {
        return Ok(Key::text(text));
    }
    let sigil = hint == Hint::Ship && !text.starts_with('~');
    let text = if sigil { &format!("~{text}") } else { text };
    let mut reader = Reader { text, at: 0 };
    let key = reader.value()?;
    reader.blanks();
    match reader.rest().chars().next() {
        None => Ok(key),
        Some(found) => Err(format!("the key ends before “{found}”")),
    }
}

/// Whether text for a text key is written as the inspector prints one.
fn marked(text: &str) -> bool {
    let quoted = text.len() >= 2 && text.starts_with('\'') && text.ends_with('\'');
    quoted || text.starts_with('%') || text.starts_with("~.")
}

fn symbol(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Hoon writes a number in groups of three, and reads only that.
fn dotted(digits: &str) -> String {
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return "0".into();
    }
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i != 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(digit);
    }
    out
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Reader<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn blanks(&mut self) {
        self.at += self.rest().len() - self.rest().trim_start().len();
    }

    fn take(&mut self, prefix: &str) -> bool {
        let found = self.rest().starts_with(prefix);
        if found {
            self.at += prefix.len();
        }
        found
    }

    /// Up to the next blank or closing bracket.
    fn word(&mut self) -> &'a str {
        let rest = self.rest();
        let end = rest
            .find(|c: char| c.is_whitespace() || c == ']')
            .unwrap_or(rest.len());
        self.at += end;
        &rest[..end]
    }

    /// Text up to the `close` that ends it: one with a blank, a bracket or
    /// nothing after it, since the text itself is printed without escapes.
    fn quoted(&mut self, close: char) -> Result<&'a str, String> {
        let rest = self.rest();
        let end = rest.char_indices().find(|&(i, c)| {
            c == close
                && rest[i + c.len_utf8()..]
                    .chars()
                    .next()
                    .is_none_or(|next| next.is_whitespace() || next == ']')
        });
        let Some((end, _)) = end else {
            return Err(format!("the text opened with {close} is not closed"));
        };
        self.at += end + close.len_utf8();
        Ok(&rest[..end])
    }

    fn value(&mut self) -> Result<Key, String> {
        self.blanks();
        self.face();
        if self.take("~[") {
            let items = self.items()?;
            return Ok(items
                .into_iter()
                .rev()
                .fold(Key::null(), |tail, item| Key::cell(item, tail)));
        }
        if self.take("[") {
            let mut items = self.items()?;
            let Some(last) = items.pop() else {
                return Err("there is nothing between the brackets".into());
            };
            return Ok(items
                .into_iter()
                .rev()
                .fold(last, |tail, item| Key::cell(item, tail)));
        }
        if self.take("'") {
            return self.quoted('\'').map(Key::text);
        }
        if self.take("\"") {
            let text = self.quoted('"')?;
            return Ok(text.bytes().rev().fold(Key::null(), |tail, byte| {
                Key::cell(Key::Atom(Atom::from_u64(byte as u64)), tail)
            }));
        }
        if self.rest().starts_with('/') {
            let word = self.word();
            return Ok(word[1..]
                .split('/')
                .filter(|knot| !knot.is_empty())
                .rev()
                .fold(Key::null(), |tail, knot| Key::cell(Key::text(knot), tail)));
        }
        let word = self.word();
        match word {
            "" => Err(match self.rest().chars().next() {
                Some(found) => format!("there is no key before “{found}”"),
                None => "the key stops short".into(),
            }),
            "~" | "%$" | "%.y" => Ok(Key::null()),
            "%.n" => Ok(Key::Atom(Atom::from_u64(1))),
            _ => Ok(atom(word)),
        }
    }

    /// A name the inspector prints before a value, as in `p=~zod`.
    fn face(&mut self) {
        let rest = self.rest();
        if let Some(end) = rest.find('=') {
            if symbol(&rest[..end]) {
                self.at += end + 1;
            }
        }
    }

    /// Values up to the closing bracket.
    fn items(&mut self) -> Result<Vec<Key>, String> {
        let mut items = Vec::new();
        loop {
            self.blanks();
            if self.take("]") {
                return Ok(items);
            }
            if self.rest().is_empty() {
                return Err("a bracket is not closed".into());
            }
            items.push(self.value()?);
        }
    }
}

fn atom(word: &str) -> Key {
    if let Some(knot) = word.strip_prefix("~.") {
        return Key::text(knot);
    }
    let bare = word.strip_prefix('%').unwrap_or(word);
    if symbol(bare) {
        Key::text(bare)
    } else if bare.bytes().all(|b| b.is_ascii_digit()) {
        Key::Literal(dotted(bare))
    } else {
        Key::Literal(bare.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hoon(text: &str) -> String {
        read(text, Hint::None).unwrap().hoon("rd")
    }

    #[test]
    fn atoms() {
        assert_eq!(hoon("%chat"), "0x7461.6863");
        assert_eq!(hoon("chat"), "0x7461.6863");
        assert_eq!(hoon("~.chat"), "0x7461.6863");
        assert_eq!(hoon("'a b'"), "0x62.2061");
        assert_eq!(hoon("~"), "0x0");
        assert_eq!(hoon("%.n"), "0x1");
        // ~zod, as text for the ship to read.
        assert_eq!(hoon("~zod"), "(rd 0x646f.7a7e)");
        assert_eq!(
            read("1234567", Hint::None),
            Ok(Key::Literal("1.234.567".into()))
        );
        assert_eq!(read("1.234", Hint::None), Ok(Key::Literal("1.234".into())));
        assert_eq!(read("%12", Hint::None), Ok(Key::Literal("12".into())));
        assert_eq!(read("000", Hint::None), Ok(Key::Literal("0".into())));
    }

    #[test]
    fn shapes() {
        assert_eq!(hoon("[p=~zod q=%chat]"), "[(rd 0x646f.7a7e) 0x7461.6863]");
        assert_eq!(hoon("[%a [%b %c] %d]"), "[0x61 [[0x62 0x63] 0x64]]");
        assert_eq!(hoon("/sys/kelvin"), "[0x73.7973 [0x6e69.766c.656b 0x0]]");
        assert_eq!(hoon("/"), "0x0");
        assert_eq!(hoon("~[%a %b]"), "[0x61 [0x62 0x0]]");
        assert_eq!(hoon("[~ %a]"), "[0x0 0x61]");
        assert_eq!(hoon("\"ab\""), "[0x61 [0x62 0x0]]");
        assert_eq!(hoon("['it's' %a]"), "[0x7327.7469 0x61]");
    }

    #[test]
    fn text_keys_need_no_marks() {
        assert_eq!(
            read("Hello there", Hint::Text),
            Ok(Key::text("Hello there"))
        );
        assert_eq!(
            read("'Hello there'", Hint::Text),
            Ok(Key::text("Hello there"))
        );
        assert_eq!(read("%chat", Hint::Text), Ok(Key::text("chat")));
        assert_eq!(read("~zod", Hint::Text), Ok(Key::text("~zod")));
    }

    #[test]
    fn a_ship_needs_no_sigil() {
        assert_eq!(read("zod", Hint::Ship), Ok(Key::Literal("~zod".into())));
        assert_eq!(read("~zod", Hint::Ship), Ok(Key::Literal("~zod".into())));
    }

    #[test]
    fn what_cannot_be_read() {
        for text in ["", "  ", "[", "[%a", "[]", "'open", "%a %b", "[%a]]"] {
            assert!(read(text, Hint::None).is_err(), "{text}");
        }
    }

    #[test]
    fn nothing_typed_becomes_hoon() {
        // Whatever is typed, the Hoon holds only hex atoms, brackets and the arm.
        for text in [
            "|-($)",
            "(add 1 2)",
            ".^(@ %j /)",
            "[a=!! b=~zod]",
            "'\\'' !!",
        ] {
            let Ok(key) = read(text, Hint::None) else {
                continue;
            };
            let hoon = key.hoon("rd");
            assert!(
                hoon.chars()
                    .all(|c| c.is_ascii_hexdigit() || " []().xrd".contains(c)),
                "{text} became {hoon}"
            );
        }
    }
}
