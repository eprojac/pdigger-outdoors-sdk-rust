//! An incremental parser of server-sent events that follows the HTML standard (SDK-DESIGN.md, 4.1).
//!
//! Fields `event`, `data` (several lines joined with LF) and `id`; `retry` is ignored. Lines that begin with `:` are
//! comments; lines end with CRLF, LF or CR (also when a CRLF is split between two pieces); the input is UTF-8; a byte
//! order mark at the very start is skipped; an event that is not ended by a blank line before the stream closes is
//! dropped.

use crate::error::{OutdoorsError, Result};

/// The longest line, and the most data of one event, a stream may send, in characters. More is a `decode` error that ends
/// the connection.
const MAX_LINE: usize = 64 << 20;

/// One event.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SseEvent {
    /// Its name (`message` when it has none).
    pub(crate) event: String,
    /// Its data lines joined with LF.
    pub(crate) data: String,
    /// The `id` this very event carried, if it did (the standard would keep the last one).
    pub(crate) id: Option<String>,
}

/// Feed it bytes as they arrive; it returns the events each piece completes.
pub(crate) struct SseParser {
    /// How many comment lines came (the unit's sign of life).
    pub(crate) comments: u64,
    limit: usize,
    /// The beginning of a letter that the next piece completes.
    letter: Vec<u8>,
    /// The beginning of a line that a later piece completes.
    rest: String,
    skip_lf: bool,
    start: bool,
    event: String,
    id: Option<String>,
    data: Vec<String>,
    data_size: usize,
}

impl SseParser {
    pub(crate) fn new() -> Self {
        Self::with_limit(MAX_LINE)
    }

    fn with_limit(limit: usize) -> Self {
        Self {
            comments: 0,
            limit,
            letter: Vec::new(),
            rest: String::new(),
            skip_lf: false,
            start: true,
            event: String::new(),
            id: None,
            data: Vec::new(),
            data_size: 0,
        }
    }

    /// Parses a piece; the events it completes.
    pub(crate) fn feed(&mut self, piece: &[u8]) -> Result<Vec<SseEvent>> {
        let text = self.decode(piece);
        let mut text = text.as_str();
        if self.start && !text.is_empty() {
            self.start = false;
            text = text.strip_prefix('\u{feff}').unwrap_or(text);
        }
        let mut events = Vec::new();
        for line in self.lines(text)? {
            self.line(&line, &mut events)?;
        }
        Ok(events)
    }

    /// The text of a piece; what is not UTF-8 reads as U+FFFD, a letter that is not whole yet waits for the next piece.
    fn decode(&mut self, piece: &[u8]) -> String {
        let mut bytes = std::mem::take(&mut self.letter);
        bytes.extend_from_slice(piece);
        let mut text = String::with_capacity(bytes.len());
        let mut left = bytes.as_slice();
        loop {
            match std::str::from_utf8(left) {
                Ok(valid) => {
                    text.push_str(valid);
                    return text;
                }
                Err(error) => {
                    let (valid, after) = left.split_at(error.valid_up_to());
                    text.push_str(&String::from_utf8_lossy(valid));
                    let Some(bad) = error.error_len() else {
                        self.letter = after.to_vec();
                        return text;
                    };
                    text.push('\u{fffd}');
                    left = &after[bad..];
                }
            }
        }
    }

    /// The lines that `text` completes.
    fn lines(&mut self, text: &str) -> Result<Vec<String>> {
        let mut text = text;
        if self.skip_lf && !text.is_empty() {
            self.skip_lf = false;
            text = text.strip_prefix('\n').unwrap_or(text);
        }
        let mut lines = Vec::new();
        while let Some(at) = text.find(['\r', '\n']) {
            let mut line = std::mem::take(&mut self.rest);
            line.push_str(&text[..at]);
            self.check(line.len(), || line.chars().count(), "a line")?;
            lines.push(line);
            let ends_with_cr = text.as_bytes()[at] == b'\r';
            text = &text[at + 1..];
            if ends_with_cr {
                self.skip_lf = text.is_empty(); // this CR may be the first half of a CRLF that the next piece completes
                text = text.strip_prefix('\n').unwrap_or(text);
            }
        }
        self.rest.push_str(text);
        self.check(self.rest.len(), || self.rest.chars().count(), "a line")?;
        Ok(lines)
    }

    /// Characters are counted only when there are that many bytes.
    fn check(&self, bytes: usize, chars: impl Fn() -> usize, what: &str) -> Result<()> {
        if bytes > self.limit && chars() > self.limit {
            let words = format!("{what} of the stream is longer than {} characters", self.limit);
            return Err(OutdoorsError::decode(words));
        }
        Ok(())
    }

