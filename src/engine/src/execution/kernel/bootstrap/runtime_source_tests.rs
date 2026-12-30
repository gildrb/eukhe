use super::*;

#[test]
fn missing_runtime_source_is_a_hard_error() -> anyhow::Result<()> {
  // Regression: no local runtime used to fall back to installing the
  // bare `eukhe-runtime` name from PyPI (an unclaimed name).
  let temp = tempfile::tempdir()?;
  let packaged = temp.path().join("rlm");
  let checkout = temp.path().join("checkout/src/runtime/kernel");
  std::fs::create_dir_all(&packaged)?;
  let error = select_runtime_source_dir(&[packaged.clone(), checkout.clone()])
    .expect_err("no runtime source must not resolve");
  assert_eq!(
    error.to_string(),
    format!(
      "the rlm kernel runtime directory was not found (looked in: {}, {}); \
                 reinstall eukhe so rlm/ ships beside the binary, or set \
                 EUKHE_PACKAGE_DIR to the directory that contains it",
      packaged.display(),
      checkout.display()
    )
  );
  Ok(())
}
