//! The JSON the protocol needs: a value, its parser and its text.

use std::fmt;

/// How many arrays and objects may be open at once. The parser is recursive,
/// and no LSP message comes near this.
const MAX_DEPTH: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Json {
    Null,
    Bool(bool),

    /// As it was written: ids and versions are only sent back.
    Number(String),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    pub fn string(text: impl Into<String>) -> Self {
        Self::String(text.into())
    }

    pub fn number(value: impl Into<i64>) -> Self {
        Self::Number(value.into().to_string())
    }

    pub fn object<const N: usize>(fields: [(&str, Json); N]) -> Self {
        Self::Object(
            fields
                .into_iter()
                .map(|(name, value)| (name.to_string(), value))
                .collect(),
        )
    }

    /// The field `name`, if this is an object that has it.
    pub fn get(&self, name: &str) -> Option<&Json> {
        match self {
            Self::Object(fields) => fields
                .iter()
                .find(|(known, _)| known == name)
                .map(|(_, value)| value),

            _ => None,
        }
    }

    /// `get`, through several objects.
    pub fn at(&self, names: &[&str]) -> Option<&Json> {
        let mut value = self;

        for name in names {
            value = value.get(name)?;
        }

        Some(value)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Json]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn parse(text: &str) -> Result<Json, String> {
        let mut parser = Parser { text, index: 0 };

        let value = match parser.value(0) {
            Ok(value) => value,
            Err(e) => return Err(e),
        };

        parser.skip_spaces();

        match parser.peek() {
            None => Ok(value),
            Some(_) => Err(parser.unexpected()),
        }
    }
}

impl fmt::Display for Json {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Null => f.write_str("null"),
            Self::Bool(value) => write!(f, "{value}"),
            Self::Number(text) => f.write_str(text),
            Self::String(text) => write_string(f, text),

            Self::Array(items) => {
                f.write_str("[")?;

                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        f.write_str(",")?;
                    }

                    write!(f, "{item}")?;
                }

                f.write_str("]")
            }

            Self::Object(fields) => {
                f.write_str("{")?;

                for (index, (name, value)) in fields.iter().enumerate() {
                    if index > 0 {
                        f.write_str(",")?;
                    }

                    write_string(f, name)?;
                    write!(f, ":{value}")?;
                }

                f.write_str("}")
            }
        }
    }
}

fn write_string(f: &mut fmt::Formatter<'_>, text: &str) -> fmt::Result {
    f.write_str("\"")?;

    for ch in text.chars() {
        match ch {
            '"' => f.write_str("\\\"")?,
            '\\' => f.write_str("\\\\")?,
            '\n' => f.write_str("\\n")?,
            '\r' => f.write_str("\\r")?,
            '\t' => f.write_str("\\t")?,
            ch if (ch as u32) < 0x20 => write!(f, "\\u{:04x}", ch as u32)?,
            ch => write!(f, "{ch}")?,
        }
    }

    f.write_str("\"")
}

