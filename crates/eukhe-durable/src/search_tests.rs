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
  assert_eq!(tokenize("mcp__docs__search"), vec!["mcp", "doc", "search"]);
  assert_eq!(tokenize("parseJSON2XML"), vec!["parse", "json2", "xml"]);
}

#[test]
fn tokenize_drops_stop_words_and_stems() {
  assert_eq!(
    tokenize("Search the issues and matches, queries, boxes, class"),
    vec!["search", "issue", "match", "query", "box", "class"]
  );
  assert_eq!(tokenize("is it a"), Vec::<String>::new());
}

#[test]
fn rank_orders_by_score() {
  let documents = vec![
    doc("write", "write file"),
    doc("read", "read file contents"),
    doc("search", "search issues"),
  ];
  assert_eq!(
    rank_documents("read the file", &documents, 10),
    vec!["read", "write"]
  );
  assert_eq!(rank_documents("read the file", &documents, 1), vec!["read"]);
}

#[test]
fn rank_ties_keep_document_order() {
  let documents = vec![doc("b", "list issues"), doc("a", "list issues")];
  assert_eq!(rank_documents("issue", &documents, 5), vec!["b", "a"]);
}

#[test]
fn rank_empty_cases() {
  let documents = vec![doc("a", "list issues")];
  assert_eq!(rank_documents("the", &documents, 5), Vec::<String>::new());
  assert_eq!(rank_documents("issue", &[], 5), Vec::<String>::new());
  assert_eq!(rank_documents("issue", &documents, 0), Vec::<String>::new());
  assert_eq!(
    rank_documents("nothing", &documents, 5),
    Vec::<String>::new()
  );
}
