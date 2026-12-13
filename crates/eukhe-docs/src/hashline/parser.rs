//! Hashline section-body parser (omp `modes/hashline/parser.rs`): lowers
//! classified rows to [`Edit`]s and applies the teaching repairs (bare body
//! rows, `-` bullets, empty `PUT`, bare ranges, pasted read rows), each with a
//! one-line warning naming the canonical form.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::{
    input::{Parsed, UNIFIED_HUNK_RE},
    messages::{
        self, AbsoluteRangeOp, BARE_BODY_AUTO_PIPED_WARNING, BARE_RANGE_AUTO_PUT_WARNING,
        CUT_COLON_IGNORED_WARNING, DIFF_OLD_ROWS_IGNORED_WARNING, EMPTY_PUT_AUTO_CUT_WARNING,
        MINUS_BULLET_AUTO_PIPED_WARNING, READ_METADATA_IGNORED_WARNING,
        REPLACE_PAIR_COALESCED_WARNING, SNAPSHOT_ROWS_AUTO_PUT_WARNING,
    },
    parse_error::{Fault, HashlineParseError, ParseFailure},
    prefixes::{is_read_metadata_line, strip_one_leading_hashline_prefix},
    tokenizer::{is_hunk_header_text, tokenize, BlockTarget, Token},
    types::{Anchor, Cursor, Edit, FileOp, ParsedRange, PasteTarget},
};

const MAX_EXPANDED_RANGE_LINES: u32 = 100_000;

#[derive(Debug, Clone)]
struct PayloadRow {
    text: String,
    line_num: u32,
    bare: bool,
    minus: bool,
}
#[derive(Debug, Clone)]
struct Pending {
    target: BlockTarget,
    register: Option<String>,
    line_num: u32,
    payloads: Vec<PayloadRow>,
    had_colon: bool,
    deferred_blanks: Vec<PayloadRow>,
}

impl Pending {
    fn bodyless_fault(&self) -> Option<Fault> {
        if self.target.is_cut() {
            Some(Fault::CutTakesNoBody)
        } else if self.register.is_some() {
            Some(Fault::RegisterPutTakesNoBody)
        } else if !self.had_colon {
            Some(Fault::ColonlessPutTakesNoBody)
        } else {
            None
        }
    }
}

/// Token-to-edit executor for one section body.
#[derive(Default)]
struct Executor {
    edits: Vec<Edit>,
    warnings: Vec<String>,
    pending: Option<Pending>,
    file_op: Option<FileOp>,
    terminated: bool,
    skippable_comments: Vec<(u32, String)>,
    recovered_snapshot_lines: HashSet<u32>,
}

impl Executor {
    fn warn_once(&mut self, warning: &str) {
        if !self.warnings.iter().any(|entry| entry == warning) {
            self.warnings.push(warning.to_string());
        }
    }

    fn consume_comments(&mut self) -> Result<(), ParseFailure> {
        let comments = std::mem::take(&mut self.skippable_comments);
        for (line_num, text) in comments {
            self.handle_raw(text, line_num)?;
        }
        Ok(())
    }

    fn feed(&mut self, token: Token) -> Result<(), ParseFailure> {
        if self.terminated {
            return Ok(());
        }
        match token {
            Token::EnvelopeBegin { .. } => self.consume_comments(),
            Token::EnvelopeEnd { .. } | Token::Abort { .. } => {
                self.terminated = true;
                Ok(())
            }
            Token::Header { .. } => {
                self.consume_comments()?;
                self.flush_pending()
            }
            Token::Blank { line_num } => {
                self.consume_comments()?;
                self.handle_blank("", line_num);
                Ok(())
            }
            Token::PayloadLiteral { line_num, text } => {
                self.consume_comments()?;
                self.handle_payload(text, line_num, false)
            }
            Token::Raw { line_num, text } => {
                if self.pending.is_none() && text.trim_start().starts_with('#') {
                    self.skippable_comments.push((line_num, text));
                    return Ok(());
                }
                self.consume_comments()?;
                self.handle_raw(text, line_num)
            }
            Token::File { line_num, op } => {
                self.skippable_comments.clear();
                self.flush_pending()?;
                self.set_file_op(op, line_num)
            }
            Token::OpBlock {
                line_num,
                target,
                register,
                had_colon,
            } => {
                self.skippable_comments.clear();
                if let BlockTarget::Span { op, range } = target {
                    validate_range(range, line_num, op, register.as_deref())?;
                }
                if had_colon && target.is_cut() {
                    self.warn_once(CUT_COLON_IGNORED_WARNING);
                }
                if had_colon && register.is_some() {
                    return fail_at(line_num, Fault::ColonOnRegisterPut);
                }
                self.flush_pending()?;
                self.pending = Some(Pending {
                    target,
                    register,
                    line_num,
                    payloads: Vec::new(),
                    had_colon,
                    deferred_blanks: Vec::new(),
                });
                Ok(())
            }
        }
    }

