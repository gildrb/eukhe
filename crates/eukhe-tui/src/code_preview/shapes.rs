use crate::text_shapes::TextShape;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum PreviewShape {
  WhitespaceRun = 130,
  Blob = 131,
  SecretQuoted = 132,
  SecretBare = 133,
  Authorization = 134,
  SkKey = 135,
  LongString = 136,
  Magic = 137,
  CdPrefix = 138,
  Comment = 139,
  SetLine = 140,
  EnvLine = 141,
  ShellWord = 142,
  DotSlash = 143,
  VitestCli = 144,
  BinPrefix = 145,
  ChainSeparator = 146,
  Heredoc = 147,
  PythonRun = 148,
  ShellRun = 149,
  NodeRun = 150,
  CatWrite = 151,
  ApplyPatch = 152,
  Mutation = 153,
  ImportLine = 154,
  Indent = 155,
  Call = 156,
  LowCall = 157,
  PrintCall = 158,
  PathAssign = 159,
  StringAssign = 160,
  FileOp = 161,
  SubprocessString = 162,
  SubprocessList = 163,
  Quoted = 164,
  DefLine = 165,
  Decorator = 166,
  Compound = 167,
  Closers = 169,
  MainGuard = 170,
  MethodCall = 171,
  ValueAssign = 172,
  CallAssign = 173,
  BashCall = 174,
  Semicolon = 175,
  BashMagic = 176,
}

impl TextShape for PreviewShape {
  fn id(self) -> u32 {
    self as u32
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn replace_all_expands_captures() {
    let text = "api_token = \"abc\" x secret_key='d'";
    assert_eq!(
      PreviewShape::SecretQuoted.replace_all(text, "$1=<redacted>"),
      "api_token=<redacted> x secret_key=<redacted>"
    );
  }

  #[test]
  fn spans_land_after_multibyte_chars() {
    assert_eq!(
      PreviewShape::ChainSeparator.split("é && ü; x"),
      vec!["é", "ü", "x"]
    );
  }
}
