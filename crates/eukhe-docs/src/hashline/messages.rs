use std::collections::{BTreeSet, HashSet};

use crate::{store::MAX_SNAPSHOT_FILE_BYTES, text::format_bytes};

pub(crate) const HL_FILE_HASH_LENGTH: usize = 4;
pub(crate) const HL_HEADER_RULE: &str = "the file's header line, copied verbatim from the latest \
                                         `read`/`grep` output (e.g. `[src/a.rs#3F9A]`)";
const HL_FILE_PREFIX: &str = "[";
const HL_FILE_SUFFIX: &str = "]";
const HL_PAYLOAD_REPLACE: &str = "+";
const HL_PUT_KEYWORD: &str = "PUT";
const HL_CUT_KEYWORD: &str = "CUT";
const HL_FILE_HASH_SEP: &str = "#";
const HL_RANGE_SEP: &str = ".=";
const HL_LINE_BODY_SEP: &str = ":";

#[inline]
fn format_numbered_line(line_number: u32, line: &str) -> String {
  format!("{line_number}{HL_LINE_BODY_SEP}{line}")
}

pub(crate) fn json_quote(s: &str) -> String {
  let mut out = String::with_capacity(s.len() + 2);
  out.push('"');
  for c in s.chars() {
    match c {
      '"' => out.push_str("\\\""),
      '\\' => out.push_str("\\\\"),
      '\n' => out.push_str("\\n"),
      '\r' => out.push_str("\\r"),
      '\t' => out.push_str("\\t"),
      '\x08' => out.push_str("\\b"),
      '\x0C' => out.push_str("\\f"),
      c if (c as u32) < 0x20 => {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let code = c as usize;
        out.push_str("\\u00");
        out.push(char::from(HEX[code >> 4]));
        out.push(char::from(HEX[code & 0xf]));
      }
      c => out.push(c),
    }
  }
  out.push('"');
  out
}

const MISMATCH_CONTEXT: u32 = 2;

pub(crate) fn anchored_context_lines(anchor_lines: &[u32], line_count: usize) -> BTreeSet<u32> {
  let mut display_lines = BTreeSet::new();
  for &line in anchor_lines {
    if line < 1 || (line as usize) > line_count {
      continue;
    }
    let lo = line.saturating_sub(MISMATCH_CONTEXT).max(1);
    let hi = (line + MISMATCH_CONTEXT).min(u32::try_from(line_count).unwrap_or(u32::MAX));
    display_lines.extend(lo..=hi);
  }
  display_lines
}

pub(crate) fn format_anchored_context<S: AsRef<str>>(
  anchor_lines: &[u32],
  file_lines: &[S],
) -> Vec<String> {
  let display_lines = anchored_context_lines(anchor_lines, file_lines.len());
  let anchor_set: HashSet<u32> = anchor_lines.iter().copied().collect();
  let mut rows = Vec::new();
  let mut previous: Option<u32> = None;
  for &line_num in &display_lines {
    if previous.is_some_and(|prev| line_num > prev + 1) {
      rows.push("...".to_string());
    }
    previous = Some(line_num);
    let marker = if anchor_set.contains(&line_num) {
      "*"
    } else {
      " "
    };
    let text = file_lines
      .get((line_num - 1) as usize)
      .map_or("", |s| s.as_ref());
    rows.push(format!("{marker}{}", format_numbered_line(line_num, text)));
  }
  rows
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum AbsoluteRangeOp {
  Replace,
  Cut,
}

impl std::fmt::Display for AbsoluteRangeOp {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Replace => write!(f, "replace"),
      Self::Cut => write!(f, "cut"),
    }
  }
}

fn range_op(
  op: AbsoluteRangeOp,
  locator: impl std::fmt::Display,
  register: Option<&str>,
) -> String {
  let (keyword, suffix) = match op {
    AbsoluteRangeOp::Replace => (HL_PUT_KEYWORD, ":"),
    AbsoluteRangeOp::Cut => (HL_CUT_KEYWORD, ""),
  };
  if let Some(name) = register {
    format!("{keyword} {locator} @{name}")
  } else {
    format!("{keyword} {locator}{suffix}")
  }
}