struct Parser<'a> {
    text: &'a str,

    /// In bytes, always at the start of a character.
    index: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.index).copied()
    }

    /// Moves past `byte`, if it is next.
    fn take(&mut self, byte: u8) -> bool {
        let found = self.peek() == Some(byte);

        if found {
            self.index += 1;
        }

        found
    }

    fn skip_spaces(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.index += 1;
        }
    }

    fn unexpected(&self) -> String {
        match self.text[self.index..].chars().next() {
            Some(ch) => format!("unexpected {ch:?} at byte {}", self.index),
            None => "unexpected end".to_string(),
        }
    }

    /// The next value, inside `depth` arrays and objects.
    fn value(&mut self, depth: usize) -> Result<Json, String> {
        if depth > MAX_DEPTH {
            return Err(format!("more than {MAX_DEPTH} levels"));
        }

        self.skip_spaces();

        match self.peek() {
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => self.string().map(Json::String),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => self.word(),
        }
    }

    fn word(&mut self) -> Result<Json, String> {
        for (word, value) in [
            ("null", Json::Null),
            ("true", Json::Bool(true)),
            ("false", Json::Bool(false)),
        ] {
            if self.text[self.index..].starts_with(word) {
                self.index += word.len();
                return Ok(value);
            }
        }

        Err(self.unexpected())
    }

    fn array(&mut self, depth: usize) -> Result<Json, String> {
        let mut items = Vec::new();

        self.index += 1;
        self.skip_spaces();

        if self.take(b']') {
            return Ok(Json::Array(items));
        }

        loop {
            match self.value(depth + 1) {
                Ok(item) => items.push(item),
                Err(e) => return Err(e),
            }

            self.skip_spaces();

            if self.take(b']') {
                return Ok(Json::Array(items));
            }

            if !self.take(b',') {
                return Err(self.unexpected());
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Json, String> {
        let mut fields = Vec::new();

        self.index += 1;
        self.skip_spaces();

        if self.take(b'}') {
            return Ok(Json::Object(fields));
        }

        loop {
            self.skip_spaces();

            if self.peek() != Some(b'"') {
                return Err(self.unexpected());
            }

            let name = match self.string() {
                Ok(name) => name,
                Err(e) => return Err(e),
            };

            self.skip_spaces();

            if !self.take(b':') {
                return Err(self.unexpected());
            }

            match self.value(depth + 1) {
                Ok(value) => fields.push((name, value)),
                Err(e) => return Err(e),
            }

            self.skip_spaces();

            if self.take(b'}') {
                return Ok(Json::Object(fields));
            }

            if !self.take(b',') {
                return Err(self.unexpected());
            }
        }
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.index;

        self.take(b'-');

        let valid = (self.take(b'0') || self.digits())
            && (!self.take(b'.') || self.digits())
            && (!(self.take(b'e') || self.take(b'E')) || {
                let _ = self.take(b'+') || self.take(b'-');
                self.digits()
            });

        if valid {
            Ok(Json::Number(self.text[start..self.index].to_string()))
        } else {
            Err(self.unexpected())
        }
    }

    /// Moves past the digits that are next; whether there was one.
    fn digits(&mut self) -> bool {
        let start = self.index;

        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.index += 1;
        }

        self.index > start
    }

    /// The string whose opening quote is next.
    fn string(&mut self) -> Result<String, String> {
        let mut out = String::new();

        self.index += 1;

        loop {
            // The bytes looked for are never part of another character.
            let rest = &self.text[self.index..];
            let plain = rest
                .bytes()
                .position(|byte| byte == b'"' || byte == b'\\' || byte < 0x20)
                .unwrap_or(rest.len());

            out.push_str(&rest[..plain]);
            self.index += plain;

            if self.take(b'"') {
                return Ok(out);
            }

            if !self.take(b'\\') {
                return Err(self.unexpected());
            }

            match self.escape() {
                Ok(ch) => out.push(ch),
                Err(e) => return Err(e),
            }
        }
    }

    /// The character an escape stands for, after its `\`.
    fn escape(&mut self) -> Result<char, String> {
        let ch = match self.peek() {
            Some(byte @ (b'"' | b'\\' | b'/')) => byte as char,
            Some(b'b') => '\u{8}',
            Some(b'f') => '\u{c}',
            Some(b'n') => '\n',
            Some(b'r') => '\r',
            Some(b't') => '\t',

            Some(b'u') => {
                self.index += 1;
                return self.unicode_escape();
            }

            _ => return Err(self.unexpected()),
        };

        self.index += 1;

        Ok(ch)
    }

    /// `\u00e9`, or the two escapes of a character outside the basic plane:
    /// `\ud83d\ude00`. Half of such a pair stands for no character: it
    /// becomes U+FFFD, which is one UTF-16 unit too.
    fn unicode_escape(&mut self) -> Result<char, String> {
        let first = match self.hex() {
            Some(unit) => unit,
            None => return Err(self.unexpected()),
        };

        if (0xD800..0xDC00).contains(&first) && self.text[self.index..].starts_with("\\u") {
            let after_first = self.index;

            self.index += 2;

            if let Some(second @ 0xDC00..0xE000) = self.hex() {
                let code = 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);

                return Ok(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER));
            }

            // Not its other half: read again, on its own.
            self.index = after_first;
        }

        Ok(char::from_u32(first).unwrap_or(char::REPLACEMENT_CHARACTER))
    }

    /// Four hexadecimal digits.
    fn hex(&mut self) -> Option<u32> {
        let digits = self.text.get(self.index..self.index + 4)?;

        if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }

        self.index += 4;

        u32::from_str_radix(digits, 16).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_it_writes() {
        for text in [
            "null",
            "[true,false,null]",
            "[0,-1,2.5,1e9,1E-2,-0.5e+3]",
            "{\"a\":{\"b\":[]},\"c\":{}}",
            "\"a\\\"\\\\\\n\\r\\t\\u0001é😀\"",
        ] {
            assert_eq!(Json::parse(text).unwrap().to_string(), text);
        }

        assert_eq!(
            Json::parse(" { \"a\" : [ 1 , 2 ] }\r\n")
                .unwrap()
                .to_string(),
            "{\"a\":[1,2]}"
        );
    }

    #[test]
    fn escapes() {
        for (text, expected) in [
            (r#""\u00e9\u00E9""#, "éé"),
            (r#""\uD83D\uDE00!""#, "😀!"),
            (r#""\b\f\/""#, "\u{8}\u{c}/"),
            // Halves of a pair.
            (r#""\uD83D""#, "\u{fffd}"),
            (r#""\uD83Dx""#, "\u{fffd}x"),
            (r#""\uDE00\uD83D""#, "\u{fffd}\u{fffd}"),
            (r#""\uD83D\u0041""#, "\u{fffd}A"),
            (r#""\uD83D\uD83D\uDE00""#, "\u{fffd}😀"),
        ] {
            assert_eq!(Json::parse(text), Ok(Json::string(expected)), "{text}");
        }
    }

    #[test]
    fn rejects_what_is_not_json() {
        for text in [
            "",
            "{",
            "[1,]",
            "[1 2]",
            "{\"a\"}",
            "{a:1}",
            "{\"a\":1,}",
            "1 2",
            "01",
            "1.",
            "-",
            "+1",
            "nul",
            "\"a",
            "\"\n\"",
            r#""\x""#,
            r#""\u12""#,
            r#""\u+123""#,
            "\"\\u12é\"",
            "é",
        ] {
            assert!(Json::parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn depth_has_a_limit() {
        let nested = |depth: usize| format!("{}{}", "[".repeat(depth), "]".repeat(depth));

        assert!(Json::parse(&nested(MAX_DEPTH)).is_ok());
        assert!(Json::parse(&nested(MAX_DEPTH + 2)).is_err());
        assert!(Json::parse(&"[".repeat(1_000_000)).is_err());
        assert!(Json::parse(&"{\"a\":".repeat(1_000_000)).is_err());
    }
}