    fn line(&mut self, line: &str, events: &mut Vec<SseEvent>) -> Result<()> {
        if line.is_empty() {
            let (event, id) = (std::mem::take(&mut self.event), self.id.take());
            let data = std::mem::take(&mut self.data);
            self.data_size = 0;
            if !data.is_empty() {
                let event = if event.is_empty() { "message".to_owned() } else { event };
                events.push(SseEvent { event, data: data.join("\n"), id });
            }
            return Ok(());
        }
        let (name, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match name {
            "" => self.comments += 1,
            "event" => self.event = value.to_owned(),
            "data" => {
                self.data_size += value.chars().count() + usize::from(!self.data.is_empty());
                self.check(self.data_size, || self.data_size, "an event")?;
                self.data.push(value.to_owned());
            }
            "id" if !value.contains('\0') => self.id = Some(value.to_owned()),
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::fixtures::load;

    fn read(limit: usize, text: &str) -> Result<Vec<String>> {
        Ok(SseParser::with_limit(limit).feed(text.as_bytes())?.into_iter().map(|event| event.data).collect())
    }

    #[test]
    fn vectors() {
        let cases = load("vectors/sse.json");
        for case in cases.as_array().unwrap() {
            let chunks: Vec<&[u8]> =
                case["chunks"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().as_bytes()).collect();
            let whole = chunks.concat();
            let cuts = [1, 2, 3, 5].map(|size| whole.chunks(size).collect::<Vec<_>>());
            for pieces in std::iter::once(chunks).chain(cuts) {
                let mut parser = SseParser::new();
                let events = pieces.iter().flat_map(|piece| parser.feed(piece).unwrap());
                let events: Vec<_> = events.map(|e| json!([e.event, e.data, e.id])).collect();
                assert_eq!((json!(events), json!(parser.comments)), (case["events"].clone(), case["comments"].clone()));
            }
        }
    }

    #[test]
    fn bytes_that_are_no_text() {
        assert_eq!(SseParser::new().feed(b"data: \xff\n\n").unwrap()[0].data, "\u{fffd}");
        assert_eq!(
            SseParser::new().feed(b"data: a\xd0\xd0\xb6\xf0\x9f\n\n").unwrap()[0].data,
            "a\u{fffd}\u{436}\u{fffd}"
        );
    }

    #[test]
    fn limits() {
        assert_eq!(MAX_LINE, 67_108_864);
        let sent = ["data: 12345678901", "data: 12345678901\n", "data:1234\ndata:567890\n"];
        for sent in sent.into_iter().chain(["data:1234\ndata:1234\ndata:1\n"]) {
            let error = read(10, sent).unwrap_err();
            assert_eq!(error.code, crate::ErrorCode::Decode);
            assert!(error.message.ends_with("of the stream is longer than 10 characters"), "{error}");
        }
        assert_eq!(read(10, "data:1234\ndata:56789\n\n").unwrap(), ["1234\n56789"]);
        assert_eq!(read(10, "data:1234\ndata\ndata:5678\n\n").unwrap(), ["1234\n\n5678"]);
        assert_eq!(read(10, "data:1234\ndata:56789\n\ndata:1234\ndata:56789\n\n").unwrap().len(), 2);
        // characters count, not bytes
        assert_eq!(read(10, "data:\u{436}\u{436}\u{436}\u{436}\u{436}\n\n").unwrap()[0].len(), 10);
    }

    /// Whether it comes at once or in pieces, and whatever came before.
    #[test]
    fn a_line_may_be_as_long_as_the_limit() {
        for sent in ["data:123456\n", "id:1\ndata:123456", ":12345678901\n", "event:78901\n"] {
            for size in [1, 2, 3, 7, 99] {
                let mut parser = SseParser::with_limit(10);
                let fits = b"id:1\ndata:12345\n\nid:1\ndata:12345\n\n".chunks(size);
                let events: Vec<SseEvent> = fits.flat_map(|piece| parser.feed(piece).unwrap()).collect();
                assert!(events.len() == 2 && events.iter().all(|e| e.data == "12345" && e.id.as_deref() == Some("1")));
                let error = sent.as_bytes().chunks(size).find_map(|piece| parser.feed(piece).err()).unwrap();
                assert_eq!(error.message, "a line of the stream is longer than 10 characters", "{sent}");
            }
        }
    }

    #[test]
    fn nothing_new() {
        let mut parser = SseParser::new();
        assert_eq!(parser.feed(b"").unwrap(), []);
        assert_eq!(parser.feed(b"data: x\r").unwrap(), []);
        assert_eq!(parser.feed(b"").unwrap(), []);
        assert_eq!(parser.feed(b"\ndata: y\r\n\r\n").unwrap()[0].data, "x\ny");
    }

    #[test]
    fn line_ends_of_several_kinds_in_pieces() {
        let mut parser = SseParser::new();
        let pieces: [&[u8]; 7] = [b"data: a\r", b"\n", b"\n", b"data: b\n", b"\r", b"\n", b"\n"];
        let events = pieces.map(|piece| parser.feed(piece).unwrap().into_iter().map(|e| e.data).collect::<String>());
        assert_eq!(events, ["", "", "a", "", "b", "", ""]);
    }
}
