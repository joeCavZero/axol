//! A light reading of a `.fire` source for error messages: its lines, and
//! which function encloses a position. This is not a parser: it only skips
//! strings and comments and matches braces, which is enough to name the
//! function a frame of a stack trace is in.

/// A line and a column, both counted from 1.
pub type Location = (usize, usize);

/// The body of a function: from its `{` to its `}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FireFunctionSpan {
    pub name: String,
    pub start: Location,
    pub end: Location,
}

pub struct FireSourceFile {
    lines: Vec<String>,
    functions: Vec<FireFunctionSpan>,
}

impl FireSourceFile {
    pub fn new(text: &str) -> Self {
        Self {
            lines: text.lines().map(String::from).collect(),
            functions: function_spans(&scan(text)),
        }
    }

    /// A file whose text is not known, only its functions.
    pub fn without_text(functions: Vec<FireFunctionSpan>) -> Self {
        Self {
            lines: Vec::new(),
            functions,
        }
    }

    pub fn into_functions(self) -> Vec<FireFunctionSpan> {
        self.functions
    }

    /// The line `number` (counted from 1), without its line break.
    pub fn line(&self, number: usize) -> Option<&str> {
        match number.checked_sub(1) {
            Some(index) => self.lines.get(index).map(String::as_str),
            None => None,
        }
    }

    /// The column of the first non-blank character of `line`: where to
    /// point when Fire gives no column (lines indented with tabs).
    pub fn first_column(&self, line: usize) -> usize {
        match self.line(line) {
            Some(text) => match text.chars().position(|ch| !ch.is_whitespace()) {
                Some(index) => index + 1,
                None => 1,
            },
            None => 1,
        }
    }

