//! The text tables of the command output. Every table is a header row and
//! data rows, two spaces between columns, each column as wide as its widest
//! cell. Piped stdout gets the same layout as a terminal (padding is kept,
//! never swapped for tabs), so scripts can split the lines on spaces.
//!
//! Two shapes exist because the TS product has two renderers, and they
//! differ in both width measure and line ending:
//!
//! - [`format_table`] is TS `formatTable`: a cell's width is its terminal
//!   display width, so a wide glyph (CJK, emoji) cannot drift the columns
//!   after it, and every line keeps its trailing padding.
//! - [`format_pad_end_table`] is TS `padEnd` + `trimEnd`: a cell's width is
//!   its character count, and each line drops its trailing padding.

use eukhe_tui::width::str_width;

/// How a cell's width is measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Width {
    /// Terminal display columns: a wide glyph takes the columns it occupies.
    Columns,
    /// Characters, one per `char` (TS `String.length` of the ported text).
    Chars,
}

/// Whether a line keeps the padding after its last column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ends {
    /// The trailing padding stays.
    Padded,
    /// The trailing padding is trimmed.
    Trimmed,
}

/// The shared CLI table renderer (TS `formatTable`): every column pads to
/// the widest cell's terminal display width, with two spaces between
/// columns.
pub(crate) fn format_table<const N: usize, C: AsRef<str>>(
    headers: &[&str; N],
    rows: &[[C; N]],
) -> String {
    render_table(headers, rows, Width::Columns, Ends::Padded)
}

/// The `padEnd` table (TS `formatTable` over `padEnd` cells): every column
/// pads to the widest cell's character count, two spaces between columns,
/// and each line's trailing padding is trimmed.
pub(crate) fn format_pad_end_table<const N: usize, C: AsRef<str>>(
    headers: &[&str; N],
    rows: &[[C; N]],
) -> String {
    render_table(headers, rows, Width::Chars, Ends::Trimmed)
}

/// The one table renderer behind both shapes: measure each column once,
/// then pad and join every row.
fn render_table<const N: usize, C: AsRef<str>>(
    headers: &[&str; N],
    rows: &[[C; N]],
    width: Width,
    ends: Ends,
) -> String {
    let widths: [usize; N] = std::array::from_fn(|column| {
        rows.iter()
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
            rows.iter()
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

/// TS `padCell`: pad only, never truncate -- a cell wider than its column
/// (an unsanitized ANSI name) renders whole like TS, its escape bytes
/// skipped by both measures.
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

/// TS `padEnd` on the character count: the cell plus the spaces that make
/// it `width` characters wide. A cell already that wide is returned as it
/// is (never truncated).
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
