//! The view: tree nodes ("parts") tiling the whole chat `[0, T)`, oldest
//! first. It only ever appends at its end, and coarsens by merging the most
//! due adjacent pairs in batches (§3.2); a merged part is never split again,
//! so consecutive views share their start and the request prefix stays
//! cacheable.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use eukhe_bend::rules::optchat::Node;

use super::{BLOCK, NODE, PLACEHOLDER, VIEW_CEILING};

/// One tree node as a view part: `(l, i)` covers `[i·2^l, (i+1)·2^l)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Part {
    pub l: u32,
    pub i: u64,
}

impl Part {
    /// Only complete, aligned tree nodes are zoomable.
    pub(crate) fn at(id: u64, count: u64, total: u64) -> Option<Self> {
        (count.is_power_of_two() && id.is_multiple_of(count) && id.checked_add(count)? <= total)
            .then(|| Self {
                l: count.trailing_zeros(),
                i: id / count,
            })
    }

    pub(crate) fn children(self) -> [Self; 2] {
        let l = self.l - 1;
        let i = self.i * 2;
        [Self { l, i }, Self { l, i: i + 1 }]
    }

    /// The first message the part covers (`id` of `id+n`).
    pub(crate) fn start(self) -> u64 {
        self.i << self.l
    }

    /// How many messages the part covers (`n` of `id+n`).
    pub(crate) fn count(self) -> u64 {
        1 << self.l
    }

    /// One past the last message the part covers.
    pub(crate) fn end(self) -> u64 {
        (self.i + 1) << self.l
    }
}

/// A node as the planner names it.
impl From<Part> for Node {
    fn from(part: Part) -> Node {
        Node {
            l: part.l,
            i: part.i,
        }
    }
}

impl From<Node> for Part {
    fn from(node: Node) -> Part {
        Part {
            l: node.l,
            i: node.i,
        }
    }
}

/// Read access to the built node texts.
pub(crate) trait NodeTexts {
    /// The node's text, when it is built.
    fn node_text(&self, part: Part) -> Option<&str>;
}

/// The live view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct View {
    parts: Vec<Part>,
    size: usize,
}

impl View {
    /// The view of `total` messages after `merges`, in log order: every
    /// message enters as its own part, and each merge replaces its two
    /// children with their parent (§3.2). Messages only ever append at the
    /// end, so a merge's children are in the view whatever came after
    /// them. A merge whose children are not both in the view is skipped
    /// and returned.
    pub(crate) fn fold(
        total: u64,
        merges: impl IntoIterator<Item = Part>,
        tree: &impl NodeTexts,
    ) -> (View, Vec<Part>) {
        let mut by_start: BTreeMap<u64, Part> = (0..total).map(|i| (i, Part { l: 0, i })).collect();
        let mut skipped = Vec::new();
        for parent in merges {
            if parent.l == 0 || parent.l >= 64 || parent.i >= total >> parent.l {
                skipped.push(parent);
                continue;
            }
            let [left, right] = parent.children();
            if by_start.get(&left.start()) != Some(&left)
                || by_start.get(&right.start()) != Some(&right)
            {
                skipped.push(parent);
                continue;
            }
            by_start.remove(&right.start());
            by_start.insert(left.start(), parent);
        }
        (View::of(by_start.into_values().collect(), tree), skipped)
    }

    /// The view of `parts`, with its size.
    pub(crate) fn of(parts: Vec<Part>, tree: &impl NodeTexts) -> View {
        let size = parts.iter().map(|part| line_text(*part, tree).len()).sum();
        View { parts, size }
    }

    pub(crate) fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// Whether `part` is a line of the view (the lines are in order).
    pub(crate) fn contains(&self, part: Part) -> bool {
        self.parts
            .binary_search_by_key(&part.start(), |known| known.start())
            .is_ok_and(|at| self.parts[at] == part)
    }

    /// Bytes of line text, placeholders included.
    pub(crate) fn size(&self) -> usize {
        self.size
    }

    /// The new message `i` enters as its own level-0 part.
    pub(crate) fn append(&mut self, i: u64, tree: &impl NodeTexts) {
        let part = Part { l: 0, i };
        self.size += line_text(part, tree).len();
        self.parts.push(part);
    }