pub(crate) fn invalid_absolute_range_message(
  patch_line: u32,
  start: u32,
  end: u32,
  op: AbsoluteRangeOp,
  register: Option<&str>,
) -> String {
  let single = range_op(op, start, register);
  let message = format!(
    "line {patch_line}: Invalid absolute range: start {start}, end {end}. The value after \
         `{HL_RANGE_SEP}` is an absolute source line, not a line count or replacement length. For \
         one line use `{single}`."
  );
  match start.checked_add(end).and_then(|sum| sum.checked_sub(1)) {
    Some(counted_end) if counted_end >= start => {
      let counted = range_op(
        op,
        format_args!("{start}{HL_RANGE_SEP}{counted_end}"),
        register,
      );
      format!("{message} For {end} lines starting at {start}, use `{counted}`.")
    }
    Some(_) | None => message,
  }
}

pub(crate) const BEGIN_PATCH_MARKER: &str = "*** Begin Patch";

pub(crate) const END_PATCH_MARKER: &str = "*** End Patch";

pub(crate) const ABORT_MARKER: &str = "*** Abort";

pub(crate) const REPLACE_PAIR_COALESCED_WARNING: &str =
  "Multiple hunks targeted the same exact range; \
                                                  kept only the last. Issue one `PUT` or `CUT` \
                                                  hunk per range.";

pub(crate) const REPLACEMENT_INDENT_AUTO_SHIFT_WARNING: &str =
  "Auto-indented a replacement body to match unchanged structural rows in its source range.";

pub(crate) const BARE_BODY_AUTO_PIPED_WARNING: &str =
  "Auto-prefixed bare body row(s) with `+`. Body rows must be `+TEXT` literal lines.";

pub(crate) const SNAPSHOT_ROWS_AUTO_PUT_WARNING: &str =
  "Recovered top-level `N:TEXT` snapshot row(s) as \
                                                  single-line `PUT N.=N:` replacements. Use \
                                                  explicit `PUT` headers for reliable edits.";

pub(crate) fn repeated_snapshot_row_message(line: u32) -> String {
  format!(
        "two or more pasted `{line}:TEXT` read-output rows name line {line}. Such rows are \
         recovered as single-line `PUT {line}{HL_RANGE_SEP}{line}:` replacements, so repeating a \
         number would keep only the last row and drop the rest. Write the hunk explicitly: one `PUT \
         {line}{HL_RANGE_SEP}M:` header covering exactly the lines that change, followed by `+TEXT` \
         body rows holding their complete final content."
    )
}

pub(crate) fn literal_op_row_warning(line: u32, text: &str) -> String {
  format!(
    "line {line}: body row `{HL_PAYLOAD_REPLACE}{text}` is itself a valid hunk header, so it \
         was inserted into the file as literal text rather than executed. Ops are never \
         `{HL_PAYLOAD_REPLACE}`-prefixed — drop the `{HL_PAYLOAD_REPLACE}` to run it, and re-issue \
         if this line landed in the file by mistake."
  )
}

pub(crate) const BARE_RANGE_AUTO_PUT_WARNING: &str =
  "Recovered a bare `N.=M:` header as `PUT N.=M:`. Prefix replacement ranges with `PUT`.";

pub(crate) const READ_METADATA_IGNORED_WARNING: &str =
  "Ignored copied read-output elision row(s). Re-read elided ranges before editing them.";

pub(crate) const EMPTY_PUT_AUTO_CUT_WARNING: &str =
  "Interpreted an empty `PUT` body as deletion. Use `CUT N.=M` or `CUT N*` for bodyless deletes.";

pub(crate) const CUT_COLON_IGNORED_WARNING: &str =
  "Ignored a trailing `:` on bodyless `CUT`. Prefer `CUT N.=M` / `CUT N*` without a colon.";

pub(crate) const MINUS_BULLET_AUTO_PIPED_WARNING: &str =
  "Auto-prefixed bare `- ` bullet row(s) as literal content. `-` rows never remove lines — the \
     range does that; always prefix literal body rows with `+`: `+- item`.";

pub(crate) const DIFF_OLD_ROWS_IGNORED_WARNING: &str =
  "Ignored unified-diff `-old` row(s); the range \
                                                 already removes old content, so only `+new` rows \
                                                 were kept.";

pub(crate) const MINUS_ROW_REJECTED: &str =
  "`-` rows are not valid; the range already names the lines \
                                      being changed. For Markdown bullets or other literal `-` \
                                      lines, prefix the literal row with `+`: `+- item`.";

