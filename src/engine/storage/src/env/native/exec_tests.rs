use super::*;

#[test]
fn js_number_formats_like_javascript() {
  assert_eq!(js_number(2_147_483.647), "2147483.647");
  assert_eq!(js_number(0.01), "0.01");
  assert_eq!(js_number(5.0), "5");
  assert_eq!(js_number(1e-7), "1e-7");
  assert_eq!(js_number(1.5e-7), "1.5e-7");
  assert_eq!(js_number(0.000_001), "0.000001");
  assert_eq!(js_number(1e21), "1e+21");
  assert_eq!(
    js_number(123_456_789_012_345_680_000.0),
    "123456789012345680000"
  );
  assert_eq!(js_number(-0.5), "-0.5");
}

#[test]
fn legacy_wsl_bash_paths_use_stdin_transport() {
  assert!(is_legacy_wsl_bash_path("C:\\Windows\\System32\\bash.exe"));
  assert!(is_legacy_wsl_bash_path("c:/windows/sysnative/bash.exe"));
  assert!(!is_legacy_wsl_bash_path(
    "C:\\Program Files\\Git\\bin\\bash.exe"
  ));
  assert!(!is_legacy_wsl_bash_path("/bin/bash"));
}
