//! Reasoning a model leaked into its visible text: a server that does not
//! split reasoning into its own field streams the chat template's reasoning
//! section (`<think>...</think>`, ...) as `delta.content`. The scanner
//! splits that content into visible text and reasoning, live (the Gemini
//! ` ```thinking ` fence is not recognized).

/// One piece of scanned content, in stream order.
pub(crate) enum Scanned {
    /// Visible text.
    Text(String),
    /// Reasoning inside a reasoning section.
    Thinking(String),
    /// A bare `</think>`: the chat template prefilled the opener, so the
    /// text before it was reasoning (when it is all the reply so far).
    ImpliedClose,
}

/// A reasoning section's delimiters.
struct Tag {
    open: &'static str,
    close: &'static str,
}

/// Every in-band reasoning section, in the order the scanner tries them.
static TAGS: [Tag; 6] = [
    // deepseek, glm, hermes, kimi, qwen3.
    Tag {
        open: "<think>",
        close: IMPLIED_CLOSE,
    },
    // anthropic, minimax, xml.
    Tag {
        open: "<thinking>",
        close: "</thinking>",
    },
    Tag {
        open: "<scratchpad>",
        close: "</scratchpad>",
    },
    // The gemma reasoning channel.
    Tag {
        open: "<|channel>thought\n",
        close: "<channel|>",
    },
    // The harmony analysis channel, rendered and as a bare leak.
    Tag {
        open: "<|start|>assistant<|channel|>analysis<|message|>",
        close: "<|end|>",
    },
    Tag {
        open: "<|channel|>analysis<|message|>",
        close: "<|end|>",
    },
];

/// The close of the section whose opener chat templates prefill
/// (DeepSeek-R1, Qwen3-Thinking): the model streams only this.
const IMPLIED_CLOSE: &str = "</think>";

/// The transition after a visible prefix, including code.
enum Hit {
    Open(&'static Tag),
    ImpliedClose,
    /// A Markdown code span or fence opener: a run of this many backticks.
    Code(usize),
    /// Finish this delta, retaining the incomplete suffix.
    Hold,
    /// A code span or fence closed.
    Resume,
}

/// Splits streamed content into visible text and leaked reasoning. A
/// reasoning tag inside a Markdown code span or fenced block stays text.
pub(crate) struct LeakedThinkingScanner {
    buffer: String,
    mode: Mode,
    /// Leading spaces of the current output line; `None` once the line has
    /// another character. A fence may open the stream or sit at most three
    /// spaces in.
    line_indent: Option<usize>,
}

#[derive(Clone, Copy)]
enum Mode {
    Visible,
    Thinking(&'static str),
    Span(usize),
    Fence(usize),
}

impl LeakedThinkingScanner {
    pub(crate) const fn new() -> Self {
        Self {
            buffer: String::new(),
            mode: Mode::Visible,
            line_indent: Some(0),
        }
    }

    /// Scan the next content delta. Borrow it unless it continues a held
    /// delimiter, backtick run or fence line.
    pub(crate) fn feed(&mut self, text: &str) -> Vec<Scanned> {
        if self.buffer.is_empty() {
            let (out, tail) = self.consume(text, /*at_end*/ false);
            self.buffer.push_str(tail);
            return out;
        }
        self.buffer.push_str(text);
        // Only a newline can complete a fence line. In other modes the
        // only unbounded hold is a run of backticks. Inspect just the
        // new bytes while either is still growing.
        if matches!(self.mode, Mode::Fence(_)) && !text.contains('\n') {
            return Vec::new();
        }
        if self.buffer.starts_with('`') && text.bytes().all(|byte| byte == b'`') {
            return Vec::new();
        }
        let joined = std::mem::take(&mut self.buffer);
        let (out, tail) = self.consume(&joined, /*at_end*/ false);
        // An incomplete fence line or backtick run can grow without bound.
        // Reuse it until it advances, then keep just the unfinished suffix.
        if tail.len() == joined.len() {
            self.buffer = joined;
        } else {
            self.buffer.push_str(tail);
        }
        out
    }

    /// The stream ended: release what was held back. An unterminated
    /// reasoning section is reasoning.
    pub(crate) fn flush(&mut self) -> Vec<Scanned> {
        let held = std::mem::take(&mut self.buffer);
        let (out, _) = self.consume(&held, /*at_end*/ true);
        if matches!(self.mode, Mode::Thinking(_)) {
            self.mode = Mode::Visible;
        }
        out
    }