pub(crate) const BLOCK_RESOLVER_UNAVAILABLE: &str =
  "Block locators (`N*` in `PUT N*:`, `PUT >N*`, `CUT N*`) are not available here (no block \
     resolver configured). Use a concrete line range.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum BoundarySide {
  Leading,
  Trailing,
}

impl std::fmt::Display for BoundarySide {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Leading => write!(f, "leading"),
      Self::Trailing => write!(f, "trailing"),
    }
  }
}

pub(crate) fn ambiguous_boundary_echo_message(
  start_line: u32,
  end_line: u32,
  side: BoundarySide,
  count: u32,
) -> String {
  let where_clause = match side {
    BoundarySide::Leading => {
      format!("opens by restating the {count} line(s) just above the range")
    }
    BoundarySide::Trailing => {
      format!("ends by restating the {count} line(s) just below the range")
    }
  };
  format!(
        "`PUT {start_line}{HL_RANGE_SEP}{end_line}:` rejected: the body {where_clause}, but is too \
         short to be the full final content of the selected range. Re-issue with the range covering \
         exactly the lines that change and the body as their complete final content."
    )
}

pub(crate) fn textual_boundary_echo_warning(
  start_line: u32,
  leading: u32,
  trailing: u32,
) -> String {
  let mut parts = Vec::new();
  if leading > 0 {
    parts.push(format!("{leading} leading"));
  }
  if trailing > 0 {
    parts.push(format!("{trailing} trailing"));
  }
  let joined = parts.join(" and ");
  format!(
    "Auto-repaired a replacement boundary echo at line {start_line}: dropped {joined} body \
         line(s) already present outside the range. Issue the body as final content for the \
         selected range only."
  )
}

pub(crate) const UNRESOLVED_BLOCK_INTERNAL: &str =
  "internal error: unresolved block edit reached the applier (resolveBlockEdits was not run).";

pub(crate) const REM_TAKES_NO_BODY: &str =
  "`REM` deletes the whole file and takes no body rows or line \
                                     ops. Issue it alone under the header.";

pub(crate) const MOVE_TAKES_NO_BODY: &str =
  "`MV DEST` does not take body rows. Put line edits above the \
                                      `MV` row; the destination path follows `MV` on the same \
                                      line.";

pub(crate) const CUT_TAKES_NO_BODY: &str =
  "`CUT` deletes (and captures) the named lines and takes no \
                                     body rows. To write new content, use `PUT N.=M:` with \
                                     `+TEXT` rows.";

pub(crate) const COLON_ON_REGISTER_PUT: &str =
  "`PUT … @name` pastes the register and never takes `:` — \
                                         the colon promises body rows. Drop the colon (`PUT >40 \
                                         @name`), or drop `@name` and write `+TEXT` body rows.";

pub(crate) const REGISTER_PUT_TAKES_NO_BODY: &str =
  "A register `PUT` pastes captured lines and takes no \
                                              `+` body rows. To write literal text, drop the \
                                              `@name` and use `PUT …:` with body rows.";

pub(crate) const COLONLESS_PUT_TAKES_NO_BODY: &str =
  "`PUT` without `:` is clipboard-backed and takes no \
                                               body rows. Add `:` after the locator to write \
                                               literal content (`PUT >40:` then `+TEXT` rows).";

pub(crate) const COLONLESS_SPAN_PUT: &str =
  "Colonless `PUT` is clipboard-backed, and span targets need \
                                      a named register (`PUT 5.=9 @name`); the anonymous register \
                                      pastes only at gaps (`PUT >40`). To write literal content, \
                                      add `:` and `+TEXT` body rows.";

pub(crate) const EMPTY_PASTE: &str =
  "Nothing to paste: no unlabeled `CUT` precedes this `PUT` in this \
                               call, and the anonymous register never carries across calls. Put \
                               `CUT N.=M` / `CUT N*` above it, or use named registers (`CUT … \
                               @name` → `PUT … @name`) for cross-call moves.";

pub(crate) fn empty_register_paste_warning(name: &str, known: &[&str]) -> String {
  let base = format!(
    "`@{name}` was empty — no `CUT … @{name}` precedes this op in this call and no persisted \
         register has that name — so nothing was pasted."
  );
  with_registers(base, known)
}