    fn finish(mut self) -> Result<Parsed, ParseFailure> {
        self.consume_comments()?;
        self.flush_pending()?;
        if matches!(self.file_op, Some(FileOp::Rem)) && !self.edits.is_empty() {
            return Err(ParseFailure::RemWithLineOps);
        }
        self.normalize_overlaps()?;
        Ok(Parsed {
            edits: self.edits,
            file_op: self.file_op,
            warnings: self.warnings,
        })
    }

    fn set_file_op(&mut self, op: FileOp, line_num: u32) -> Result<(), ParseFailure> {
        if self.file_op.is_some() {
            return fail_at(line_num, Fault::SecondFileOp);
        }
        if matches!(op, FileOp::Rem) && !self.edits.is_empty() {
            return fail_at(line_num, Fault::RemTakesNoBody);
        }
        self.file_op = Some(op);
        Ok(())
    }

    fn handle_payload(
        &mut self,
        text: String,
        line_num: u32,
        bare: bool,
    ) -> Result<(), ParseFailure> {
        let Some(pending) = self.pending.as_mut() else {
            if self.file_op.is_some() {
                return fail_at(line_num, Fault::MoveTakesNoBody);
            }
            return fail_at(line_num, Fault::OrphanLiteral { text });
        };
        if let Some(fault) = pending.bodyless_fault() {
            return fail_at(line_num, fault);
        }
        let minus = bare && text.trim_start().starts_with('-');
        if !bare && is_hunk_header_text(&text) {
            self.warnings
                .push(messages::literal_op_row_warning(line_num, &text));
        }
        pending.payloads.append(&mut pending.deferred_blanks);
        pending.payloads.push(PayloadRow {
            text,
            line_num,
            bare,
            minus,
        });
        if bare && !minus {
            self.warn_once(BARE_BODY_AUTO_PIPED_WARNING);
        }
        Ok(())
    }

    fn handle_raw(&mut self, text: String, line_num: u32) -> Result<(), ParseFailure> {
        if self.pending.is_none() && is_read_metadata_line(&text) {
            self.warn_once(READ_METADATA_IGNORED_WARNING);
            return Ok(());
        }
        if let Some(fault) = contamination_fault(&text) {
            return fail_at(line_num, fault);
        }
        if self.file_op.is_some() {
            return fail_at(line_num, Fault::MoveTakesNoBody);
        }
        if text.trim().is_empty() {
            self.handle_blank(&text, line_num);
            return Ok(());
        }
        if self.pending.is_some() {
            return self.handle_payload(text, line_num, true);
        }
        if let Some(range) = parse_bare_range(&text) {
            self.feed(Token::OpBlock {
                target: BlockTarget::Span {
                    op: AbsoluteRangeOp::Replace,
                    range,
                },
                register: None,
                line_num,
                had_colon: true,
            })?;
            self.warn_once(BARE_RANGE_AUTO_PUT_WARNING);
            return Ok(());
        }
        if let Some((line, value)) = parse_snapshot_row(&text) {
            if !self.recovered_snapshot_lines.insert(line) {
                return fail_at(line_num, Fault::RepeatedSnapshotRow { line });
            }
            let range = ParsedRange {
                start: Anchor { line },
                end: Anchor { line },
            };
            self.push_insert(Cursor::BeforeAnchor(Anchor { line }), value, line_num, true);
            self.push_delete_range(range, line_num);
            self.warn_once(SNAPSHOT_ROWS_AUTO_PUT_WARNING);
            return Ok(());
        }
        fail_at(line_num, Fault::OrphanRow { text })
    }

