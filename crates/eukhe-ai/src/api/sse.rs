//! SSE fields and byte lines shared by the two line-oriented providers.
//! CR and LF never split a UTF-8 code point. Decode each line only once,
//! after its terminator or the end of the body.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Dialect {
    /// A trailing CR ends a line immediately. Keep raw lines for diagnostics.
    Anthropic,
    /// A trailing CR waits for a possible LF in the next chunk.
    OpenAi,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct ServerSentEvent {
    pub(super) event: Option<String>,
    pub(super) data: String,
    pub(super) raw: Vec<String>,
}

impl ServerSentEvent {
    fn record(&mut self, bytes: &[u8], dialect: Dialect) {
        let line = String::from_utf8_lossy(bytes);
        let (field, value) = line.split_once(':').unwrap_or((&line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => self.event = Some(value.to_owned()),
            "data" => {
                // The final newline distinguishes an empty field from no data.
                self.data.reserve(value.len() + 1);
                self.data.push_str(value);
                self.data.push('\n');
            }
            _ => {}
        }
        if dialect == Dialect::Anthropic {
            self.raw.push(line.into_owned());
        }
    }

    fn take(&mut self) -> Option<Self> {
        // An empty event name is falsy. Ignored separators keep earlier raw lines.
        if self.event.as_deref().is_none_or(str::is_empty) && self.data.is_empty() {
            return None;
        }
        self.data.pop();
        Some(std::mem::take(self))
    }
}

pub(super) struct Decoder {
    dialect: Dialect,
    buffer: Vec<u8>,
    /// Start of the unfinished line and the first byte not yet classified.
    start: usize,
    searched: usize,
    event: ServerSentEvent,
}

impl Decoder {
    pub(super) fn new(dialect: Dialect) -> Self {
        Self {
            dialect,
            buffer: Vec::new(),
            start: 0,
            searched: 0,
            event: ServerSentEvent::default(),
        }
    }

    /// Compact only when more bytes are needed, not between events.
    pub(super) fn append(&mut self, chunk: &[u8]) {
        self.buffer.drain(..self.start);
        self.searched -= self.start;
        self.start = 0;
        self.buffer.extend_from_slice(chunk);
    }

    pub(super) fn next(&mut self) -> Option<ServerSentEvent> {
        while let Some(offset) = self.buffer[self.searched..]
            .iter()
            .position(|byte| matches!(byte, b'\r' | b'\n'))
        {
            let end = self.searched + offset;
            let next = match (self.buffer[end], self.buffer.get(end + 1)) {
                (b'\r', Some(b'\n')) => end + 2,
                (b'\r', None) if self.dialect == Dialect::OpenAi => {
                    self.searched = end;
                    return None;
                }
                _ => end + 1,
            };
            let line = &self.buffer[self.start..end];
            self.start = next;
            self.searched = next;
            if line.is_empty() {
                if let Some(event) = self.event.take() {
                    return Some(event);
                }
            } else {
                self.event.record(line, self.dialect);
            }
        }
        self.searched = self.buffer.len();
        None
    }

    /// The last, possibly unterminated line and its pending event.
    pub(super) fn finish(mut self) -> Option<ServerSentEvent> {
        let tail = &self.buffer[self.start..];
        let line = tail.strip_suffix(b"\r").unwrap_or(tail);
        if !line.is_empty() {
            self.event.record(line, self.dialect);
        }
        self.event.take()
    }
}