pub(crate) fn empty_register_span_paste_message(name: &str, known: &[&str]) -> String {
  let base = format!(
    "`@{name}` is empty — no `CUT … @{name}` precedes this op in this call and no persisted \
         register has that name — so pasting it over a range would delete those lines and write \
         nothing back. Capture the register first (`CUT … @{name}`), or use `CUT` if deleting the \
         range is what you meant."
  );
  with_registers(base, known)
}

fn with_registers(mut base: String, known: &[&str]) -> String {
  if let Some((first, rest)) = known.split_first() {
    base.push_str(" Available registers: `@");
    base.push_str(first);
    for name in rest {
      base.push_str("`, `@");
      base.push_str(name);
    }
    base.push_str("`.");
  }
  base
}

pub(crate) fn ambiguous_anonymous_paste_message(pending: &[&str]) -> String {
  let count = pending.len();
  let joined = pending.join(", ");
  format!(
    "{count} unlabeled `CUT`s are pending ({joined}) — an unlabeled paste cannot tell which one \
         you meant. Label the moves (`CUT … @name` → `PUT … @name`), or keep at most one unlabeled \
         `CUT` before each unlabeled paste."
  )
}

pub(crate) const CLIPBOARD_INTERLEAVED_SECTIONS: &str =
  "`CUT`/register-`PUT` ops cannot be used in a file whose sections are interleaved with another \
     file's: same-path sections merge into the first occurrence, which would reorder the register \
     sequence. Keep each file's ops under ONE `[path#TAG]` header.";

pub(crate) const EMPTY_INSERT: &str =
  "`PUT <N:` / `PUT >N:` promises body rows and got none. Write \
                                `+TEXT` rows, or drop the `:` to paste a register (`PUT >N` = \
                                anonymous, `PUT >N @name` = named).";

pub(crate) fn after_insert_landing_shift_warning(
  anchor_line: u32,
  landing_line: u32,
  crossed: u32,
) -> String {
  let s = if crossed == 1 { "" } else { "s" };
  format!(
        "PUT >{anchor_line}: body indented shallower than the anchor, so the landing moved past \
         {crossed} closing line{s} to after line {landing_line}. For the deeper position inside the \
         block, re-issue with the body indented to match."
    )
}

pub(crate) const RECOVERY_EXTERNAL_WARNING: &str =
  "Recovered from a stale file hash using a previous \
                                             read snapshot (file changed externally between read \
                                             and edit).";

pub(crate) const RECOVERY_SESSION_CHAIN_WARNING: &str =
  "Recovered from a stale file hash using an \
                                                  earlier in-session snapshot (a prior edit in \
                                                  this session advanced the hash).";

pub(crate) const RECOVERY_LINE_REMAP_WARNING: &str =
  "Recovered by remapping stale line anchors to \
                                               unchanged current lines (file changed since the \
                                               tagged read). Verify the diff matches your intent.";

pub(crate) const RECOVERY_REBASE_WARNING: &str =
  "Recovered by rebasing your edit onto the current file (it changed since the tagged read; \
     your edit touched only regions that are unchanged since then). Verify the diff matches your \
     intent.";

pub(crate) const HEADTAIL_DRIFT_WARNING: &str =
  "Applied the `PUT <1:`/`PUT >$:` edit despite a stale snapshot tag (file changed since your \
     read) — head/tail position is content-independent. Re-read if the drift was unexpected.";

pub(crate) fn write_drift_warning(path: &str) -> String {
  format!(
    "{path}: the file on disk after this write differs from what was sent — the client \
         (editor/IDE) likely reformatted it on save (e.g. format-on-save, tab/space settings). The \
         returned snapshot reflects the actual file; re-read before further edits if the extra \
         changes were unexpected."
  )
}

pub(crate) fn missing_snapshot_tag_message(section_path: &str, size: Option<u64>) -> String {
  match size {
    Some(size) if size > MAX_SNAPSHOT_FILE_BYTES => format!(
      "{section_path} is {} (over {}), so it has no tag and `edit` cannot change it. Read \
             it in ranges (`{section_path}:1-2000`). To change it, use `write` (the whole file) \
             or `bash`.",
      format_bytes(size),
      format_bytes(MAX_SNAPSHOT_FILE_BYTES)
    ),
    Some(_) | None => format!(
      "Section [{section_path}] has no tag: {} New files: `write`.",
      tag_source_hint(section_path)
    ),
  }
}