    fn handle_blank(&mut self, text: &str, line_num: u32) {
        let Some(pending) = self.pending.as_mut() else {
            return;
        };
        if pending.payloads.is_empty() {
            return;
        }
        pending.deferred_blanks.push(PayloadRow {
            text: text.to_string(),
            line_num,
            bare: true,
            minus: false,
        });
    }

    fn flush_pending(&mut self) -> Result<(), ParseFailure> {
        let Some(mut pending) = self.pending.take() else {
            return Ok(());
        };
        self.resolve_minus_rows(&mut pending.payloads)?;
        strip_uniform_bare_prefixes(&mut pending.payloads);
        let line = pending.line_num;
        let register = pending.register;
        let empty_body = pending.payloads.is_empty() && register.is_none();
        if empty_body
            && matches!(
                pending.target,
                BlockTarget::Span {
                    op: AbsoluteRangeOp::Replace,
                    ..
                } | BlockTarget::Block {
                    op: AbsoluteRangeOp::Replace,
                    ..
                }
            )
        {
            if !pending.had_colon {
                return fail_at(line, Fault::ColonlessSpanPut);
            }
            self.warn_once(EMPTY_PUT_AUTO_CUT_WARNING);
        }
        match pending.target {
            BlockTarget::Span {
                op: AbsoluteRangeOp::Cut,
                range,
            } => self.push_cut(range, register, line),
            BlockTarget::Span {
                op: AbsoluteRangeOp::Replace,
                range,
            } => {
                if register.is_some() {
                    self.push_paste(PasteTarget::Span { range }, register, line);
                } else {
                    for row in pending.payloads {
                        self.push_insert(Cursor::BeforeAnchor(range.start), row.text, line, true);
                    }
                    self.push_delete_range(range, line);
                }
            }
            BlockTarget::Block { anchor, .. } => self.push_block(anchor, line),
            BlockTarget::GapBlock(anchor) => {
                if empty_body && pending.had_colon {
                    return fail_at(line, Fault::EmptyInsert);
                }
                self.push_block(anchor, line);
            }
            // A register or colonless header pastes, a colon header inserts its body rows.
            BlockTarget::Gap(cursor) => {
                if !pending.had_colon {
                    self.push_paste(PasteTarget::Gap { cursor }, register, line);
                } else if empty_body {
                    return fail_at(line, Fault::EmptyInsert);
                } else {
                    for row in pending.payloads {
                        self.push_insert(cursor, row.text, line, false);
                    }
                }
            }
        }
        Ok(())
    }

    fn resolve_minus_rows(&mut self, rows: &mut Vec<PayloadRow>) -> Result<(), ParseFailure> {
        let minus: Vec<_> = rows.iter().filter(|row| row.minus).collect();
        if minus.is_empty() {
            return Ok(());
        }
        let all_bullets = minus.iter().all(|row| markdown_bullet(&row.text));
        let explicit: Vec<_> = rows.iter().filter(|row| !row.bare).collect();
        if all_bullets
            && (explicit.is_empty() || explicit.iter().any(|row| markdown_bullet(&row.text)))
        {
            self.warn_once(MINUS_BULLET_AUTO_PIPED_WARNING);
            return Ok(());
        }
        if !explicit.is_empty() && !all_bullets {
            rows.retain(|row| !row.minus);
            self.warn_once(DIFF_OLD_ROWS_IGNORED_WARNING);
            return Ok(());
        }
        fail_at(minus[0].line_num, Fault::MinusRow)
    }

    fn push_insert(&mut self, cursor: Cursor, text: String, line_num: u32, replacement: bool) {
        self.edits.push(Edit::Insert {
            cursor,
            text,
            line_num,
            replacement,
        });
    }

    fn push_delete(&mut self, anchor: Anchor, line_num: u32) {
        self.edits.push(Edit::Delete { anchor, line_num });
    }

