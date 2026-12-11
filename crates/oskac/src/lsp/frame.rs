// SPDX-License-Identifier: Apache-2.0
//! The framing of LSP 3.17: header lines, a blank line, then exactly
//! `Content-Length` bytes of UTF-8 JSON. The limits are Claude Code's: a
//! header block up to 64 KiB and a body up to 32 MiB. A frame past a limit,
//! or one that is not a frame at all, is an error the server answers once
//! and then stops on, because the stream cannot be read on from there.

use std::io::{BufRead, Read};

/// The most bytes of header lines, blank line included.
pub(crate) const MAX_HEADER_BYTES: usize = 64 * 1024;
/// The most bytes of one body.
pub(crate) const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;

/// Why the next frame cannot be read.
#[derive(Debug)]
pub(crate) enum FrameError {
    /// The headers are not headers, or lack a usable `Content-Length`.
    Malformed(String),
    /// The headers or the body are past a limit.
    TooLarge(String),
    /// The input ended inside a frame, or could not be read.
    Truncated(String),
}

impl FrameError {
    pub(crate) fn message(&self) -> &str {
        match self {
            FrameError::Malformed(m) | FrameError::TooLarge(m) | FrameError::Truncated(m) => m,
        }
    }
}

/// The body of the next frame. `Ok(None)` is the input closed between two
/// frames.
pub(crate) fn read_frame(input: &mut impl BufRead) -> Result<Option<Vec<u8>>, FrameError> {
    let mut used = 0usize;
    let mut length: Option<usize> = None;
    let mut any = false;
    loop {
        let mut line = Vec::new();
        let room = (MAX_HEADER_BYTES - used) as u64 + 1;
        let read = input
            .by_ref()
            .take(room)
            .read_until(b'\n', &mut line)
            .map_err(|e| FrameError::Truncated(format!("cannot read the headers: {e}")))?;
        if read == 0 {
            return if any {
                Err(FrameError::Truncated(
                    "the input ended inside the headers".to_string(),
                ))
            } else {
                Ok(None)
            };
        }
        any = true;
        used += read;
        if used > MAX_HEADER_BYTES {
            return Err(FrameError::TooLarge(format!(
                "the headers are longer than {MAX_HEADER_BYTES} bytes"
            )));
        }
        if line.last() != Some(&b'\n') {
            return Err(FrameError::Truncated(
                "the input ended inside the headers".to_string(),
            ));
        }
        line.pop();
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        if line.is_empty() {
            break;
        }
        let text = std::str::from_utf8(&line)
            .map_err(|_| FrameError::Malformed("a header is not UTF-8".to_string()))?;
        let Some((name, value)) = text.split_once(':') else {
            return Err(FrameError::Malformed(format!(
                "a header line has no colon: {}",
                shown(text)
            )));
        };
        if name.eq_ignore_ascii_case("content-length") {
            if length.is_some() {
                return Err(FrameError::Malformed(
                    "Content-Length is given twice".to_string(),
                ));
            }
            length = Some(parse_length(value.trim())?);
        }
    }
    let Some(length) = length else {
        return Err(FrameError::Malformed(
            "the headers have no Content-Length".to_string(),
        ));
    };
    let mut body = Vec::new();
    input
        .by_ref()
        .take(length as u64)
        .read_to_end(&mut body)
        .map_err(|e| FrameError::Truncated(format!("cannot read the body: {e}")))?;
    if body.len() < length {
        return Err(FrameError::Truncated(
            "the input ended inside the body".to_string(),
        ));
    }
    Ok(Some(body))
}

fn parse_length(value: &str) -> Result<usize, FrameError> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(FrameError::Malformed(format!(
            "Content-Length is not a number: {}",
            shown(value)
        )));
    }
    // More than 15 digits is far past the limit, and cannot overflow.
    let length = if value.len() > 15 {
        usize::MAX
    } else {
        value.parse::<usize>().unwrap_or(usize::MAX)
    };
    if length > MAX_BODY_BYTES {
        return Err(FrameError::TooLarge(format!(
            "the body is longer than {MAX_BODY_BYTES} bytes"
        )));
    }
    Ok(length)
}

/// A header text cut short, so an error never echoes a megabyte.
fn shown(text: &str) -> String {
    text.chars().take(40).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(input: &[u8]) -> Result<Option<Vec<u8>>, FrameError> {
        read_frame(&mut std::io::BufReader::new(input))
    }

    #[test]
    fn reads_a_frame_and_ignores_other_headers() {
        let got = frame(b"Content-Type: x\r\nContent-Length: 2\r\n\r\n{}").ok();
        assert_eq!(got, Some(Some(b"{}".to_vec())));
    }

    #[test]
    fn closed_input_between_frames_is_none() {
        assert!(matches!(frame(b""), Ok(None)));
    }

    #[test]
    fn refuses_what_is_not_a_frame() {
        assert!(frame(b"Content-Length: x\r\n\r\n").is_err());
        assert!(frame(b"Content-Length: 1\r\nContent-Length: 1\r\n\r\n{").is_err());
        assert!(frame(b"nonsense\r\n\r\n").is_err());
        assert!(frame(b"Content-Length: 5\r\n\r\n{}").is_err());
        assert!(frame(b"Content-Type: x\r\n\r\n").is_err());
        assert!(matches!(
            frame(b"Content-Length: 99999999999999999999999\r\n\r\n"),
            Err(FrameError::TooLarge(_))
        ));
    }
}
