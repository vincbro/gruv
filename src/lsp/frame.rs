//! Messages as the protocol frames them: a `Content-Length` header, an empty line, then that
//! many bytes of JSON.

use std::{
    io::{BufRead, Write},
    result,
};

use serde_json::Value;

use super::{Error, Result};

/// The most bytes a message may have, so a wrong header cannot ask for all of memory.
const MAX_LENGTH: usize = 64 * 1024 * 1024;

/// The next message, or `None` at the end of the input. A body that is not JSON is
/// `Some(Err(text))`, so the caller can answer it and go on.
pub(super) fn read(input: &mut impl BufRead) -> Result<Option<result::Result<Value, String>>> {
    let mut length = None;
    let mut headers = 0;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let line = line.trim_end();
        if line.is_empty() {
            if headers > 0 {
                break;
            }
            // a stray empty line between messages
            continue;
        }
        headers += 1;
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<usize>().ok();
            if length.is_none() {
                return Err(Error::NoLength);
            }
        }
    }
    let length = length.ok_or(Error::NoLength)?;
    if length > MAX_LENGTH {
        return Err(Error::TooLong(length));
    }
    let mut body = vec![0; length];
    input.read_exact(&mut body)?;
    Ok(Some(
        serde_json::from_slice(&body).map_err(|error| error.to_string()),
    ))
}

/// Writes one message and flushes it.
pub(super) fn write(output: &mut impl Write, message: &Value) -> Result<()> {
    let body = message.to_string();
    write!(output, "Content-Length: {}\r\n\r\n{body}", body.len())?;
    output.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_message_written_is_a_message_read() {
        let mut bytes = Vec::new();
        write(&mut bytes, &json!({"a": "é"})).unwrap();
        write(&mut bytes, &json!({"b": 2})).unwrap();
        let mut input = bytes.as_slice();
        assert_eq!(read(&mut input).unwrap(), Some(Ok(json!({"a": "é"}))));
        assert_eq!(read(&mut input).unwrap(), Some(Ok(json!({"b": 2}))));
        assert_eq!(read(&mut input).unwrap(), None, "the input ended");
    }

    #[test]
    fn the_length_counts_bytes_not_characters() {
        let mut bytes = Vec::new();
        write(&mut bytes, &json!("é")).unwrap();
        assert!(
            String::from_utf8(bytes)
                .unwrap()
                .starts_with("Content-Length: 4\r\n")
        );
    }

    #[test]
    fn a_body_that_is_not_json_is_an_error_to_answer_and_the_next_message_is_read() {
        let mut input: &[u8] = b"Content-Length: 3\r\n\r\nabcContent-Length: 2\r\n\r\n{}";
        assert!(read(&mut input).unwrap().unwrap().is_err());
        assert_eq!(read(&mut input).unwrap(), Some(Ok(json!({}))));
    }

    #[test]
    fn headers_in_any_case_and_other_headers_are_accepted() {
        let mut input: &[u8] =
            b"content-length: 2\r\nContent-Type: application/vscode-jsonrpc\r\n\r\n{}";
        assert_eq!(read(&mut input).unwrap(), Some(Ok(json!({}))));
    }

    #[test]
    fn a_message_without_a_length_is_refused() {
        let mut input: &[u8] = b"Content-Type: x\r\n\r\n{}";
        assert!(matches!(read(&mut input), Err(Error::NoLength)));
    }

    #[test]
    fn a_huge_length_is_refused_before_anything_is_allocated() {
        let mut input: &[u8] = b"Content-Length: 99999999999\r\n\r\n";
        assert!(matches!(read(&mut input), Err(Error::TooLong(_))));
    }
}
