use crate::render::text_shapes::TextShape;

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
  DotSlash = 143,
  ChainSeparator = 146,
  Heredoc = 147,
  PythonRun = 148,
  ShellRun = 149,
  NodeRun = 150,
  Mutation = 153,
  ImportLine = 154,
  Call = 156,
  PathAssign = 159,
  FileOp = 161,
  SubprocessString = 162,
  SubprocessList = 163,
  DefLine = 165,
  Decorator = 166,
  Compound = 167,
  Closers = 169,
  MethodCall = 171,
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
mod tests;