    /// A level-0 part in the view was built: its line now counts its
    /// summary instead of the placeholder.
    pub(crate) fn part_built(&mut self, part: Part, tree: &impl NodeTexts) {
        if part.l == 0 && self.contains(part) {
            self.size = self.size - PLACEHOLDER.len() + line_text(part, tree).len();
        }
    }

    /// The first message whose view line is not built; `total` when every
    /// line is a summary.
    pub(crate) fn first_unbuilt(&self, total: u64, tree: &impl NodeTexts) -> u64 {
        self.parts
            .iter()
            .find(|part| tree.node_text(**part).is_none())
            .map_or(total, |part| part.start())
    }

    /// The leading lines a request that shows the history before message
    /// `end` keeps: those that start before it, a line that straddles it
    /// whole (the compiled core decides, `laws/thread.bend`).
    pub(crate) fn kept(&self, end: u64) -> &[Part] {
        if self.parts.last().is_none_or(|part| part.start() < end) {
            return &self.parts;
        }
        let starts: Vec<u64> = self.parts.iter().map(|part| part.start()).collect();
        let kept = eukhe_bend::rules::thread::history_lines(end, 0, &starts);
        &self.parts[..kept.min(self.parts.len())]
    }

    /// Whether every line [`View::kept`] keeps for `end` is a summary.
    pub(crate) fn settled(&self, end: u64, tree: &impl NodeTexts) -> bool {
        self.parts
            .iter()
            .take_while(|part| part.start() < end)
            .all(|part| tree.node_text(*part).is_some())
    }

    /// The agent's rendering ([`render_parts`]).
    pub(crate) fn render(&self, tree: &impl NodeTexts) -> String {
        render_parts(&self.parts, tree, VIEW_CEILING)
    }
}

/// A reader has no log fallback. Turns use [`render_with`] instead.
pub(crate) fn render_parts(parts: &[Part], tree: &impl NodeTexts, ceiling: usize) -> String {
    let Ok(text) = render_with(parts, tree, ceiling, |_| {
        Ok::<_, std::convert::Infallible>(PLACEHOLDER)
    });
    text
}

/// Keep every line that fits, reserving a full node for a missing summary
/// before any log reads. If the planner is behind, keep the newest half
/// budget in detail and cover the rest with larger aligned nodes. This
/// projection never changes the planner or writes a merge to the log.
pub(crate) fn render_with<S: AsRef<str>, E>(
    parts: &[Part],
    tree: &impl NodeTexts,
    ceiling: usize,
    fallback: impl Fn(u64) -> Result<S, E>,
) -> Result<String, E> {
    // At most two 20-digit u64s, '+', '|' and newline per line. A prefix
    // of any u64 length tiles with at most 64 powers of two.
    const HEADER: usize = 43;
    let mut bytes = "<chat>\n</chat>".len();
    let mut split = parts.len();
    for (at, &part) in parts.iter().enumerate().rev() {
        let digits = part.start().max(1).ilog10() + part.count().ilog10() + 2;
        bytes += digits as usize + 3 + tree.node_text(part).map_or(NODE, str::len);
        if bytes <= ceiling / 2 {
            split = at;
        }
        if bytes > ceiling {
            break;
        }
    }
    let mut out = String::with_capacity(bytes.min(ceiling));
    out.push_str("<chat>\n");
    let (mut old, recent) = parts.split_at(if bytes > ceiling { split } else { 0 });
    if let Some(last) = old.last() {
        // A parent built after this view was saved must not change its
        // rendering on replay. Sample only nodes belonging to the view.
        struct Visible<'a, T>(&'a [Part], &'a T);
        impl<T: NodeTexts> NodeTexts for Visible<'_, T> {
            fn node_text(&self, part: Part) -> Option<&str> {
                let at = self
                    .0
                    .binary_search_by_key(&part.start(), |p| p.start())
                    .ok()?;
                self.0[at].eq(&part).then(|| self.1.node_text(part))?
            }
        }
        let visible = Visible(old, tree);
        let end = last.end();
        let slot = (NODE + HEADER).min(ceiling / 2 / 64);
        let slots = (ceiling / 2 / slot) as u64;
        // Full blocks, then at most one smaller block per remaining bit.
        let mut level = 0;
        while (end >> level) + u64::from(level) > slots {
            level += 1;
        }
        while let Some(&first) = old.first() {
            let l = level.max(first.l).min((end - first.start()).ilog2());
            let part = Part {
                l,
                i: first.start() >> l,
            };
            write_line(&mut out, part, &visible, slot - HEADER, &fallback)?;
            old = &old[old.partition_point(|p| p.start() < part.end())..];
        }
    }
    for &part in recent {
        write_line(&mut out, part, tree, NODE, &fallback)?;
    }
    out.push_str("</chat>");
    Ok(out)
}

