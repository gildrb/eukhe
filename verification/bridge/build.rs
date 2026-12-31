use std::path::PathBuf;

fn main() {
  println!("cargo:rerun-if-changed=c/shim.c");
  println!("cargo:rerun-if-changed=c/core.c");
  let mut build = cc::Build::new();
  let opt_level = if std::env::var_os("EUKHE_BAZEL").is_some()
    || std::env::var("PROFILE").as_deref() == Ok("release")
  {
    std::env::var("OPT_LEVEL")
      .ok()
      .and_then(|value| value.parse::<u32>().ok())
      .map_or(2, |value| value.min(2))
  } else {
    2
  };
  build
    .file("c/shim.c")
    .include("c")
    .std("gnu11")
    .opt_level(opt_level);
  if !musttail() && !explicit_cc() {
    build.compiler("clang");
  }
  build.compile("eukhe_bend");
}

fn musttail() -> bool {
  let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
  let probe = out.join("musttail_probe.c");
  std::fs::write(
        &probe,
        "int eukhe_bend_probe_f(int x);\n\
         int eukhe_bend_probe_g(int x) { __attribute__((musttail)) return eukhe_bend_probe_f(x); }\n",
    )
    .expect("write the musttail probe");
  cc::Build::new()
    .file(&probe)
    .std("gnu11")
    .cargo_metadata(false)
    .warnings(false)
    .try_compile("eukhe_bend_musttail_probe")
    .is_ok()
}

fn explicit_cc() -> bool {
  let target = std::env::var("TARGET").unwrap_or_default();
  [
    "CC".to_owned(),
    "TARGET_CC".to_owned(),
    format!("CC_{target}"),
    format!("CC_{}", target.replace('-', "_")),
  ]
  .iter()
  .any(|key| std::env::var_os(key).is_some())
}
