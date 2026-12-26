//! Between Fire's positions and the editor's.
//!
//! Fire counts lines and columns from 1, in characters, and its lexer drops
//! every `\r` before counting. LSP counts from 0, in UTF-16 units, and ends a
//! line at `\n`, `\r\n` or a lone `\r`.

use fire::lexer::FirePositionedToken;
use fire::prelude::FirePosition;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct AxolLspPosition {
    pub line: usize,
    pub character: usize,
}

/// `end` is not included.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AxolLspRange {
    pub start: AxolLspPosition,
    pub end: AxolLspPosition,
}

/// What to underline in `text` for an error at `position`:
///
/// - a token of known length: the token;
/// - of unknown length (a string that is not closed): the rest of the line;
/// - without a column: the line, without the spaces around it;
/// - no position: the first line, in the same way.
pub fn range_of(text: &str, position: Option<&FirePosition>) -> AxolLspRange {
    let line = position.map_or(1, |position| position.line.max(1));
    let (line_start, line) = fire_line(text, line);

    let (start, end) = match position {
        Some(FirePosition {
            line: 1..,
            column: Some(column),
            length,
            ..
        }) => {
            let first = column.saturating_sub(1);

            let end = match length {
                Some(length) => offset_of(line, first.saturating_add(*length)),
                None => line.len(),
            };

            (offset_of(line, first), end)
        }

        _ => match line.trim() {
            "" => (0, line.len()),

            trimmed => {
                let start = line.len() - line.trim_start().len();
                (start, start + trimmed.len())
            }
        },
    };

    editor_range(text, line_start + start, line_start + end)
}

/// The line `number` of Fire, or the last one, and where it starts.
fn fire_line(text: &str, number: usize) -> (usize, &str) {
    let mut start = 0;
    let mut found = (0, "");

    for line in text.split('\n').take(number) {
        found = (start, line);
        start += line.len() + 1;
    }

    found
}

/// The byte where the character `index` of `line` starts, as Fire counts them.
fn offset_of(line: &str, index: usize) -> usize {
    line.char_indices()
        .filter(|(_, ch)| *ch != '\r')
        .nth(index)
        .map_or(line.len(), |(offset, _)| offset)
}

/// The range between two bytes of `text`, cut where the line of the first one
/// ends.
fn editor_range(text: &str, start: usize, end: usize) -> AxolLspRange {
    let bytes = text.as_bytes();
    let is_break = |index: usize| match bytes[index] {
        b'\n' => true,
        b'\r' => bytes.get(index + 1) != Some(&b'\n'),
        _ => false,
    };

    let mut line = 0;
    let mut line_start = 0;

    for index in 0..start {
        if is_break(index) {
            line += 1;
            line_start = index + 1;
        }
    }

    let line_end = text[line_start..]
        .find(['\r', '\n'])
        .map_or(text.len(), |length| line_start + length);

    let at = |offset: usize| AxolLspPosition {
        line,
        character: text[line_start..offset.min(line_end)]
            .chars()
            .map(char::len_utf16)
            .sum(),
    };

    AxolLspRange {
        start: at(start),
        end: at(end.max(start)),
    }
}

/// Where a token is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxolTokenPlace {
    /// Bytes of the text; `end` is not included.
    pub start: usize,
    pub end: usize,

    pub range: AxolLspRange,
}

/// Goes over a text once, counting as Fire and as the editor do.
struct Cursor<'a> {
    text: &'a str,
    offset: usize,

    /// Of Fire.
    line: usize,
    column: usize,

    editor: AxolLspPosition,
}

