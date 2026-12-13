//! Python syntax highlighting for expanded python cells, a display-side
//! port of the TS `highlightCode("python")` path (the highlight.js python
//! grammar through cli-highlight's theme mapping). Cell-level scope coloring
//! only: cli-highlight's parent-scope wrap is invisible once a child token
//! colors the same cells, so the render needs one color per cell, matching
//! the `theme.ts` mapping (keyword -> syntaxKeyword, `built_in/type` ->
//! syntaxType, literal/number -> syntaxNumber, string -> syntaxString,
//! comment -> syntaxComment, title -> syntaxFunction, params ->
//! syntaxVariable, everything else default). F-string substitutions and
//! backslash escapes keep the string color (cli-highlight renders those
//! scopes with the identity function, leaving them in the parent wrap).

use crate::style::Style;
use crate::theme::{Theme, ThemeColor};
use crate::{Line, Span};

/// The resolved `syntax*` theme colors the scopes render with (TS
/// `buildCliHighlightTheme`'s mapping of the highlight.js token classes to
/// the theme's `syntax*` keys). Shared by every surface that renders
/// highlighted code (the expanded python cell, the fenced markdown block).
#[derive(Debug, Clone, Copy)]
pub(crate) struct SyntaxPalette {
    pub keyword: Style,
    pub type_: Style,
    pub number: Style,
    pub string: Style,
    pub comment: Style,
    pub function: Style,
    pub variable: Style,
}

impl SyntaxPalette {
    pub(crate) fn from_theme(theme: &Theme) -> Self {
        Self {
            keyword: theme.fg_style(ThemeColor::SyntaxKeyword),
            type_: theme.fg_style(ThemeColor::SyntaxType),
            number: theme.fg_style(ThemeColor::SyntaxNumber),
            string: theme.fg_style(ThemeColor::SyntaxString),
            comment: theme.fg_style(ThemeColor::SyntaxComment),
            function: theme.fg_style(ThemeColor::SyntaxFunction),
            variable: theme.fg_style(ThemeColor::SyntaxVariable),
        }
    }
}

/// The scope a token renders with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    Plain,
    Keyword,
    BuiltIn,
    Type,
    Literal,
    Number,
    String,
    Comment,
    Title,
    Params,
}

impl Scope {
    fn style(self, palette: &SyntaxPalette) -> Style {
        match self {
            Scope::Plain => Style::default(),
            Scope::Keyword => palette.keyword,
            Scope::BuiltIn | Scope::Type => palette.type_,
            Scope::Literal | Scope::Number => palette.number,
            Scope::String => palette.string,
            Scope::Comment => palette.comment,
            Scope::Title => palette.function,
            Scope::Params => palette.variable,
        }
    }
}

/// Reserved words (`keyword` scope).
const KEYWORDS: [&str; 32] = [
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif",
    "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda",
    "nonlocal", "not", "or", "pass", "raise", "return", "try", "while", "with", "yield",
];

/// Built-in callables (`built_in` scope).
const BUILT_INS: [&str; 69] = [
    "__import__",
    "abs",
    "all",
    "any",
    "ascii",
    "bin",
    "bool",
    "breakpoint",
    "bytearray",
    "bytes",
    "callable",
    "chr",
    "classmethod",
    "compile",
    "complex",
    "delattr",
    "dict",
    "dir",
    "divmod",
    "enumerate",
    "eval",
    "exec",
    "filter",
    "float",
    "format",
    "frozenset",
    "getattr",
    "globals",
    "hasattr",
    "hash",
    "help",
    "hex",
    "id",
    "input",
    "int",
    "isinstance",
    "issubclass",
    "iter",
    "len",
    "list",
    "locals",
    "map",
    "max",
    "memoryview",
    "min",
    "next",
    "object",
    "oct",
    "open",
    "ord",
    "pow",
    "print",
    "property",
    "range",
    "repr",
    "reversed",
    "round",
    "set",
    "setattr",
    "slice",
    "sorted",
    "staticmethod",
    "str",
    "sum",
    "super",
    "tuple",
    "type",
    "vars",
    "zip",
];

/// Built-in value names (`literal` scope).
const LITERALS: [&str; 6] = [
    "__debug__",
    "Ellipsis",
    "False",
    "None",
    "NotImplemented",
    "True",
];