    /// Advance over the borrowed suffix, never copying the remainder at a
    /// delimiter. Only the unfinished tail survives this delta.
    fn consume<'a>(&mut self, mut input: &'a str, at_end: bool) -> (Vec<Scanned>, &'a str) {
        let mut out = Vec::new();
        while !input.is_empty() {
            let (at, hit) = match self.mode {
                Mode::Visible => scan_visible(input, at_end),
                Mode::Span(ticks) => scan_span(input, ticks, at_end),
                Mode::Fence(ticks) => scan_fence(input, ticks, at_end),
                Mode::Thinking(close) => {
                    if let Some((thinking, rest)) = input.split_once(close) {
                        push_thinking(&mut out, thinking);
                        input = rest;
                        self.mode = Mode::Visible;
                        continue;
                    }
                    // Hold a tail that may grow into the close tag.
                    let kept = if at_end {
                        0
                    } else {
                        (1..close.len().min(input.len() + 1))
                            .rev()
                            .find(|&len| input.ends_with(&close[..len]))
                            .unwrap_or(0)
                    };
                    let (thinking, rest) = input.split_at(input.len() - kept);
                    push_thinking(&mut out, thinking);
                    input = rest;
                    break;
                }
            };
            let (text, rest) = input.split_at(at);
            self.push_text(&mut out, text);
            input = rest;
            match hit {
                Hit::Hold => {
                    if at_end {
                        self.mode = Mode::Visible;
                    }
                    break;
                }
                Hit::Resume => self.mode = Mode::Visible,
                Hit::ImpliedClose => {
                    input = &input[IMPLIED_CLOSE.len()..];
                    out.push(Scanned::ImpliedClose);
                }
                Hit::Code(ticks) => {
                    self.mode = if ticks >= 3 && self.line_indent.is_some_and(|indent| indent <= 3)
                    {
                        Mode::Fence(ticks)
                    } else {
                        Mode::Span(ticks)
                    };
                    let (run, rest) = input.split_at(ticks);
                    self.push_text(&mut out, run);
                    input = rest;
                }
                Hit::Open(tag) => {
                    input = &input[tag.open.len()..];
                    self.mode = Mode::Thinking(tag.close);
                }
            }
        }
        (out, input)
    }

    fn push_text(&mut self, out: &mut Vec<Scanned>, text: &str) {
        if text.is_empty() {
            return;
        }
        let (indent, line) = text
            .rsplit_once('\n')
            .map_or((self.line_indent, text), |(_, line)| (Some(0), line));
        self.line_indent = indent
            .filter(|_| line.bytes().all(|byte| byte == b' '))
            .map(|indent| indent + line.len());
        match out.last_mut() {
            Some(Scanned::Text(last)) => last.push_str(text),
            Some(Scanned::Thinking(_) | Scanned::ImpliedClose) | None => {
                out.push(Scanned::Text(text.to_owned()));
            }
        }
    }
}

fn push_thinking(out: &mut Vec<Scanned>, thinking: &str) {
    if !thinking.is_empty() {
        out.push(Scanned::Thinking(thinking.to_owned()));
    }
}

/// The earliest boundary in idle visible text: a reasoning section's
/// opener, a bare implied close, a Markdown code opener, or (while more
/// content may follow) a tail that is a proper prefix of a delimiter.
fn scan_visible(buffer: &str, at_end: bool) -> (usize, Hit) {
    for (index, byte) in buffer.bytes().enumerate() {
        // Every delimiter is ASCII: byte offsets here are UTF-8 boundaries.
        if byte == b'`' {
            let hit = backticks(&buffer[index..], at_end).map_or(Hit::Hold, Hit::Code);
            return (index, hit);
        }

        if byte != b'<' {
            continue;
        }
        let rest = &buffer[index..];
        if let Some(tag) = TAGS.iter().find(|tag| rest.starts_with(tag.open)) {
            return (index, Hit::Open(tag));
        }
        if rest.starts_with(IMPLIED_CLOSE) {
            return (index, Hit::ImpliedClose);
        }
        if !at_end
            && TAGS
                .iter()
                .map(|tag| tag.open)
                .chain([IMPLIED_CLOSE])
                .any(|delimiter| delimiter.starts_with(rest))
        {
            return (index, Hit::Hold);
        }
    }

    (buffer.len(), Hit::Hold)
}

/// A run at the chunk boundary may grow. Neither opener nor closer can
/// use its length before the next character or end of stream.
fn backticks(run: &str, at_end: bool) -> Option<usize> {
    let ticks = run.len() - run.trim_start_matches('`').len();
    (at_end || ticks < run.len()).then_some(ticks)
}

/// A span closes on a maximal run matching its opener. The last run in a
/// non-final chunk can still grow, regardless of its current length.
fn scan_span(buffer: &str, ticks: usize, at_end: bool) -> (usize, Hit) {
    let mut from = 0;
    while let Some(offset) = buffer[from..].find('`') {
        let start = from + offset;
        let Some(run) = backticks(&buffer[start..], at_end) else {
            return (start, Hit::Hold);
        };
        from = start + run;
        if run == ticks {
            return (from, Hit::Resume);
        }
    }
    (buffer.len(), Hit::Hold)
}

/// A closing fence line contains only backticks, at least as many as its
/// opener, ignoring surrounding whitespace. Hold the last incomplete line.
fn scan_fence(buffer: &str, ticks: usize, at_end: bool) -> (usize, Hit) {
    let mut end = 0;
    for line in buffer.split_inclusive('\n') {
        if !at_end && !line.ends_with('\n') {
            break;
        }
        end += line.len();
        let trimmed = line.trim();
        if trimmed.len() >= ticks && trimmed.bytes().all(|byte| byte == b'`') {
            return (end, Hit::Resume);
        }
    }
    (end, Hit::Hold)
}
