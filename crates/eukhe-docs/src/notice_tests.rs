use super::*;

#[test]
fn renders_the_omp_diag_shape() {
  let notice = Notice {
    continuation: Some("skip=20".to_owned()),
    omitted: Some(Omitted {
      count: 3,
      unit: Unit::Files,
    }),
    ..Notice::info(NoticeKind::Pagination, "files 1-20 of 23".to_owned())
  };
  assert_eq!(
    notice.to_string(),
    r#"<diag severity="info" kind="pagination" continuation="skip=20" omitted="3 files">files 1-20 of 23</diag>"#
  );
  assert_eq!(
    Notice::warn(NoticeKind::MissingPaths, "gone".to_owned()).to_string(),
    r#"<diag severity="warn" kind="missing_paths">gone</diag>"#
  );
}
