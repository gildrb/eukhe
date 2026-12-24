pub(crate) enum Scanned {
  Text(String),
  Thinking(String),
  ImpliedClose,
}

struct Tag {
  open: &'static str,
  close: &'static str,
}

static TAGS: [Tag; 6] = [
  Tag {
    open: "<think>",
    close: IMPLIED_CLOSE,
  },
  Tag {
    open: "<thinking>",
    close: "</thinking>",
  },
  Tag {
    open: "<scratchpad>",
    close: "</scratchpad>",
  },
  Tag {
    open: "<|channel>thought\n",
    close: "<channel|>",
  },
  Tag {
    open: "<|start|>assistant<|channel|>analysis<|message|>",
    close: "<|end|>",
  },
  Tag {
    open: "<|channel|>analysis<|message|>",
    close: "<|end|>",
  },
];

const IMPLIED_CLOSE: &str = "</think>";

enum Hit {
  Open(&'static Tag),
  ImpliedClose,
  Code(usize),
  Hold,
  Resume,
}

pub(crate) struct LeakedThinkingScanner {
  buffer: String,
  mode: Mode,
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

  pub(crate) fn feed(&mut self, text: &str) -> Vec<Scanned> {
    if self.buffer.is_empty() {
      let (out, tail) = self.consume(text, /*at_end*/ false);
      self.buffer.push_str(tail);
      return out;
    }
    self.buffer.push_str(text);
    if matches!(self.mode, Mode::Fence(_)) && !text.contains('\n') {
      return Vec::new();
    }
    if self.buffer.starts_with('`') && text.bytes().all(|byte| byte == b'`') {
      return Vec::new();
    }
    let joined = std::mem::take(&mut self.buffer);
    let (out, tail) = self.consume(&joined, /*at_end*/ false);
    if tail.len() == joined.len() {
      self.buffer = joined;
    } else {
      self.buffer.push_str(tail);
    }
    out
  }

  pub(crate) fn flush(&mut self) -> Vec<Scanned> {
    let held = std::mem::take(&mut self.buffer);
    let (out, _) = self.consume(&held, /*at_end*/ true);
    if matches!(self.mode, Mode::Thinking(_)) {
      self.mode = Mode::Visible;
    }
    out
  }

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
          self.mode = if ticks >= 3 && self.line_indent.is_some_and(|indent| indent <= 3) {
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

fn scan_visible(buffer: &str, at_end: bool) -> (usize, Hit) {
  for (index, byte) in buffer.bytes().enumerate() {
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

fn backticks(run: &str, at_end: bool) -> Option<usize> {
  let ticks = run.len() - run.trim_start_matches('`').len();
  (at_end || ticks < run.len()).then_some(ticks)
}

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
