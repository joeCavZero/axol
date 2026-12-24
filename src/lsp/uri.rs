//! The file a URI of the editor names. The other way is never needed: what
//! goes back to the editor is the URI it sent.

use std::path::PathBuf;

/// The path of a `file:` URI; `None` for any other, such as the `untitled:`
/// of a file that was never saved.
pub fn file_path(uri: &str) -> Option<PathBuf> {
    decode_file(uri, cfg!(windows)).map(path_from_bytes)
}

fn decode_file(uri: &str, windows: bool) -> Option<Vec<u8>> {
    let (scheme, rest) = uri.split_once(':')?;

    if !scheme.eq_ignore_ascii_case("file") {
        return None;
    }

    // `file://host/path`, almost always without a host, or `file:/path`.
    let (host, path) = match rest.strip_prefix("//") {
        Some(rest) => rest.split_at(rest.find('/')?),
        None => ("", rest),
    };

    let path = decode(path);
    let local = host.is_empty() || host.eq_ignore_ascii_case("localhost");

    if !path.starts_with(b"/") {
        return None;
    }

    if !windows {
        return local.then_some(path);
    }

    if !local {
        return Some([b"//", host.as_bytes(), &path].concat());
    }

    // `/c:/a` is `c:/a`.
    match path.as_slice() {
        [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => Some(path[1..].to_vec()),
        _ => Some(path),
    }
}

/// `text` with each `%C3` as its byte. A `%` that starts no escape is kept.
fn decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;

    let digit = |index: usize| {
        bytes
            .get(index)
            .and_then(|byte| (*byte as char).to_digit(16))
    };

    while let Some(&byte) = bytes.get(index) {
        match (byte, digit(index + 1), digit(index + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                index += 3;
            }

            _ => {
                out.push(byte);
                index += 1;
            }
        }
    }

    out
}

/// On Unix a path is any bytes, not only UTF-8.
#[cfg(unix)]
fn path_from_bytes(bytes: Vec<u8>) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;

    PathBuf::from(std::ffi::OsString::from_vec(bytes))
}

#[cfg(not(unix))]
fn path_from_bytes(bytes: Vec<u8>) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decoded(uri: &str, windows: bool) -> Option<String> {
        decode_file(uri, windows).map(|bytes| String::from_utf8(bytes).unwrap())
    }

    #[test]
    fn unix_paths() {
        for (uri, expected) in [
            ("file:///home/a.fire", Some("/home/a.fire")),
            (
                "file:///a%20b/caf%C3%A9%c3%a9.fire",
                Some("/a b/caféé.fire"),
            ),
            ("file:///a b/é.fire", Some("/a b/é.fire")),
            ("file://localhost/a", Some("/a")),
            ("FILE:/a", Some("/a")),
            ("file:///100%/%zz%2", Some("/100%/%zz%2")),
            ("file:///c%3A/a", Some("/c:/a")),
            ("file://server/a", None),
            ("file:a", None),
            ("untitled:Untitled-1", None),
            ("untitled:/home/a.fire", None),
            ("nope", None),
        ] {
            assert_eq!(decoded(uri, false).as_deref(), expected, "{uri}");
        }
    }

    #[test]
    fn windows_paths() {
        for (uri, expected) in [
            ("file:///c%3A/a%20b/x.fire", "c:/a b/x.fire"),
            ("file:///C:/x.fire", "C:/x.fire"),
            ("file://server/share/x.fire", "//server/share/x.fire"),
        ] {
            assert_eq!(decoded(uri, true).as_deref(), Some(expected), "{uri}");
        }
    }
}