/// Typing names (`type` scope).
const TYPES: [&str; 13] = [
    "Any",
    "Callable",
    "Coroutine",
    "Dict",
    "List",
    "Literal",
    "Generic",
    "Optional",
    "Sequence",
    "Set",
    "Tuple",
    "Type",
    "Union",
];

/// Every entry in the scope lists already matches the grammar's word pattern.
fn word_scope(word: &str) -> Scope {
    if KEYWORDS.contains(&word) {
        Scope::Keyword
    } else if BUILT_INS.contains(&word) {
        Scope::BuiltIn
    } else if LITERALS.contains(&word) {
        Scope::Literal
    } else if TYPES.contains(&word) {
        Scope::Type
    } else {
        Scope::Plain
    }
}

/// End of a decimal digit run. Underscores count only between digits.
fn digits_end(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while bytes.get(end).is_some_and(u8::is_ascii_digit) {
        end += 1;
        if bytes.get(end) == Some(&b'_') && bytes.get(end + 1).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
    }
    end
}

/// The prefix fixes the radix. Leading, repeated and trailing underscores
/// are permitted, but the run needs a digit and a word boundary.
fn radix_end(bytes: &[u8], start: usize, radix: u32) -> Option<usize> {
    let mut end = start;
    let mut has_digit = false;
    while let Some(&byte) = bytes.get(end) {
        if byte != b'_' {
            if !char::from(byte).is_digit(radix) {
                break;
            }
            has_digit = true;
        }
        end += 1;
    }
    (has_digit && !ident_continues(bytes, end)).then_some(end)
}

fn ident_continues(bytes: &[u8], i: usize) -> bool {
    bytes
        .get(i)
        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
}

fn imaginary_end(bytes: &[u8], end: usize) -> usize {
    if matches!(bytes.get(end), Some(b'j' | b'J')) {
        end + 1
    } else {
        end
    }
}

/// All decimal forms share a mantissa. An invalid exponent falls back
/// to that mantissa, with the original point vs. integer boundary rules.
fn number_end(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes[start] == b'0' {
        let prefix = bytes.get(start + 1);
        if matches!(prefix, Some(b'x' | b'X')) {
            return radix_end(bytes, start + 2, 16);
        }
        if matches!(prefix, Some(b'o' | b'O')) {
            return radix_end(bytes, start + 2, 8);
        }
        if matches!(prefix, Some(b'b' | b'B')) {
            return radix_end(bytes, start + 2, 2);
        }
    }
    let integer = digits_end(bytes, start);
    let point = bytes.get(integer) == Some(&b'.');
    let mut end = integer;
    if point {
        end = digits_end(bytes, integer + 1);
    }
    if integer == start && (!point || end == start + 1) {
        return None;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let mut exponent = end + 1;
        if matches!(bytes.get(exponent), Some(b'+' | b'-')) {
            exponent += 1;
        }
        let digits = digits_end(bytes, exponent);
        let after = imaginary_end(bytes, digits);
        if digits > exponent && !ident_continues(bytes, after) {
            return Some(after);
        }
    }
    // Point floats and directly suffixed imaginary integers do not
    // require a word boundary; long integers (including LJ) do.
    let imaginary = imaginary_end(bytes, end);
    if point || imaginary != end {
        return Some(imaginary);
    }
    if matches!(bytes.get(end), Some(b'l' | b'L')) {
        end = imaginary_end(bytes, end + 1);
    }
    (!ident_continues(bytes, end)).then_some(end)
}

/// A python string starting at `i`: prefix and body form one `string`
/// token. Substitutions and escapes keep the string color.
fn string_at(text: &str, i: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut end = i;
    while end < bytes.len()
        && matches!(
            bytes[end],
            b'u' | b'U' | b'b' | b'B' | b'r' | b'R' | b'f' | b'F'
        )
    {
        end += 1;
    }
    let quote = bytes.get(end)?;
    if quote != &b'\'' && quote != &b'"' {
        return None;
    }
    let triple = bytes.get(end + 1) == Some(quote) && bytes.get(end + 2) == Some(quote);
    let delimiter_len = if triple { 3 } else { 1 };
    let delimiter = &text[end..end + delimiter_len];
    let mut cursor = end + delimiter_len;
    while cursor < text.len() {
        let rest = &text[cursor..];
        if rest.starts_with('\\') {
            // Backslash escape: consumed inside the string.
            let escaped = rest.char_indices().nth(1).map_or(1, |(idx, _)| idx + 1);
            cursor += escaped;
            continue;
        }
        let ch = rest.chars().next()?;
        if rest.starts_with(delimiter) {
            return Some(cursor + delimiter_len - i);
        }
        // Single-quoted strings never cross a line break; an unterminated
        // triple-quoted string runs to the end of the block.
        if ch == '\n' && !triple {
            return None;
        }
        cursor += ch.len_utf8();
    }
    triple.then_some(text.len() - i)
}

