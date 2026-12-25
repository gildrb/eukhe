/// The tasks carry the 512-dash ruler and their input whole; a merge's
/// lines are flattened.
#[test]
fn tasks_carry_the_ruler_and_the_whole_input() {
  let ruler = "-".repeat(512);
  assert_eq!(
            (
                super::compress_task(7, "user: x\ny"),
                super::merge_task("40+4", "44+4", (40, 47), ("a\nb", "c\r\nd")),
            ),
            (
                format!("Compaction: compress message 7 into one line of at most 512 bytes\n(about 70 words), the length of this ruler:\n{ruler}\n<input>\nuser: x\ny\n</input>"),
                format!("Compaction: merge lines 40+4 and 44+4, adjacent, into one line of at most\n512 bytes (about 70 words), the length of this ruler:\n{ruler}\n<chat> may hold their messages, 40 to 47, in more detail: take details\nof them from there too.\n<input>\na b\nc d\n</input>"),
            )
        );
}
