use std::io::Write;

use eukhe_tui::auth_panel::{AuthPanelRequest, PastePromptTone};
use tokio::sync::{mpsc, oneshot};

const OPEN_URL_INSTRUCTIONS: &str = "Open the URL above in a browser to sign in.";

#[derive(Debug)]
struct Prompt {
  text: String,
  tone: PastePromptTone,
  allow_empty: bool,
  reply: oneshot::Sender<Option<String>>,
}

pub(super) fn stdin_lines() -> mpsc::UnboundedReceiver<String> {
  let (lines_tx, lines) = mpsc::unbounded_channel();
  std::thread::spawn(move || {
    for line in std::io::stdin().lines() {
      let Ok(line) = line else { return };
      if lines_tx.send(line).is_err() {
        return;
      }
    }
  });
  lines
}

pub(super) async fn serve<W: Write>(
  mut requests: mpsc::UnboundedReceiver<AuthPanelRequest>,
  mut lines: mpsc::UnboundedReceiver<String>,
  mut out: W,
) -> W {
  let mut pending: Option<Prompt> = None;
  let mut input_open = true;
  loop {
    tokio::select! {
        biased;
        request = requests.recv() => match request {
            Some(request) => pending = shown(request, pending, input_open, &mut out),
            None => return out,
        },
        line = lines.recv(), if input_open && pending.is_some() => {
            pending = match (pending.take(), line) {
                (Some(prompt), Some(line)) => answered(prompt, &line, &mut out),
                (Some(prompt), None) => {
                    input_open = false;
                    at_end_of_input(prompt)
                }
                (None, _) => None,
            };
        }
    }
  }
}

fn shown(
  request: AuthPanelRequest,
  pending: Option<Prompt>,
  input_open: bool,
  out: &mut impl Write,
) -> Option<Prompt> {
  match request {
    AuthPanelRequest::Progress { message }
    | AuthPanelRequest::Waiting { message }
    | AuthPanelRequest::Notice { message } => {
      print_line(out, &message);
      pending
    }
    AuthPanelRequest::AuthUrl { url, instructions } => {
      print_line(out, &url);
      print_line(
        out,
        instructions.as_deref().unwrap_or(OPEN_URL_INSTRUCTIONS),
      );
      pending
    }
    AuthPanelRequest::PastePrompt {
      prompt,
      tone,
      style: _,
      allow_empty,
      reply,
    } => {
      print_line(out, &prompt);
      let prompt = Prompt {
        text: prompt,
        tone,
        allow_empty,
        reply,
      };
      if input_open {
        Some(prompt)
      } else {
        at_end_of_input(prompt)
      }
    }
    AuthPanelRequest::ProviderSettled { .. } | AuthPanelRequest::McpSettled { .. } => pending,
  }
}

fn answered(prompt: Prompt, line: &str, out: &mut impl Write) -> Option<Prompt> {
  let answer = line.trim();
  if answer.is_empty() && !prompt.allow_empty {
    print_line(out, &prompt.text);
    return Some(prompt);
  }
  let _ = prompt.reply.send(Some(answer.to_owned()));
  None
}

fn at_end_of_input(prompt: Prompt) -> Option<Prompt> {
  match prompt.tone {
    PastePromptTone::Muted => Some(prompt),
    PastePromptTone::Text => {
      let _ = prompt
        .reply
        .send(prompt.allow_empty.then_some(String::new()));
      None
    }
  }
}

fn print_line(out: &mut impl Write, text: &str) {
  let _ = writeln!(out, "{text}");
}

pub(super) fn hidden_line(prompt: &str) -> std::io::Result<Option<String>> {
  eprint!("{prompt}");
  crossterm::terminal::enable_raw_mode()?;
  let typed = typed_line();
  let restored = crossterm::terminal::disable_raw_mode();
  eprintln!();
  restored?;
  typed
}

fn typed_line() -> std::io::Result<Option<String>> {
  use crossterm::event::{read, Event, KeyCode, KeyEventKind, KeyModifiers};
  let mut line = String::new();
  loop {
    let Event::Key(key) = read()? else { continue };
    if key.kind == KeyEventKind::Release {
      continue;
    }
    match key.code {
      KeyCode::Enter => return Ok(Some(line)),
      KeyCode::Esc => return Ok(None),
      KeyCode::Char('c' | 'd') if key.modifiers.contains(KeyModifiers::CONTROL) => {
        return Ok(None);
      }
      KeyCode::Char(typed) => line.push(typed),
      KeyCode::Backspace => {
        line.pop();
      }
      _ => {}
    }
  }
}

#[cfg(test)]
mod tests;
