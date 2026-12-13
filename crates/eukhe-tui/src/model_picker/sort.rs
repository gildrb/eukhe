/// The version run parsed from a model id: every digit group of the id,
/// in order, kept as text so components longer than `u64` still compare
/// by numeric value. Covers the catalog's id formats -- hyphen-joined
/// (`claude-opus-5-5` -> `["5", "5"]`), dot-joined (`glm-5.3` ->
/// `["5", "3"]`), letter-glued (`qwen3`, `m2.7`, `glm-5p2` -> `["5", "2"]`),
/// dated snapshots (`claude-opus-4-5-20251101` -> `["4", "5", "20251101"]`),
/// and namespaced ids (`anthropic/claude-opus-4.7` -> `["4", "7"]`). Ids
/// without digits (`claude-opus-latest`) parse to an empty run.
pub(super) fn version_key(id: &str) -> Vec<String> {
    id.split(|character: char| !character.is_ascii_digit())
        .filter(|run| !run.is_empty())
        .map(str::to_string)
        .collect()
}

/// Significant digit count orders numbers of different lengths; digits
/// break ties without parsing or imposing a machine-word limit.
fn numeric_key(run: &str) -> (usize, &str) {
    let digits = run.trim_start_matches('0');
    (digits.len(), digits)
}

/// Version-descending order for the search sort's recency tier: higher
/// versions first, over an equal prefix the longer, more specific run
/// (the dated snapshot over its alias) first, ids without a version last.
/// Components compare by numeric value -- leading zeros aside, digit
/// length first, then text -- so no `u64` bound applies.
pub(super) fn version_desc(a: &[String], b: &[String]) -> std::cmp::Ordering {
    fn versions(parts: &[String]) -> impl Iterator<Item = (usize, &str)> {
        parts.iter().map(|part| numeric_key(part))
    }
    versions(b).cmp(versions(a))
}

/// Numeric-aware string compare: digit runs compare by value, everything
/// else by characters (`localeCompare` with `numeric: true`).
pub(super) fn natural_cmp(mut a: &str, mut b: &str) -> std::cmp::Ordering {
    fn split_run(text: &str) -> (&str, &str, bool) {
        let digits = text.as_bytes()[0].is_ascii_digit();
        let end = text
            .find(|character: char| character.is_ascii_digit() != digits)
            .unwrap_or(text.len());
        let (run, rest) = text.split_at(end);
        (run, rest, digits)
    }

    while !a.is_empty() && !b.is_empty() {
        let (left, left_rest, left_digits) = split_run(a);
        let (right, right_rest, right_digits) = split_run(b);
        let order = if left_digits && right_digits {
            numeric_key(left).cmp(&numeric_key(right))
        } else {
            left.cmp(right)
        };
        if !order.is_eq() {
            return order;
        }
        a = left_rest;
        b = right_rest;
    }
    a.cmp(b)
}
