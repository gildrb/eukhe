use std::io::IsTerminal as _;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Styling {
  #[default]
  Plain,
  Ansi,
}

impl Styling {
  pub(crate) fn for_stdout() -> Self {
    if std::env::var_os("NO_COLOR").is_none() && std::io::stdout().is_terminal() {
      Styling::Ansi
    } else {
      Styling::Plain
    }
  }

  pub(crate) fn paint(self, code: Sgr, text: &str) -> String {
    match self {
      Styling::Ansi => {
        let (open, close) = match code {
          Sgr::Dim => ("2", "22"),
          Sgr::Red => ("31", "39"),
          Sgr::Green => ("32", "39"),
          Sgr::Yellow => ("33", "39"),
        };
        format!("\x1b[{open}m{text}\x1b[{close}m")
      }
      Styling::Plain => text.to_string(),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sgr {
  Dim,
  Red,
  Green,
  Yellow,
}
