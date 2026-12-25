//! Changes one dependency in the text of an `axol.toml`, keeping comments,
//! spacing and line endings.

use std::fs;
use std::path::Path;

use crate::libraries::store::unique_name;
use crate::project::{AxolDependency, parse_manifest, strip_comment};

/// The text with `dependency` after the last one. The text must be a valid
/// manifest without a dependency of that name.
pub fn add_dependency(text: &str, dependency: &AxolDependency) -> Result<String, String> {
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let new_line = format!("{}{end}", dependency.to_line());

    let mut out = String::new();
    let mut position = None;

    for line in text.split_inclusive('\n') {
        out.push_str(line);

        let code = strip_comment(line).trim();

        // Dependencies come after the only section line.
        if code.starts_with('[') || (position.is_some() && !code.is_empty()) {
            if !out.ends_with('\n') {
                out.push_str(end);
            }

            position = Some(out.len());
        }
    }

    match position {
        Some(position) => out.insert_str(position, &new_line),

        None => {
            if !out.ends_with('\n') {
                out.push_str(end);
            }

            out.push_str(&format!("{end}[dependencies]{end}{new_line}"));
        }
    }

    // Read it back: a path, for example, may have a line break.
    match parse_manifest(&out) {
        Ok(manifest) if manifest.dependencies.last() == Some(dependency) => Ok(out),
        _ => Err(format!(
            "dependency '{}' can't be written in axol.toml",
            dependency.name
        )),
    }
}

/// The text without the line of the dependency `name`; `None` if there is no
/// such line.
pub fn remove_dependency(text: &str, name: &str) -> Option<String> {
    let mut out = String::new();
    let mut in_section = false;
    let mut found = false;

    for line in text.split_inclusive('\n') {
        let code = strip_comment(line).trim();

        if code.starts_with('[') {
            in_section = true;
        } else if in_section
            && code
                .split_once('=')
                .is_some_and(|(key, _)| key.trim() == name)
        {
            found = true;
            continue;
        }

        out.push_str(line);
    }

    found.then_some(out)
}

/// Replaces a file (or creates it) in one step: it always has the old text
/// or the new one.
pub fn write_file(path: &Path, text: &str) -> Result<(), String> {
    // Through a symbolic link, the file it leads to.
    let path = crate::project::canonicalize(path).unwrap_or(path.to_path_buf());
    let temporary = path.with_file_name(format!(".axol-{}.tmp", unique_name()));

    let written = fs::write(&temporary, text)
        .and_then(|()| match fs::metadata(&path) {
            Ok(metadata) => fs::set_permissions(&temporary, metadata.permissions()),
            Err(_) => Ok(()),
        })
        .and_then(|()| fs::rename(&temporary, &path));

    match written {
        Ok(()) => Ok(()),

        Err(e) => {
            let _ = fs::remove_file(&temporary);

            Err(format!("failed to write '{}': {e}", path.to_string_lossy()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::AxolDependencySource;

    fn path(name: &str, path: &str) -> AxolDependency {
        AxolDependency {
            name: name.into(),
            source: AxolDependencySource::Path(path.into()),
        }
    }

    const HEAD: &str = "# mine\nname = \"a\"  # x\nversion = \"1\"\n";

    #[test]
    fn adds_a_dependency() {
        let line = "b = { path = \"../b\" }\n";

        let cases = [
            // (before, after the head, after the new line)
            ("", "\n[dependencies]\n", ""),
            ("[dependencies]", "[dependencies]\n", ""),
            (
                "[dependencies] # libs\n# none yet\n",
                "[dependencies] # libs\n",
                "# none yet\n",
            ),
            (
                "[dependencies]\n\na = { path = \"x\" } # a\n\n# end\n",
                "[dependencies]\n\na = { path = \"x\" } # a\n",
                "\n# end\n",
            ),
            (
                "[dependencies]\na = { path = \"x\" }",
                "[dependencies]\na = { path = \"x\" }\n",
                "",
            ),
        ];

        for (text, before, after) in cases {
            assert_eq!(
                add_dependency(&format!("{HEAD}{text}"), &path("b", "../b")),
                Ok(format!("{HEAD}{before}{line}{after}"))
            );
        }

        let windows = HEAD.replace('\n', "\r\n");
        assert_eq!(
            add_dependency(&windows, &path("b", "../b")),
            Ok(format!(
                "{windows}\r\n[dependencies]\r\nb = {{ path = \"../b\" }}\r\n"
            ))
        );

        assert!(add_dependency(HEAD, &path("b", "a \"b\" \\ #c")).is_ok());
        assert!(add_dependency(HEAD, &path("b", "a\nb")).is_err());
    }

    #[test]
    fn removes_a_dependency() {
        let text = format!(
            "{HEAD}\n[dependencies]\n# first\na = {{ path = \"x\" }} # a\n\nab = {{ path = \"y\" }}\n# end"
        );

        assert_eq!(
            remove_dependency(&text, "a"),
            Some(format!(
                "{HEAD}\n[dependencies]\n# first\n\nab = {{ path = \"y\" }}\n# end"
            ))
        );
        assert_eq!(remove_dependency(&text, "b"), None);
        assert_eq!(remove_dependency(&text, "name"), None);
    }
}