pub(crate) fn tag_source_hint(path: &str) -> String {
  format!(
    "`read` or `grep` {path} and copy the header line it prints verbatim \
         (`{HL_FILE_PREFIX}{path}{HL_FILE_HASH_SEP}` + its 4-hex tag + `{HL_FILE_SUFFIX}`); never \
         invent a tag."
  )
}

pub(crate) fn file_op_tag_message(path: &str, tag: &str, op: &str, known: bool) -> String {
  let why = if known {
    format!(
      "{path} changed since the read that printed #{tag}, so `{op}` would discard changes \
             you have not seen"
    )
  } else {
    format!(
      "#{tag} is not a tag this session read from {path}; a tag addresses only the file \
             whose output printed it"
    )
  };
  format!(
    "Edit rejected for {path}: {why}. Nothing was written. To `{op}` this file, {}",
    tag_source_hint(path)
  )
}

pub(crate) fn already_landed_message(path: &str) -> String {
  format!(
    "Edits to {path} are already in the file: applying them to the snapshot of your tag gives \
         the current text, so nothing was written. Do not send them again. For a new edit, use the \
         tag from the response of the edit that landed, or `read` the file again."
  )
}

pub(crate) fn path_recovered_from_tag_message(
  authored_path: &str,
  resolved_path: &str,
  tag: &str,
) -> String {
  format!(
    "Path \"{authored_path}\" does not exist; matched its filename and snapshot tag \
         {HL_FILE_HASH_SEP}{tag} to {resolved_path} (read earlier this session). Use \
         {resolved_path} in future headers."
  )
}

