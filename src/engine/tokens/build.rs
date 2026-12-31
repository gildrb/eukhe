#[path = "src/utok/compile.rs"]
mod compile;
#[path = "src/utok/index.rs"]
mod index;

use std::{env, fs, io, path::PathBuf};

fn main() -> io::Result<()> {
  let out = env::var_os("OUT_DIR")
    .map(PathBuf::from)
    .ok_or_else(|| io::Error::other("missing build output directory"))?;
  for name in [
    "cl100k_base",
    "deepseek3",
    "glm5",
    "jev_base",
    "jev_whole",
    "kimi_k2",
    "o200k_base",
    "qwen3",
  ] {
    let source = format!("data/{name}.bin.zst");
    println!("cargo:rerun-if-changed={source}");
    let data = fs::read(&source)?;
    let ranks = compile::build(&data)
      .map_err(|error| io::Error::new(error.kind(), format!("{source}: {error}")))?;
    fs::write(out.join(format!("{name}.ranks")), ranks)?;
  }
  Ok(())
}