    /// The name of the innermost function whose body contains the position
    /// (`Type.method` for a method), or `None` at the top level.
    pub fn function_at(&self, line: usize, column: usize) -> Option<&str> {
        let at = (line, column);

        self.functions
            .iter()
            .filter(|span| span.start <= at && at <= span.end)
            .max_by_key(|span| span.start)
            .map(|span| span.name.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Word(String),
    Punct(char),
}

/// The words and punctuation of `text` with their locations, without
/// strings, comments and numbers' insides.
fn scan(text: &str) -> Vec<(Token, Location)> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();

    let mut index = 0;
    let mut line = 1;
    let mut column = 1;

    // Moves past `count` characters, keeping the line and column right.
    let advance = |index: &mut usize, line: &mut usize, column: &mut usize, count: usize| {
        for _ in 0..count {
            match chars.get(*index) {
                Some('\n') => {
                    *line += 1;
                    *column = 1;
                }
                Some(_) => *column += 1,
                None => return,
            }

            *index += 1;
        }
    };

    while let Some(&ch) = chars.get(index) {
        let next = chars.get(index + 1).copied();

        if ch == '/' && next == Some('/') {
            while chars.get(index).is_some_and(|ch| *ch != '\n') {
                advance(&mut index, &mut line, &mut column, 1);
            }
        } else if ch == '/' && next == Some('*') {
            advance(&mut index, &mut line, &mut column, 2);

            while index < chars.len()
                && !(chars[index] == '*' && chars.get(index + 1) == Some(&'/'))
            {
                advance(&mut index, &mut line, &mut column, 1);
            }

            advance(&mut index, &mut line, &mut column, 2);
        } else if ch == '"' || ch == '\'' {
            advance(&mut index, &mut line, &mut column, 1);

            while let Some(&inner) = chars.get(index) {
                if inner == '\\' {
                    advance(&mut index, &mut line, &mut column, 2);
                    continue;
                }

                advance(&mut index, &mut line, &mut column, 1);

                if inner == ch {
                    break;
                }
            }
        } else if ch.is_alphanumeric() || ch == '_' {
            let start = (line, column);
            let mut word = String::new();

            while let Some(&inner) = chars.get(index) {
                if !(inner.is_alphanumeric() || inner == '_') {
                    break;
                }

                word.push(inner);
                advance(&mut index, &mut line, &mut column, 1);
            }

            tokens.push((Token::Word(word), start));
        } else {
            if !ch.is_whitespace() {
                tokens.push((Token::Punct(ch), (line, column)));
            }

            advance(&mut index, &mut line, &mut column, 1);
        }
    }

    tokens
}

enum Open {
    Function(String),
    Type(String),
    Block,
}

/// Finds the bodies of `func` and `oper` declarations and literals.
fn function_spans(tokens: &[(Token, Location)]) -> Vec<FireFunctionSpan> {
    let mut spans = Vec::new();
    let mut open: Vec<(Open, Location)> = Vec::new();
    let mut pending: Option<Open> = None;

    let word = |index: usize| match tokens.get(index) {
        Some((Token::Word(word), _)) => Some(word.as_str()),
        _ => None,
    };

    let punct = |index: usize| match tokens.get(index) {
        Some((Token::Punct(ch), _)) => Some(*ch),
        _ => None,
    };

    let mut index = 0;

    while let Some((token, location)) = tokens.get(index) {
        match token {
            Token::Word(keyword) if keyword == "func" || keyword == "oper" => {
                let (name, parenthesis) = match (word(index + 1), punct(index + 2)) {
                    (Some(name), Some('(')) => (name.to_string(), index + 2),
                    _ if punct(index + 1) == Some('(') => {
                        ("<anonymous function>".to_string(), index + 1)
                    }
                    // `func` as a type (`f is func`).
                    _ => {
                        index += 1;
                        continue;
                    }
                };

                // Skips the parameters, whose `(...)` may hold anything.
                let mut depth = 0;
                index = parenthesis;

                while let Some(ch) = punct(index).or(word(index).map(|_| ' ')) {
                    match ch {
                        '(' => depth += 1,
                        ')' => depth -= 1,
                        _ => {}
                    }

                    index += 1;

                    if depth == 0 {
                        break;
                    }
                }

                pending = Some(Open::Function(name));
                continue;
            }

            Token::Word(keyword) if keyword == "type" => {
                if let Some(name) = word(index + 1) {
                    pending = Some(Open::Type(name.to_string()));
                }
            }

            Token::Punct('{') => {
                let kind = pending.take().unwrap_or(Open::Block);
                open.push((kind, *location));
            }

            Token::Punct('}') => {
                if let Some((Open::Function(name), start)) = open.pop() {
                    let name = match open.last() {
                        Some((Open::Type(type_name), _)) => format!("{type_name}.{name}"),
                        _ => name,
                    };

                    spans.push(FireFunctionSpan {
                        name,
                        start,
                        end: *location,
                    });
                }
            }

            Token::Punct(';') => pending = None,

            _ => {}
        }

        index += 1;
    }

    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = r#"import("io") as io;

// func commented(x) { }
type Point {
    var x: int;

    func __new(x) { return Point:{x = x}; }
}

func main() {
    var s = "func fake() {";
    var f = func(a) {
        return a;
    };
    io:println(s);
}
"#;

    #[test]
    fn names_the_enclosing_function() {
        let file = FireSourceFile::new(SOURCE);

        assert_eq!(file.function_at(1, 1), None);
        assert_eq!(file.function_at(7, 25), Some("Point.__new"));
        assert_eq!(file.function_at(11, 5), Some("main"));
        assert_eq!(file.function_at(13, 9), Some("<anonymous function>"));
        assert_eq!(file.function_at(15, 5), Some("main"));
    }

    #[test]
    fn lines_and_first_columns() {
        let file = FireSourceFile::new("a\n\tb\n");

        assert_eq!(file.line(2), Some("\tb"));
        assert_eq!(file.line(0), None);
        assert_eq!(file.first_column(2), 2);
    }
}
