//! Incremental parsing of a server-sent event stream.

/// One event, dispatched at the blank line that ends it.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Event {
    /// The event's ID, when it set one: the stream position to resume after.
    pub(crate) id: Option<String>,
    /// The event type; absent for unnamed events.
    pub(crate) event: Option<String>,
    /// The data lines, joined with line breaks; empty for an event that only
    /// sets an ID.
    pub(crate) data: String,
}

/// Turns chunks of a stream into events, whatever the chunk boundaries.
#[derive(Default)]
pub(crate) struct Parser {
    /// Bytes after the last complete line.
    partial: Vec<u8>,
    /// Fields of the event being read.
    current: Event,
    /// Whether the event being read has any field yet.
    started: bool,
}

impl Parser {
    /// Consumes one chunk and returns the events it completes.
    pub(crate) fn push(&mut self, chunk: &[u8]) -> Vec<Event> {
        self.partial.extend_from_slice(chunk);
        let mut events = Vec::new();
        while let Some(end) = self.partial.iter().position(|&byte| byte == b'\n') {
            let mut line: Vec<u8> = self.partial.drain(..=end).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if let Some(event) = self.line(&String::from_utf8_lossy(&line)) {
                events.push(event);
            }
        }
        events
    }

    /// Applies one line, returning the event a blank line completes.
    fn line(&mut self, line: &str) -> Option<Event> {
        if line.is_empty() {
            if !std::mem::take(&mut self.started) {
                return None;
            }
            let mut event = std::mem::take(&mut self.current);
            if event.data.ends_with('\n') {
                event.data.pop();
            }
            return Some(event);
        }
        if line.starts_with(':') {
            return None;
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "id" if !value.contains('\0') => self.current.id = Some(value.to_owned()),
            "event" => self.current.event = Some(value.to_owned()),
            "data" => {
                self.current.data.push_str(value);
                self.current.data.push('\n');
            }
            _ => return None,
        }
        self.started = true;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{Event, Parser};

    fn event(id: Option<&str>, event: Option<&str>, data: &str) -> Event {
        Event {
            id: id.map(str::to_owned),
            event: event.map(str::to_owned),
            data: data.to_owned(),
        }
    }

    #[test]
    fn events_end_at_a_blank_line() {
        let mut parser = Parser::default();

        assert_eq!(
            parser.push(b"id: 7\nevent: commit\ndata: {\"a\":1}\n\n"),
            [event(Some("7"), Some("commit"), "{\"a\":1}")]
        );
    }

    #[test]
    fn chunks_may_split_lines_anywhere() {
        let stream = b"id: 7\r\nevent: commit\r\ndata: one\r\n\r\nid: 8\ndata: two\n\n";
        let mut parser = Parser::default();
        let mut events = Vec::new();
        for chunk in stream.chunks(3) {
            events.extend(parser.push(chunk));
        }

        assert_eq!(
            events,
            [
                event(Some("7"), Some("commit"), "one"),
                event(Some("8"), None, "two")
            ]
        );
    }

    #[test]
    fn comments_and_unknown_fields_make_no_event() {
        let mut parser = Parser::default();

        assert!(parser.push(b": keep-alive\n\nretry: 3000\n\n").is_empty());
    }

    #[test]
    fn an_id_alone_is_an_event_without_data() {
        let mut parser = Parser::default();

        assert_eq!(parser.push(b"id: 12\n\n"), [event(Some("12"), None, "")]);
    }

    #[test]
    fn data_lines_join_with_line_breaks() {
        let mut parser = Parser::default();

        assert_eq!(
            parser.push(b"data: first\ndata:second\ndata\n\n"),
            [event(None, None, "first\nsecond\n")]
        );
    }

    #[test]
    fn an_incomplete_event_waits_for_its_blank_line() {
        let mut parser = Parser::default();

        assert!(parser.push(b"id: 1\ndata: x\n").is_empty());
        assert_eq!(parser.push(b"\n"), [event(Some("1"), None, "x")]);
    }
}
