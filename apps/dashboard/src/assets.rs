#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Asset {
  pub(crate) path: &'static str,
  pub(crate) content_type: &'static str,
  pub(crate) etag: &'static str,
  pub(crate) body: &'static [u8],
}

include!(concat!(env!("OUT_DIR"), "/web_assets.rs"));

pub(crate) fn lookup(path: &str) -> Option<Asset> {
  let path = if path.ends_with('/') {
    "/index.html"
  } else {
    path
  };
  FILES
    .iter()
    .filter(|asset| {
      path
        .strip_suffix(asset.path)
        .is_some_and(|prefix| prefix.ends_with('/'))
    })
    .max_by_key(|asset| asset.path.len())
    .copied()
}

#[cfg(test)]
#[path = "assets_tests.rs"]
mod tests;