/// Highlight python `code` into per-line spans. The whole block is one
/// highlight.js pass, so multi-line strings carry across lines.
pub(crate) fn highlight_python(code: &str, palette: &SyntaxPalette) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let mut current: Line = Vec::new();
    for (text, scope) in tokenize(code) {
        let style = scope.style(palette);
        // A token carries at most one line break (comments stop at it).
        for (index, part) in text.split('\n').enumerate() {
            if index > 0 {
                lines.push(std::mem::take(&mut current));
            }
            if part.is_empty() {
                continue;
            }
            current.push(Span::styled(part, style));
        }
    }
    lines.push(current);
    // A trailing newline in the source produces a final empty line.
    if code.ends_with('\n') {
        lines.push(Vec::new());
    }
    lines
}

fn word_len(text: &str) -> usize {
    text.bytes()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == b'_')
        .count()
}

/// After def/class, a same-line title can open a parameter group.
fn header_title(code: &str, gap: usize) -> Option<(usize, usize)> {
    let mut start = gap;
    while code[start..].starts_with(char::is_whitespace) && !code[start..].starts_with('\n') {
        start += 1;
    }
    let len = word_len(&code[start..]);
    (len != 0).then_some((start, start + len))
}

/// Only unscoped text changes color in a parameter group. Numbers,
/// strings and comments consume exactly the same bytes in both contexts.
fn tokenize(code: &str) -> Vec<(String, Scope)> {
    let mut tokens = Vec::new();
    let mut plain = 0;
    let mut i = 0;
    let mut background = Scope::Plain;
    while i < code.len() {
        let rest = &code[i..];
        let ch = rest.chars().next().expect("char boundary");
        let (end, scope) = if ch == '#' {
            (
                rest.find('\n').map_or(code.len(), |n| i + n),
                Scope::Comment,
            )
        } else if let Some(end) = number_end(code.as_bytes(), i) {
            (end, Scope::Number)
        } else if let Some(len) = string_at(code, i) {
            (i + len, Scope::String)
        } else if background == Scope::Params && ch == ')' {
            (i + 1, Scope::Plain)
        } else if background == Scope::Plain && (ch.is_ascii_alphabetic() || ch == '_') {
            let len = word_len(rest);
            let scope = word_scope(&rest[..len]);
            if scope == Scope::Plain {
                i += len;
                continue;
            }
            (i + len, scope)
        } else {
            i += ch.len_utf8();
            continue;
        };
        if plain < i {
            tokens.push((code[plain..i].to_owned(), background));
        }
        let token = &code[i..end];
        tokens.push((token.to_owned(), scope));
        i = end;
        if scope == Scope::Plain {
            background = Scope::Plain;
        } else if matches!(token, "def" | "class") {
            if let Some((title, after)) = header_title(code, i) {
                if title > i {
                    tokens.push((code[i..title].to_owned(), Scope::Plain));
                }
                tokens.push((code[title..after].to_owned(), Scope::Title));
                i = after;
                // The opening paren renders outside the params span.
                if code[i..].starts_with('(') {
                    tokens.push(("(".to_owned(), Scope::Plain));
                    background = Scope::Params;
                    i += 1;
                }
            }
        }
        plain = i;
    }
    if plain < code.len() {
        tokens.push((code[plain..].to_owned(), background));
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ColorMode, Theme};

    fn theme() -> Theme {
        Theme::builtin("forge", ColorMode::TrueColor)
    }

    fn scopes(code: &str) -> Vec<(String, Scope)> {
        tokenize(code)
    }

    fn line_text(line: &Line) -> String {
        line.iter().map(|s| s.content.as_str()).collect()
    }

    #[test]
    fn print_call_scopes() {
        let toks = scopes("print('visual parity ok')");
        assert_eq!(
            toks,
            vec![
                ("print".into(), Scope::BuiltIn),
                ("(".into(), Scope::Plain),
                ("'visual parity ok'".into(), Scope::String),
                (")".into(), Scope::Plain),
            ]
        );
    }

    #[test]
    fn fstring_is_one_token() {
        let toks = scopes("print(f'line {i}')");
        assert!(toks.contains(&("f'line {i}'".into(), Scope::String)));
    }

    #[test]
    fn def_header_scopes() {
        let toks = scopes("def foo(x, y=1):");
        assert_eq!(
            toks,
            vec![
                ("def".into(), Scope::Keyword),
                (" ".into(), Scope::Plain),
                ("foo".into(), Scope::Title),
                ("(".into(), Scope::Plain),
                ("x, y=".into(), Scope::Params),
                ("1".into(), Scope::Number),
                (")".into(), Scope::Plain),
                (":".into(), Scope::Plain),
            ]
        );
    }

    #[test]
    fn def_header_line_text_is_lossless() {
        // The params group's opening paren renders plain but must reach the
        // stream: dropping it loses text from the rendered line.
        let code = "def gutter_probe(count=7):";
        let lines = highlight_python(code, &SyntaxPalette::from_theme(&theme()));
        assert_eq!(lines.len(), 1);
        assert_eq!(line_text(&lines[0]), code);
    }

    #[test]
    fn class_header_scopes() {
        let toks = scopes("class Foo(Bar):");
        assert_eq!(
            toks,
            vec![
                ("class".into(), Scope::Keyword),
                (" ".into(), Scope::Plain),
                ("Foo".into(), Scope::Title),
                ("(".into(), Scope::Plain),
                ("Bar".into(), Scope::Params),
                (")".into(), Scope::Plain),
                (":".into(), Scope::Plain),
            ]
        );
    }

    #[test]
    fn keywords_literals_numbers() {
        let toks =
            scopes("for i in range(3):\n    raise ValueError('boom')\nx = None\ny = 0x1F + 1.5e3j");
        assert!(toks.contains(&("for".into(), Scope::Keyword)));
        assert!(toks.contains(&("in".into(), Scope::Keyword)));
        assert!(toks.contains(&("range".into(), Scope::BuiltIn)));
        assert!(toks.contains(&("3".into(), Scope::Number)));
        assert!(toks.contains(&("raise".into(), Scope::Keyword)));
        assert!(toks.contains(&("None".into(), Scope::Literal)));
        assert!(toks.contains(&("0x1F".into(), Scope::Number)));
        assert!(toks.contains(&("1.5e3j".into(), Scope::Number)));
        assert!(toks.contains(&("'boom'".into(), Scope::String)));
        // Plain identifiers keep the default color (ValueError is
        // user-defined, so no token carries it with a non-plain scope).
        assert!(toks
            .iter()
            .filter(|(t, _)| t.contains("ValueError"))
            .all(|(_, s)| *s == Scope::Plain));
    }

    #[test]
    fn comment_scope() {
        let toks = scopes("# comment line\nx = 1");
        assert_eq!(toks[0], ("# comment line".into(), Scope::Comment));
        assert!(toks.contains(&("1".into(), Scope::Number)));
    }

    #[test]
    fn triple_quoted_string_spans_lines() {
        let code = "s = '''a\nb'''\nt = 1";
        let toks = scopes(code);
        assert!(toks.contains(&("'''a\nb'''".into(), Scope::String)));
        let lines = highlight_python(code, &SyntaxPalette::from_theme(&theme()));
        assert_eq!(lines.len(), 3);
        assert_eq!(line_text(&lines[0]), "s = '''a");
        assert_eq!(line_text(&lines[1]), "b'''");
        assert_eq!(line_text(&lines[2]), "t = 1");
    }

    #[test]
    fn plain_identifiers_stay_plain() {
        let toks = scopes("self.x = _hidden");
        assert!(toks.iter().all(|(_, scope)| *scope == Scope::Plain));
    }

    #[test]
    fn escaped_quote_stays_in_string() {
        let toks = scopes("x = 'a\\'b'");
        assert!(toks.contains(&("'a\\'b'".into(), Scope::String)));
    }
}
