use super::*;

#[test]
fn token_count_formats() {
  assert_eq!(format_token_count(100), "100");
  assert_eq!(format_token_count(128_000), "128K");
  assert_eq!(format_token_count(163_840), "163.8K");
  assert_eq!(format_token_count(1_310_720), "1.3M");
  assert_eq!(format_token_count(1_000_000), "1M");
  assert_eq!(format_token_count(4_000), "4K");
}
