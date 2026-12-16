use super::{Crown, Dir, Status};

const CROWN: &str = r#"{
  "tree": {
    "kind": "split",
    "info": {"status":"running","scope":[true],"limit":{"kind":"value","value":8},"spent":2,"deadline":{"kind":"unlimited"},"patch":[null,7]},
    "own": [true, false],
    "left": {"kind":"leaf","info":{"status":"finished","scope":[false],"limit":{"kind":"unlimited"},"spent":3,"deadline":{"kind":"value","value":1000},"patch":[4]}},
    "right": {"kind":"leaf","info":{"status":"failed","scope":[true,false],"limit":{"kind":"value","value":5},"spent":5,"deadline":{"kind":"unlimited"},"patch":[]}}
  },
  "helps": [{"at":["right"],"status":"cancelled","limit":{"kind":"unlimited"},"spent":1,"deadline":{"kind":"value","value":2000}}]
}"#;

#[test]
fn crown_serde_format_and_paths() -> Result<(), serde_json::Error> {
    let value: serde_json::Value = serde_json::from_str(CROWN)?;
    let crown: Crown = serde_json::from_value(value.clone())?;
    assert_eq!(serde_json::to_value(&crown)?, value);

    assert_eq!(
        crown.tree.at(&[Dir::Left]).map(|node| node.info().status),
        Some(Status::Finished)
    );
    assert_eq!(
        crown.tree.at(&[Dir::Right]).map(|node| node.info().status),
        Some(Status::Failed)
    );
    assert_eq!(crown.helps[0].at, [Dir::Right]);
    assert_eq!(crown.helps[0].status, Status::Cancelled);
    Ok(())
}

#[test]
fn crown_leaf_requires_tuple_info() {
    let missing_info = r#"{"tree":{"kind":"leaf"},"helps":[]}"#;
    assert!(serde_json::from_str::<Crown>(missing_info).is_err());
}