fn format_line_ranges(lines: &[u32]) -> String {
  crate::seen_log::runs(lines)
    .into_iter()
    .map(|(start, end)| {
      if start == end {
        start.to_string()
      } else {
        format!("{start}-{end}")
      }
    })
    .collect::<Vec<_>>()
    .join(", ")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RevealedLine {
  pub(crate) line: u32,
  pub(crate) text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct UnseenLinesReveal {
  pub(crate) lines: Vec<RevealedLine>,
  pub(crate) truncated: bool,
}

pub(crate) fn unseen_lines_message(
  section_path: &str,
  unseen_lines: &[u32],
  tag: &str,
  reveal: &UnseenLinesReveal,
) -> String {
  let ranges = format_line_ranges(unseen_lines);
  let selector = ranges.replace(", ", ",");
  let header = format!(
    "This edit anchors to lines {ranges} of {section_path} that \
         {HL_FILE_PREFIX}{section_path}{HL_FILE_HASH_SEP}{tag}{HL_FILE_SUFFIX} never displayed (it \
         showed a partial range, a search hit, or a folded summary)."
  );
  if reveal.lines.is_empty() {
    return format!(
      "{header} Re-read them in full first with a ranged read like `{section_path}:{selector}` \
             — it skips summarization and mints a fresh tag (a plain re-read just re-folds them) — \
             then re-issue the edit."
    );
  }
  let preview = reveal
    .lines
    .iter()
    .map(|r| format!("  {}", format_numbered_line(r.line, &r.text)))
    .collect::<Vec<_>>()
    .join("\n");
  if reveal.truncated {
    return format!(
      "{header} Preview of the actual file content at the first {} unseen \
             line(s):\n{preview}\nThe range exceeds the inline preview cap — re-read the remainder \
             with `{section_path}:{selector}` before re-issuing the edit.",
      reveal.lines.len()
    );
  }
  format!(
        "{header} Actual file content at those lines:\n{preview}\nVerify the content matches what \
         you intend to touch, then re-issue the edit with the same \
         {HL_FILE_PREFIX}{section_path}{HL_FILE_HASH_SEP}{tag}{HL_FILE_SUFFIX} header — a straight \
         retry now succeeds without a re-read. If the content does NOT match, fix your line numbers."
    )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_format_anchored_context() {
    let lines = [
      "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliet",
    ];
    let context = format_anchored_context(&[2, 8], &lines);
    assert_eq!(
      context,
      vec![
        " 1:alpha",
        "*2:bravo",
        " 3:charlie",
        " 4:delta",
        "...",
        " 6:foxtrot",
        " 7:golf",
        "*8:hotel",
        " 9:india",
        " 10:juliet",
      ]
    );

    let context_oor = format_anchored_context(&[999], &lines);
    assert_eq!(context_oor.len(), 0);
  }

  #[test]
  fn test_invalid_absolute_range_message() {
    let msg = invalid_absolute_range_message(12, 5, 3, AbsoluteRangeOp::Replace, None);
    assert_eq!(
      msg,
      "line 12: Invalid absolute range: start 5, end 3. The value after `.=` is an absolute \
             source line, not a line count or replacement length. For one line use `PUT 5:`. For 3 \
             lines starting at 5, use `PUT 5.=7:`."
    );

    let msg_cut = invalid_absolute_range_message(10, 4, 1, AbsoluteRangeOp::Cut, Some("clip"));
    assert_eq!(
      msg_cut,
      "line 10: Invalid absolute range: start 4, end 1. The value after `.=` is an absolute \
             source line, not a line count or replacement length. For one line use `CUT 4 @clip`. \
             For 1 lines starting at 4, use `CUT 4.=4 @clip`."
    );
  }

  #[test]
  fn test_empty_register_paste_warning() {
    let msg_empty = empty_register_paste_warning("temp", &[]);
    assert_eq!(
      msg_empty,
      "`@temp` was empty — no `CUT … @temp` precedes this op in this call and no persisted \
             register has that name — so nothing was pasted."
    );

    let msg_known = empty_register_paste_warning("temp", &["foo", "bar"]);
    assert_eq!(
      msg_known,
      "`@temp` was empty — no `CUT … @temp` precedes this op in this call and no persisted \
             register has that name — so nothing was pasted. Available registers: `@foo`, `@bar`."
    );
  }

  #[test]
  fn test_unseen_lines_message() {
    let msg_empty = unseen_lines_message(
      "src/foo.ts",
      &[5, 6, 7, 10],
      "AB12",
      &UnseenLinesReveal::default(),
    );
    assert_eq!(
            msg_empty,
            "This edit anchors to lines 5-7, 10 of src/foo.ts that [src/foo.ts#AB12] never displayed \
             (it showed a partial range, a search hit, or a folded summary). Re-read them in full \
             first with a ranged read like `src/foo.ts:5-7,10` — it skips summarization and mints a \
             fresh tag (a plain re-read just re-folds them) — then re-issue the edit."
        );

    let reveal = UnseenLinesReveal {
      lines: vec![RevealedLine {
        line: 5,
        text: "let x = 1;".to_string(),
      }],
      truncated: false,
    };
    let msg_reveal = unseen_lines_message("src/foo.ts", &[5], "AB12", &reveal);
    assert_eq!(
            msg_reveal,
            "This edit anchors to lines 5 of src/foo.ts that [src/foo.ts#AB12] never displayed (it \
             showed a partial range, a search hit, or a folded summary). Actual file content at \
             those lines:\n  5:let x = 1;\nVerify the content matches what you intend to touch, then \
             re-issue the edit with the same [src/foo.ts#AB12] header — a straight retry now \
             succeeds without a re-read. If the content does NOT match, fix your line numbers."
        );

    let reveal_trunc = UnseenLinesReveal {
      lines: vec![RevealedLine {
        line: 5,
        text: "let x = 1;".to_string(),
      }],
      truncated: true,
    };
    let msg_trunc = unseen_lines_message("src/foo.ts", &[5, 6], "AB12", &reveal_trunc);
    assert_eq!(
            msg_trunc,
            "This edit anchors to lines 5-6 of src/foo.ts that [src/foo.ts#AB12] never displayed (it \
             showed a partial range, a search hit, or a folded summary). Preview of the actual file \
             content at the first 1 unseen line(s):\n  5:let x = 1;\nThe range exceeds the inline \
             preview cap — re-read the remainder with `src/foo.ts:5-6` before re-issuing the edit."
        );
  }

  #[test]
  fn test_boundary_warnings_and_json_quote() {
    assert_eq!(
            textual_boundary_echo_warning(10, 1, 2),
            "Auto-repaired a replacement boundary echo at line 10: dropped 1 leading and 2 trailing \
             body line(s) already present outside the range. Issue the body as final content for the \
             selected range only."
        );
    assert_eq!(
      json_quote("hello \"world\"\n\t\\"),
      "\"hello \\\"world\\\"\\n\\t\\\\\""
    );
  }
}
