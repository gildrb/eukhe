use super::*;

#[test]
fn rendered_summary_wraps_the_text_and_the_file_lists() {
  let summary = CompactionSummary {
    summary: "The story so far.".to_owned(),
    read_files: vec!["/a.rs".to_owned()],
    modified_files: Vec::new(),
  };
  assert_eq!(
            rendered_summary(&summary),
            format!(
                "{COMPACTION_SUMMARY_PREFIX}The story so far.\n\n<read-files>\n/a.rs\n</read-files>{COMPACTION_SUMMARY_SUFFIX}"
            )
        );
}