/// An unbuilt range shows a cue from each half, not an invented summary.
/// Follow the left edge to the largest available summary, or one original.
/// Thus even a completely stalled compactor costs at most two reads per line.
pub(crate) fn write_line<S: AsRef<str>, E>(
    out: &mut String,
    part: Part,
    tree: &impl NodeTexts,
    limit: usize,
    fallback: &impl Fn(u64) -> Result<S, E>,
) -> Result<(), E> {
    const GAP: &str = " … ";
    let _ = write!(out, "{}+{}|", part.start(), part.count());
    let cue = |out: &mut String, mut node: Part, bytes: usize| {
        let raw;
        let text = loop {
            if let Some(text) = tree.node_text(node) {
                break text;
            }
            if node.l == 0 {
                raw = fallback(node.i)?;
                break raw.as_ref();
            }
            node = node.children()[0];
        };
        let text = &text[..text.floor_char_boundary(bytes)];
        if text.contains(['\r', '\n']) {
            out.push_str(&flatten(text));
        } else {
            out.push_str(text);
        }
        Ok::<_, E>(())
    };
    if part.l > 0 && tree.node_text(part).is_none() {
        let [left, right] = part.children();
        let half = (limit - GAP.len()) / 2;
        cue(out, left, half)?;
        out.push_str(GAP);
        cue(out, right, half)?;
    } else {
        cue(out, part, limit)?;
    }
    out.push('\n');
    Ok(())
}

/// Whether `parts` tile `[0, end)` for some `end <= total`, oldest first,
/// each a real tree node (`start` a multiple of its count). Returns that
/// `end`, or `None` when they do not.
pub(crate) fn tiled_end(parts: &[Part], total: u64) -> Option<u64> {
    let mut end = 0u64;
    for part in parts {
        let count = 1u64.checked_shl(part.l).filter(|_| part.l < 63)?;
        let start = part.i.checked_mul(count)?;
        if start != end {
            return None;
        }
        end = start.checked_add(count).filter(|end| *end <= total)?;
    }
    Some(end)
}

/// A part's line text: its summary, or the placeholder.
pub(crate) fn line_text(part: Part, tree: &impl NodeTexts) -> &str {
    tree.node_text(part).unwrap_or(PLACEHOLDER)
}

/// Newlines (`\r\n`, `\n`, `\r`) as single spaces.
pub(crate) fn flatten(text: &str) -> String {
    text.replace("\r\n", " ").replace(['\n', '\r'], " ")
}

/// Cut a rendered view (`<chat>`, its lines, `</chat>`) after its last
/// whole block of [`BLOCK`] lines (§3.3): the first piece carries the cache
/// mark, the second holds the lines after it and the frame's end. A view
/// shorter than one block is one piece. The pieces concatenate back to
/// `text`.
pub(crate) fn pieces(text: &str) -> Vec<String> {
    let lines = text.matches('\n').count();
    // `<chat>\n` and the view lines end in a newline; `</chat>` does not.
    let blocks = lines.saturating_sub(1) / BLOCK;
    if blocks == 0 {
        return vec![text.to_string()];
    }
    let keep = 1 + blocks * BLOCK;
    let cut = text
        .match_indices('\n')
        .nth(keep - 1)
        .map_or(text.len(), |(at, _)| at + 1);
    vec![text[..cut].to_string(), text[cut..].to_string()]
}