    fn push_delete_range(&mut self, range: ParsedRange, line_num: u32) {
        for line in range.start.line..=range.end.line {
            self.push_delete(Anchor { line }, line_num);
        }
    }

    fn push_cut(&mut self, range: ParsedRange, register: Option<String>, line_num: u32) {
        self.edits.push(Edit::Cut {
            range,
            register,
            line_num,
        });
        self.push_delete_range(range, line_num);
    }

    fn push_paste(&mut self, at: PasteTarget, register: Option<String>, line_num: u32) {
        self.edits.push(Edit::Paste {
            at,
            register,
            line_num,
        });
    }

    fn push_block(&mut self, anchor: Anchor, line_num: u32) {
        self.edits.push(Edit::Block { anchor, line_num });
    }

    fn normalize_overlaps(&mut self) -> Result<(), ParseFailure> {
        #[derive(Default)]
        struct Hunk {
            lines: BTreeSet<u32>,
            clipboard: bool,
        }
        let mut hunks: BTreeMap<u32, Hunk> = BTreeMap::new();
        for edit in &self.edits {
            match edit {
                Edit::Cut { line_num, .. } => hunks.entry(*line_num).or_default().clipboard = true,
                Edit::Paste {
                    at: PasteTarget::Span { range },
                    line_num,
                    ..
                } => {
                    let hunk = hunks.entry(*line_num).or_default();
                    hunk.clipboard = true;
                    hunk.lines.extend(range.start.line..=range.end.line);
                }
                Edit::Delete {
                    anchor, line_num, ..
                } => {
                    hunks
                        .entry(*line_num)
                        .or_default()
                        .lines
                        .insert(anchor.line);
                }
                Edit::Paste {
                    at: PasteTarget::Gap { .. },
                    ..
                }
                | Edit::Insert { .. }
                | Edit::Block { .. } => {}
            }
        }
        let mut owner: HashMap<u32, u32> = HashMap::new();
        let mut dropped = HashSet::new();
        for (&line_num, hunk) in &hunks {
            if hunk.lines.is_empty() {
                continue;
            }
            let overlaps: BTreeSet<u32> = hunk
                .lines
                .iter()
                .filter_map(|line| owner.get(line).copied())
                .collect();
            if overlaps.is_empty() {
                for line in &hunk.lines {
                    owner.insert(*line, line_num);
                }
                continue;
            }
            let previous = (overlaps.len() == 1).then(|| *overlaps.first().expect("one"));
            let exact = previous
                .and_then(|prev| {
                    hunks
                        .get(&prev)
                        .map(|old| !old.clipboard && old.lines == hunk.lines)
                })
                .unwrap_or(false);
            if exact {
                let prev = previous.expect("exact");
                dropped.insert(prev);
                owner.retain(|_, value| *value != prev);
                for line in &hunk.lines {
                    owner.insert(*line, line_num);
                }
                self.warn_once(REPLACE_PAIR_COALESCED_WARNING);
                continue;
            }
            let first = hunk
                .lines
                .iter()
                .find(|line| owner.contains_key(line))
                .copied()
                .unwrap_or(0);
            return fail_at(
                line_num,
                Fault::Overlap {
                    first,
                    prior: previous,
                },
            );
        }
        if !dropped.is_empty() {
            self.edits
                .retain(|edit| !dropped.contains(&edit.line_num()));
        }
        Ok(())
    }
}

