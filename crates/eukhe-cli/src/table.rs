use eukhe_tui::width::str_width;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Width {
  Columns,
  Chars,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ends {
  Padded,
  Trimmed,
}

pub(crate) fn format_table<const N: usize, C: AsRef<str>>(
  headers: &[&str; N],
  rows: &[[C; N]],
) -> String {
  render_table(headers, rows, Width::Columns, Ends::Padded)
}

pub(crate) fn format_pad_end_table<const N: usize, C: AsRef<str>>(
  headers: &[&str; N],
  rows: &[[C; N]],
) -> String {
  render_table(headers, rows, Width::Chars, Ends::Trimmed)
}

fn render_table<const N: usize, C: AsRef<str>>(
  headers: &[&str; N],
  rows: &[[C; N]],
  width: Width,
  ends: Ends,
) -> String {
  let widths: [usize; N] = std::array::from_fn(|column| {
    rows
      .iter()
      .map(|row| measure(width, row[column].as_ref()))
      .chain(std::iter::once(measure(width, headers[column])))
      .max()
      .unwrap_or(0)
  });
  let line = |cells: [&str; N]| -> String {
    let joined = cells
      .iter()
      .zip(widths)
      .map(|(cell, column_width)| pad(width, cell, column_width))
      .collect::<Vec<_>>()
      .join("  ");
    match ends {
      Ends::Padded => joined,
      Ends::Trimmed => joined.trim_end().to_owned(),
    }
  };
  std::iter::once(line(*headers))
    .chain(
      rows
        .iter()
        .map(|row| line(std::array::from_fn(|column| row[column].as_ref()))),
    )
    .collect::<Vec<_>>()
    .join("\n")
}

fn measure(width: Width, cell: &str) -> usize {
  match width {
    Width::Columns => str_width(cell),
    Width::Chars => cell.chars().count(),
  }
}

fn pad(width: Width, cell: &str, column_width: usize) -> String {
  match width {
    Width::Columns => {
      format!(
        "{cell}{}",
        " ".repeat(column_width.saturating_sub(str_width(cell)))
      )
    }
    Width::Chars => pad_end(cell, column_width),
  }
}

pub(crate) fn pad_end(value: &str, width: usize) -> String {
  let len = value.chars().count();
  if len >= width {
    value.to_string()
  } else {
    format!("{value}{}", " ".repeat(width - len))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn pad_end_pads_to_width() {
    assert_eq!(pad_end("yes", 6), "yes   ");
    assert_eq!(pad_end("images", 6), "images");
  }
}