impl Cursor<'_> {
    /// Goes over a character. `false` at the end.
    fn step(&mut self) -> bool {
        let rest = &self.text[self.offset..];

        let Some(ch) = rest.chars().next() else {
            return false;
        };

        self.offset += ch.len_utf8();

        match ch {
            '\n' => {
                self.line += 1;
                self.column = 1;
            }

            '\r' => {}
            _ => self.column += 1,
        }

        if ch == '\n' || (ch == '\r' && !rest.starts_with("\r\n")) {
            self.editor.line += 1;
            self.editor.character = 0;
        } else {
            self.editor.character += ch.len_utf16();
        }

        true
    }

    /// Goes to a position of Fire. A `\r` that is there belongs to what ends
    /// before it, and not to what starts after it.
    fn go_to(&mut self, line: usize, column: usize, is_start: bool) {
        while (self.line, self.column) < (line, column)
            || (is_start && self.text[self.offset..].starts_with('\r'))
        {
            if !self.step() {
                return;
            }
        }
    }
}

/// Where each token is, in the same order.
pub fn token_places(text: &str, tokens: &[FirePositionedToken]) -> Vec<AxolTokenPlace> {
    let mut places = Vec::with_capacity(tokens.len());

    let mut cursor = Cursor {
        text,
        offset: 0,
        line: 1,
        column: 1,
        editor: AxolLspPosition {
            line: 0,
            character: 0,
        },
    };

    for (index, token) in tokens.iter().enumerate() {
        let FirePosition {
            line,
            column,
            length,
            ..
        } = token.position;

        let column = column.unwrap_or(1);

        cursor.go_to(line, column, true);

        let start = cursor.offset;
        let editor_start = cursor.editor;

        match length {
            Some(length) => cursor.go_to(line, column.saturating_add(length), false),

            // A string of many lines.
            None => {
                let end = start + string_length(&text[start..]);

                let next = tokens.get(index + 1).map_or((usize::MAX, 0), |next| {
                    (next.position.line, next.position.column.unwrap_or(1))
                });

                while cursor.offset < end && (cursor.line, cursor.column) < next && cursor.step() {}
            }
        }

        places.push(AxolTokenPlace {
            start,
            end: cursor.offset,
            range: AxolLspRange {
                start: editor_start,
                end: cursor.editor,
            },
        });
    }

    places
}

/// The bytes of the string that `text` starts with, quotes included.
fn string_length(text: &str) -> usize {
    closed_string(text).unwrap_or(text.len())
}

/// `string_length`, if the string is closed.
pub fn closed_string(text: &str) -> Option<usize> {
    if let Some(rest) = text.strip_prefix("#\"") {
        return rest.find("\"#").map(|length| length + 4);
    }

    let mut escaped = false;

    for (index, ch) in text.char_indices().skip(1) {
        match ch {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return Some(index + 1),
            _ => {}
        }
    }

    None
}

/// Whether `position` is in `text`: in one of its lines, and not after it.
pub fn is_inside(text: &str, position: AxolLspPosition) -> bool {
    offset_at(text, position).is_some()
}

/// The byte of `text` at `position`, if it is in one of its lines.
pub fn offset_at(text: &str, position: AxolLspPosition) -> Option<usize> {
    let mut rest = text;

    for _ in 0..position.line {
        let end = rest.find(['\r', '\n'])?;

        let width = if rest[end..].starts_with("\r\n") {
            2
        } else {
            1
        };
        rest = &rest[end + width..];
    }

    let line = rest.split(['\r', '\n']).next().unwrap_or_default();
    let mut left = position.character;
    let mut offset = text.len() - rest.len();

    for ch in line.chars() {
        // In the middle of a character of two units, it is before it.
        if left < ch.len_utf16() {
            return Some(offset);
        }

        left -= ch.len_utf16();
        offset += ch.len_utf8();
    }

    (left == 0).then_some(offset)
}

/// The byte where a position of Fire starts.
pub fn start_of(text: &str, position: &FirePosition) -> usize {
    let (start, line) = fire_line(text, position.line);

    start + offset_of(line, position.column.unwrap_or(1).saturating_sub(1))
}

