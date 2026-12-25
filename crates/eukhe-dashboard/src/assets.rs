/// One embedded file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Asset {
  /// The path under `web/`, `/`-separated.
  pub(crate) path: &'static str,
  pub(crate) content_type: &'static str,
  /// The quoted entity tag: a hash of the path and the bytes.
  pub(crate) etag: &'static str,
  pub(crate) body: &'static [u8],
}

include!(concat!(env!("OUT_DIR"), "/web_assets.rs"));

/// The file a request path names. The app may sit under a path prefix
/// (a forwarder that mounts it at `/eukhe/`), and every page refers to
/// its files relatively, so the longest embedded path that ends the
/// request path at a segment boundary decides (`/eukhe/js/pages/turn.js`
/// is `js/pages/turn.js`, never `js/turn.js`). A path that ends in `/`
/// names `index.html`.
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
