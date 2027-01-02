use super::*;

fn doc(name: &str, text: &str) -> SearchDocument {
  SearchDocument {
    name: name.to_owned(),
    text: text.to_owned(),
  }
}

#[test]
fn tokenize_splits_camel_case_and_acronyms() {
  assert_eq!(
    tokenize("getHTTPResponseCode"),
    vec!["get", "http", "response", "code"]
  );
  assert_eq!(tokenize("mcp__docs__search"), vec!["mcp", "docs", "search"]);
  assert_eq!(tokenize("parseJSON2XML"), vec!["parse", "json2", "xml"]);
}

#[test]
fn tokenize_preserves_unicode_short_terms_and_suffixes() {
  assert_eq!(
    tokenize("A is IT 状态 ÜberHTTPÄnderung статус status queries boxes"),
    [
      "a",
      "is",
      "it",
      "状态",
      "über",
      "http",
      "änderung",
      "статус",
      "status",
      "queries",
      "boxes"
    ]
  );
}

#[test]
fn rank_prefers_exact_terms_and_abstains_on_ambiguous_prefixes() -> Result<(), eukhe_bend::Error> {
  let documents = [
    doc("short", "in 状态"),
    doc("long", "index 状态码"),
    doc("other", "input"),
  ];
  assert_eq!(rank_documents("in 状态", &documents, 3)?, ["short"]);
  assert_eq!(rank_documents("i", &documents, 3)?, Vec::<String>::new());
  assert_eq!(rank_documents("ind", &documents, 3)?, ["long"]);
  Ok(())
}

#[test]
fn rank_orders_by_score() -> Result<(), eukhe_bend::Error> {
  let documents = vec![
    doc("write", "write file"),
    doc("read", "read file contents"),
    doc("search", "search issues"),
  ];
  assert_eq!(
    rank_documents("read the file", &documents, 10)?,
    vec!["read", "write"]
  );
  assert_eq!(
    rank_documents("read the file", &documents, 1)?,
    vec!["read"]
  );
  Ok(())
}

#[test]
fn matching_prefixes_do_not_multiply_a_terms_score() -> Result<(), eukhe_bend::Error> {
  let documents = [doc("first", "status"), doc("second", "issues")];
  assert_eq!(
    rank_documents("status issue issues issue", &documents, 2)?,
    ["first", "second"]
  );
  Ok(())
}

#[test]
fn rank_ties_keep_document_order() -> Result<(), eukhe_bend::Error> {
  let documents = vec![doc("b", "list issues"), doc("a", "list issues")];
  assert_eq!(rank_documents("issue", &documents, 5)?, vec!["b", "a"]);
  Ok(())
}

#[test]
fn rank_empty_cases() -> Result<(), eukhe_bend::Error> {
  let documents = vec![doc("a", "list issues")];
  let no_matches = Vec::<String>::new();
  assert_eq!(rank_documents("?!", &documents, 5)?, no_matches);
  assert_eq!(rank_documents("issue", &[], 5)?, no_matches);
  assert_eq!(rank_documents("issue", &documents, 0)?, no_matches);
  assert_eq!(rank_documents("nothing", &documents, 5)?, no_matches);
  Ok(())
}