/// The line and column of Fire at a byte of `text`.
pub fn fire_position(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..offset];
    let line_start = before.rfind('\n').map_or(0, |end| end + 1);

    (
        before.matches('\n').count() + 1,
        before[line_start..]
            .chars()
            .filter(|ch| *ch != '\r')
            .count()
            + 1,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (line, start, end)
    fn range(
        text: &str,
        line: usize,
        column: Option<usize>,
        length: Option<usize>,
    ) -> (usize, usize, usize) {
        flat(range_of(
            text,
            Some(&FirePosition::new(0, line, column).with_length(length)),
        ))
    }

    fn flat(range: AxolLspRange) -> (usize, usize, usize) {
        assert_eq!(range.start.line, range.end.line);

        (range.start.line, range.start.character, range.end.character)
    }

    #[test]
    fn counts_utf16_units() {
        let text = "x\n\"é😀\" + nope;";

        assert_eq!(range(text, 2, Some(8), Some(4)), (1, 8, 12));
        assert_eq!(range(text, 2, Some(1), Some(4)), (1, 0, 5));
        assert_eq!(range("\tnope", 1, Some(2), Some(4)), (0, 1, 5));
    }

    #[test]
    fn never_past_the_end_of_the_line() {
        for text in ["ab cd\nx", "ab cd\r\nx", "ab cd\rx"] {
            assert_eq!(range(text, 1, Some(4), Some(99)), (0, 3, 5), "{text:?}");
            assert_eq!(range(text, 1, Some(4), None), (0, 3, 5), "{text:?}");
        }

        assert_eq!(range("ab\r\n", 1, Some(9), Some(1)), (0, 2, 2));
        assert_eq!(range("ab\ncd", 9, Some(1), Some(1)), (1, 0, 1));
        assert_eq!(range("ab", 1, Some(1), Some(usize::MAX)), (0, 0, 2));
    }

    #[test]
    fn a_lone_carriage_return_is_a_line_only_in_the_editor() {
        // For Fire, one line: `ab cd`.
        assert_eq!(range("ab \rcd\nx", 1, Some(4), Some(2)), (1, 0, 2));
        assert_eq!(range("ab \rcd\nx", 2, Some(1), Some(1)), (2, 0, 1));
    }

    #[test]
    fn without_a_column_or_a_position() {
        assert_eq!(range("x\n  é😀 b \r\n", 2, None, None), (1, 2, 7));
        assert_eq!(range("x\n  \ny", 2, None, None), (1, 0, 2));
        assert_eq!(range("  ab ", 0, Some(1), Some(1)), (0, 2, 4));
        assert_eq!(flat(range_of("  ab \nx", None)), (0, 2, 4));
        assert_eq!(flat(range_of("", None)), (0, 0, 0));
    }
    #[test]
    fn places_of_tokens() {
        let text = "é = \"😀\";\r\n\tb \rc = \"x\r\ny\\\"z\" // w\r\n;d";
        let scan = fire::lexer::scan_source(text, 0);

        let found: Vec<_> = token_places(text, &scan.tokens)
            .into_iter()
            .map(|place| {
                let AxolLspRange { start, end } = place.range;

                (
                    &text[place.start..place.end],
                    (start.line, start.character),
                    (end.line, end.character),
                )
            })
            .collect();

        assert_eq!(
            found,
            [
                ("é", (0, 0), (0, 1)),
                ("=", (0, 2), (0, 3)),
                ("\"😀\"", (0, 4), (0, 8)),
                (";", (0, 8), (0, 9)),
                ("b", (1, 1), (1, 2)),
                // After a lone `\r`, which only the editor counts.
                ("c", (2, 0), (2, 1)),
                ("=", (2, 2), (2, 3)),
                ("\"x\r\ny\\\"z\"", (2, 4), (3, 5)),
                (";", (4, 0), (4, 1)),
                ("d", (4, 1), (4, 2)),
            ]
        );
    }

    #[test]
    fn positions_outside_the_text() {
        let text = "é😀\r\nb\rc\n";

        for (line, last) in [(0, 3), (1, 1), (2, 1), (3, 0)] {
            for character in 0..=last {
                assert!(is_inside(text, AxolLspPosition { line, character }));
            }

            let character = last + 1;
            assert!(!is_inside(text, AxolLspPosition { line, character }));
        }

        for line in [4, usize::MAX] {
            assert!(!is_inside(text, AxolLspPosition { line, character: 0 }));
        }
    }
}
