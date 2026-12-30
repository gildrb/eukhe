mod commit;
mod diff;
mod diff_string;
mod documents;
mod error;
mod gate;
mod glob;
mod grep;
mod hashline;
mod notice;
mod path;
mod path_tree;
mod read;
mod rebase;
mod scope;
mod seen_log;
mod store;
#[cfg(test)]
mod testing;
pub mod text;
mod url;
mod write;

pub use documents::Documents;
pub use error::{EditError, EditResult};
pub use gate::{Access, AccessGate, AccessRefusal};
pub use glob::{GlobError, GlobMatch, GlobOutput, GlobRequest};
pub use grep::{ContextLine, GrepAccount, GrepError, GrepFile, GrepMatch, GrepOutput, GrepRequest};
pub use hashline::{
  apply_hashline, section_digests, section_paths, Basis, EditWriter, FileChange, FileOutcome,
  HashlineOptions, HashlineOutcome, HashlineParseError, Published, WriteOp, WriteRequest,
  HASHLINE_DESCRIPTION,
};
pub use notice::{Notice, NoticeKind, Omitted, Severity, Unit};
pub use path::{lexical_normalize, resolve};
pub use read::{
  display_path, DirEntry, FileView, ImageFormat, ImageView, LineSpan, ReadContent, ReadError,
  ReadView, Row, SelectorError,
};
pub use seen_log::{SeenJournal, SeenRecord};
pub use store::{
  file_hash, payload_hash, seen_lines_from_body, Clipboard, EditStore, Snapshot, DEFAULT_MAX_PATHS,
  DEFAULT_MAX_TOTAL_BYTES, DEFAULT_MAX_VERSIONS_PER_PATH, MAX_SNAPSHOT_FILE_BYTES, NOOP_HARD_LIMIT,
};
pub use url::{Located, Remote, Scheme, Url, UrlError};
pub use write::{
  Change, Unwitnessed, Witness, WriteDisposition, WriteError, WriteOutcome, WriteRefusal,
};
