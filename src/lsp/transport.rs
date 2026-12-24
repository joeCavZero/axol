//! How messages travel: a `Content-Length` header, an empty line and then
//! that many bytes of JSON.

use std::io::{self, BufRead, Read, Write};

use super::json::Json;

/// A longer message is taken for a broken header.
const MAX_LENGTH: u64 = 256 * 1024 * 1024;

/// How much of a header line is read at once.
const MAX_HEADER: u64 = 8 * 1024;

const LENGTH_HEADER: &str = "content-length:";

/// The bytes of the next message, or `None` when there are no more. What does
/// not look like a header is skipped, up to the next message.
pub fn read_message(input: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut length = None;

    loop {
        let mut line = Vec::new();

        match input.take(MAX_HEADER).read_until(b'\n', &mut line) {
            Ok(0) => return Ok(None),
            Ok(_) => {}
            Err(e) => return Err(e),
        }

        let line = String::from_utf8_lossy(&line).to_ascii_lowercase();
        let line = line.trim();

        // Not only at the start: a message with a broken header has no line
        // break between its end and the next header.
        if let Some(index) = line.rfind(LENGTH_HEADER) {
            length = line[index + LENGTH_HEADER.len()..]
                .trim()
                .parse::<u64>()
                .ok()
                .filter(|length| *length <= MAX_LENGTH);
        }

        if let (true, Some(length)) = (line.is_empty(), length) {
            let mut body = Vec::new();

            return match input.take(length).read_to_end(&mut body) {
                Ok(read) if read as u64 == length => Ok(Some(body)),
                Ok(_) => Ok(None),
                Err(e) => Err(e),
            };
        }
    }
}

pub fn write_message(output: &mut impl Write, message: &Json) -> io::Result<()> {
    let body = message.to_string();

    match write!(output, "Content-Length: {}\r\n\r\n{body}", body.len()) {
        Ok(()) => output.flush(),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_all(mut input: &[u8]) -> Vec<String> {
        let mut found = Vec::new();

        while let Some(body) = read_message(&mut input).unwrap() {
            found.push(String::from_utf8(body).unwrap());
        }

        found
    }

    #[test]
    fn messages_in_a_row() {
        let mut bytes = Vec::new();

        write_message(&mut bytes, &Json::string("é")).unwrap();
        write_message(&mut bytes, &Json::Null).unwrap();
        bytes.extend(b"content-type: x\r\ncontent-length:2\r\n\r\n{}");

        assert_eq!(read_all(&bytes), ["\"é\"", "null", "{}"]);
    }

    #[test]
    fn broken_headers_are_skipped() {
        for broken in [
            "nope\r\n\r\n",
            "Content-Length: x\r\n\r\n{}",
            "Content-Length: -1\r\n\r\n{}",
            "Content-Length: 99999999999\r\n\r\n{}",
            "Content-Length: 99999999999999999999999\r\n\r\n{}",
        ] {
            let text = format!("{broken}Content-Length: 1\r\n\r\n1");

            assert_eq!(read_all(text.as_bytes()), ["1"], "{broken}");
        }
    }

    #[test]
    fn a_message_cut_short_is_the_end() {
        assert!(read_all(b"Content-Length: 5\r\n\r\n{}").is_empty());
        assert!(read_all(b"Content-Length: 5").is_empty());
    }
}