fn validate_range(
    range: ParsedRange,
    line_num: u32,
    op: AbsoluteRangeOp,
    register: Option<&str>,
) -> Result<(), ParseFailure> {
    if range.end.line < range.start.line {
        return Err(ParseFailure::InvertedRange {
            line: line_num,
            start: range.start.line,
            end: range.end.line,
            op,
            register: register.map(str::to_owned),
        });
    }
    let span = range.end.line - range.start.line + 1;
    if span > MAX_EXPANDED_RANGE_LINES {
        return fail_at(
            line_num,
            Fault::RangeTooLong {
                op,
                span,
                max: MAX_EXPANDED_RANGE_LINES,
            },
        );
    }
    Ok(())
}
fn fail_at<T>(line: u32, fault: Fault) -> Result<T, ParseFailure> {
    Err(ParseFailure::At { line, fault })
}
fn markdown_bullet(text: &str) -> bool {
    let trimmed = text.trim_start();
    trimmed.starts_with("- ")
        && trimmed[2..]
            .chars()
            .next()
            .is_some_and(|ch| !ch.is_whitespace())
}
fn parse_snapshot_row(text: &str) -> Option<(u32, String)> {
    let trimmed = text.trim_start();
    let split = trimmed.find([':', '|'])?;
    let number = &trimmed[..split];
    if number.starts_with('0') || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((number.parse().ok()?, trimmed[split + 1..].to_string()))
}
fn parse_bare_range(text: &str) -> Option<ParsedRange> {
    let trimmed = text.trim();
    let before = trimmed.strip_suffix(':')?.trim();
    let mut numbers = before
        .split(|ch: char| ch.is_whitespace() || matches!(ch, '-' | '.' | '=' | '…'))
        .filter(|part| !part.is_empty());
    let start: u32 = numbers.next()?.parse().ok()?;
    let end: u32 = numbers.next()?.parse().ok()?;
    if numbers.next().is_some() || start == 0 || end == 0 {
        return None;
    }
    Some(ParsedRange {
        start: Anchor { line: start },
        end: Anchor { line: end },
    })
}
/// The clipped row a contamination fault quotes.
fn preview(trimmed: &str) -> String {
    if trimmed.chars().count() > 48 {
        format!("{}…", trimmed.chars().take(48).collect::<String>())
    } else {
        trimmed.into()
    }
}
fn contamination_fault(text: &str) -> Option<Fault> {
    let trimmed = text.trim_start();
    if [
        "*** Update File:",
        "*** Add File:",
        "*** Delete File:",
        "*** Move to:",
    ]
    .iter()
    .any(|prefix| trimmed.starts_with(prefix))
    {
        return Some(Fault::ApplyPatchSentinel {
            preview: preview(trimmed),
        });
    }
    if trimmed.starts_with("@@") {
        if UNIFIED_HUNK_RE.is_match(trimmed) {
            return Some(Fault::UnifiedHunkHeader);
        }
        return Some(Fault::BracketedHunkHeader {
            preview: preview(trimmed),
        });
    }
    if !trimmed.is_empty()
        && trimmed
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte.is_ascii_whitespace())
        && trimmed.split_whitespace().count() == 1
    {
        return Some(Fault::BareLineNumber {
            line: trimmed.trim().to_owned(),
        });
    }
    let pieces: Vec<_> = trimmed.trim_end_matches(':').split_whitespace().collect();
    if pieces.len() == 2
        && pieces
            .iter()
            .all(|piece| piece.bytes().all(|b| b.is_ascii_digit()))
    {
        return Some(Fault::BareRange {
            text: trimmed.to_owned(),
        });
    }
    None
}
fn strip_uniform_bare_prefixes(rows: &mut [PayloadRow]) {
    let mut saw = false;
    let mut all_literal = true;
    for row in rows
        .iter()
        .filter(|row| row.bare && !row.text.trim().is_empty())
    {
        saw = true;
        let stripped = strip_one_leading_hashline_prefix(&row.text);
        if stripped == row.text {
            return;
        }
        all_literal &= literal_value(&stripped);
    }
    if !saw || all_literal {
        return;
    }
    for row in rows
        .iter_mut()
        .filter(|row| row.bare && !row.text.trim().is_empty())
    {
        row.text = strip_one_leading_hashline_prefix(&row.text);
    }
}
fn literal_value(text: &str) -> bool {
    let value = text.trim().trim_end_matches(',').trim();
    (value.len() >= 2
        && ((value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\''))))
        || value.parse::<f64>().is_ok()
}

/// Parse a complete hashline section body.
pub(crate) fn parse_patch(diff: &str) -> Result<Parsed, HashlineParseError> {
    let mut executor = Executor::default();
    for token in tokenize(diff) {
        executor.feed(token)?;
    }
    Ok(executor.finish()?)
}
