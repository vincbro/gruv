//! `file://` addresses and the paths they stand for.

use std::{
    fmt::Write,
    path::{Path, PathBuf},
};

/// The path a `file://` address names, or `None` for any other address.
pub(super) fn to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // an authority, as in `file://localhost/tmp`, is dropped
    let path = rest.find('/').map(|slash| &rest[slash..])?;
    let mut bytes = Vec::with_capacity(path.len());
    let mut input = path.bytes();
    while let Some(byte) = input.next() {
        if byte == b'%' {
            let high = input.next().and_then(hex)?;
            let low = input.next().and_then(hex)?;
            bytes.push(high * 16 + low);
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes).ok().map(PathBuf::from)
}

fn hex(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    }
}

/// The address of a path.
pub(super) fn from_path(path: &Path) -> String {
    let mut uri = String::from("file://");
    for byte in path.to_string_lossy().bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            write!(uri, "%{byte:02X}").expect("writing to a String cannot fail");
        }
    }
    uri
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_survives_the_trip_through_an_address() {
        for text in [
            "/tmp/a.gruv",
            "/tmp/with space/é.gruv",
            "/tmp/100%/a#b.gruv",
        ] {
            let path = Path::new(text);
            assert_eq!(to_path(&from_path(path)).as_deref(), Some(path), "{text}");
        }
    }

    #[test]
    fn an_address_that_is_not_a_file_has_no_path() {
        assert_eq!(to_path("untitled:Untitled-1"), None);
        assert_eq!(to_path("file:///a%zz"), None, "a bad escape");
        assert_eq!(
            to_path("file://localhost/a/b").as_deref(),
            Some(Path::new("/a/b"))
        );
    }
}
