use super::{classify, key, Class, Key};

#[test]
fn classifies_docs_attributes_comments_and_strings() {
  let lines = [
    "/// a doc",
    "#[derive(",
    "    Debug,",
    ")]",
    "// a comment",
    "",
    "fn a() {",
    "    let s = \"",
    "/// in a string",
    "\";",
    "    let r = r#\"",
    "#[not an attribute]",
    "\"#;",
    "}",
    "/**",
    " * a block doc",
    " */",
    "/* plain",
    "   still plain */",
    "#[test] fn b() {}",
    "    let c = '\"';",
  ];
  assert_eq!(
    classify(&lines),
    vec![
      Class::Doc,
      Class::Attr,
      Class::Attr,
      Class::Attr,
      Class::Gap,
      Class::Gap,
      Class::Code,
      Class::Code,
      Class::Code,
      Class::Code,
      Class::Code,
      Class::Code,
      Class::Code,
      Class::Code,
      Class::Doc,
      Class::Doc,
      Class::Doc,
      Class::Gap,
      Class::Gap,
      Class::Code,
      Class::Code,
    ]
  );
}

#[test]
fn keys_name_items_fields_and_impls() {
  let keys = [
    "pub(crate) async fn ensure(",
    "pub const fn new() -> Self {",
    "const MAX: u32 = 1;",
    "static mut COUNT: u32 = 0;",
    "    pub tag: String,",
    "    Busy { requests: u32 },",
    "impl<T> Shared for Arc<T> {",
    "extern \"C\" fn hook() {}",
  ]
  .map(key);
  let expected = [
    ("fn", "ensure"),
    ("fn", "new"),
    ("const", "MAX"),
    ("static", "COUNT"),
    ("", "tag"),
    ("", "Busy"),
    ("impl", "<T> Shared for Arc<T>"),
    ("fn", "hook"),
  ]
  .map(|(kind, name)| {
    Some(Key {
      kind,
      name: name.to_owned(),
    })
  });
  assert_eq!(keys, expected);
}
