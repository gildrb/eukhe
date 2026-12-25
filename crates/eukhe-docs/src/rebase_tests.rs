use super::*;

/// Examples from the byte rebase's tests, one word per line (the rule
/// now works on lines; `laws/rebase.bend` `rebase_example` holds them
/// as ids).
#[test]
fn stale_edits_land_or_are_refused_whole() {
  assert_eq!(
    [
      rebase_content(
        "alpha\nbeta\ngamma\n",
        "ALPHA\nbeta\ngamma\n",
        "alpha\nbeta\nGAMMA\n"
      ),
      rebase_content(
        "alpha\nbeta\ngamma\n",
        "alpha\nBETA\ngamma\n",
        "alpha\nxx\ngamma\n"
      ),
      rebase_content("left\nright\n", "left\nA\nright\n", "left\nB\nright\n"),
      rebase_content(
        "remove\nkeep\ntarget\n",
        "keep\ntarget\n",
        "remove\nkeep\nTARGET\n"
      ),
      rebase_content("a\na\na\na\n", "a\na\na\na\na\n", "a\nZ\na\na\n"),
      rebase_content(
        "fn a() {}\nfn b() {}\nfn c() {}\n",
        "fn a() { 1 }\nfn b() {}\nfn c() {}\n",
        "fn a() {}\nfn b() {}\nfn c() { 3 }\n",
      ),
    ],
    [
      Ok("ALPHA\nbeta\nGAMMA\n".to_owned()),
      Err(RebaseConflict {
        refusal: Refusal::Moved { edit: 0 }
      }),
      Err(RebaseConflict {
        refusal: Refusal::Moved { edit: 0 }
      }),
      Ok("keep\nTARGET\n".to_owned()),
      Err(RebaseConflict {
        refusal: Refusal::Ambiguous { edit: 0 }
      }),
      Ok("fn a() { 1 }\nfn b() {}\nfn c() { 3 }\n".to_owned()),
    ]
  );
}

/// A line without its final `\n` is another line than the one with it.
#[test]
fn a_missing_final_newline_is_its_own_line() {
  assert_eq!(
    rebase_content("a\nb", "a\nb\nc\n", "A\nb"),
    Ok("A\nb\nc\n".to_owned())
  );
}