/// The merge order, the sawtooth and the rendering are secured by the
/// Bend laws (`laws/optchat.bend`, `PROOF.bend`) of the planner this view
/// takes its lines from; these cover what the model leaves out.
#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[derive(Default)]
    struct Tree(HashMap<Part, String>);

    impl NodeTexts for Tree {
        fn node_text(&self, part: Part) -> Option<&str> {
            self.0.get(&part).map(String::as_str)
        }
    }

    impl Tree {
        fn build(&mut self, l: u32, i: u64, text: String) {
            self.0.insert(Part { l, i }, text);
        }
    }

    #[test]
    fn placeholders_count_until_built() {
        let mut tree = Tree::default();
        let mut view = View::default();
        view.append(0, &tree);
        assert_eq!(
            (
                view.size(),
                view.settled(1, &tree),
                view.settled(0, &tree),
                view.first_unbuilt(1, &tree),
                view.render(&tree)
            ),
            (
                PLACEHOLDER.len(),
                false,
                true,
                0,
                format!("<chat>\n0+1|{PLACEHOLDER}\n</chat>")
            )
        );
        tree.build(0, 0, "user: hi".to_string());
        view.part_built(Part { l: 0, i: 0 }, &tree);
        assert_eq!(
            (
                view.size(),
                view.settled(1, &tree),
                view.first_unbuilt(1, &tree)
            ),
            ("user: hi".len(), true, 1)
        );
    }

    /// A request keeps the lines that start before its end, a line that
    /// straddles the end whole; settled asks only about those.
    #[test]
    fn a_request_keeps_and_waits_for_the_lines_before_its_end() {
        let mut tree = Tree::default();
        tree.build(2, 0, "user: first four".to_string());
        let view = View::of(
            vec![
                Part { l: 2, i: 0 },
                Part { l: 0, i: 4 },
                Part { l: 0, i: 5 },
            ],
            &tree,
        );
        assert_eq!(
            (
                view.kept(0),
                view.kept(3),
                view.kept(5),
                view.settled(4, &tree),
                view.settled(5, &tree)
            ),
            (
                &[][..],
                &[Part { l: 2, i: 0 }][..],
                &[Part { l: 2, i: 0 }, Part { l: 0, i: 4 }][..],
                true,
                false
            )
        );
    }

    #[test]
    fn pieces_end_the_marked_piece_at_the_last_whole_block() {
        let view = |lines: usize| {
            let mut text = String::from("<chat>\n");
            for at in 0..lines {
                let _ = writeln!(text, "{at}+1|l{at}");
            }
            text.push_str("</chat>");
            text
        };
        assert_eq!(
            (pieces(&view(3)), pieces(&view(9)), pieces(&view(8))),
            (
                vec![view(3)],
                vec![
                    "<chat>\n0+1|l0\n1+1|l1\n2+1|l2\n3+1|l3\n4+1|l4\n5+1|l5\n6+1|l6\n7+1|l7\n"
                        .to_string(),
                    "8+1|l8\n</chat>".to_string()
                ],
                vec![
                    "<chat>\n0+1|l0\n1+1|l1\n2+1|l2\n3+1|l3\n4+1|l4\n5+1|l5\n6+1|l6\n7+1|l7\n"
                        .to_string(),
                    "</chat>".to_string()
                ]
            )
        );
    }

    /// A saved view must tile the log from message 0 with real tree nodes;
    /// it may stop short of `T` (messages logged after its last save).
    #[test]
    fn tiled_end_accepts_only_contiguous_tree_nodes() {
        let part = |l, i| Part { l, i };
        assert_eq!(
            [
                tiled_end(&[part(2, 0), part(1, 2), part(0, 6)], 9),
                tiled_end(&[], 3),
                tiled_end(&[part(1, 0), part(0, 3)], 9),
                tiled_end(&[part(1, 0), part(1, 1)], 3),
            ],
            [Some(7), Some(0), None, None]
        );
    }

    #[test]
    fn flatten_turns_every_newline_into_one_space() {
        assert_eq!(flatten("a\r\nb\nc\rd"), "a b c d");
    }
}
