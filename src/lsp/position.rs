//! From Fire's positions to the editor's.
//!
//! Fire counts lines and columns from 1, in characters, and its lexer drops
//! every `\r` before counting. LSP counts from 0, in UTF-16 units, and ends a
//! line at `\n`, `\r\n` or a lone `\r`.

use fire::prelude::FirePosition;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxolLspPosition {
    pub line: usize,
    pub character: usize,
}

/// Part of one line; `end` is not included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
}
