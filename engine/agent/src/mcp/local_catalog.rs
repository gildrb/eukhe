use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::catalog_schema::{
  CatalogEntryError, McpServiceEntry, ProvenanceSource, VerificationStatus,
};

pub const MAX_LOCAL_CATALOG_BYTES: u64 = 256 * 1024;
pub const MAX_LOCAL_CATALOG_ENTRIES: usize = 50;
const READ_CHUNK: usize = 64 * 1024;

#[derive(Debug, Clone, Default)]
pub struct LocalCatalogLoadResult {
  pub entries: Vec<McpServiceEntry>,
  pub path: Option<PathBuf>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LocalCatalogFile {
  version: u8,
  entries: Vec<McpServiceEntry>,
}

#[derive(Debug, thiserror::Error)]
pub enum LocalCatalogError {
  #[error(
        "Local service source {} is not a regular file; directories, FIFOs and devices are refused",
        path.display()
    )]
  NotRegularFile { path: PathBuf },
  #[error("Local service source {} could not be read", path.display())]
  Read {
    path: PathBuf,
    #[source]
    source: std::io::Error,
  },
  #[error("Local service source {} exceeds the maximum of {max_bytes} bytes", path.display())]
  TooLarge { path: PathBuf, max_bytes: u64 },
  #[error(
        "Local service source {} is not valid JSON (parse error near line {line} column {column})",
        path.display()
    )]
  Json {
    path: PathBuf,
    line: usize,
    column: usize,
  },
  #[error("Local service source {} has an unsupported version; expected 1", path.display())]
  UnsupportedVersion { path: PathBuf },
  #[error(
        "Local service source {} has {count} entries; the maximum is {MAX_LOCAL_CATALOG_ENTRIES}",
        path.display()
    )]
  TooManyEntries { path: PathBuf, count: usize },
  #[error("Local service source {}, entry {index}{fault}", path.display())]
  Entry {
    path: PathBuf,
    index: usize,
    #[source]
    fault: LocalEntryFault,
  },
}

#[derive(Debug, thiserror::Error)]
pub enum LocalEntryFault {
  #[error(": {0}")]
  Invalid(#[source] CatalogEntryError),
  #[error(" ({id}): local entries may only carry provenance source \"user\"")]
  ForeignProvenance { id: String },
  #[error(" ({id}): local entries cannot claim legacyBuiltin; it marks the built-in services")]
  LegacyBuiltin { id: String },
  #[error(" ({id}): local entries cannot claim \"{status}\"; local sources are always unverified")]
  Verified { id: String, status: &'static str },
  #[error(
    " ({id}): local entries cannot claim setup.readiness; only the built-in services carry it"
  )]
  Readiness { id: String },
  #[error(": duplicate local id \"{id}\"")]
  Duplicate { id: String },
  #[error(
        ": id \"{id}\" collides with the built-in service \"{label}\"; local sources cannot shadow or rebind built-ins -- pick another id"
    )]
  Reserved { id: String, label: String },
}

pub fn load_local_service_catalog(
  path: &Path,
  reserved: &HashMap<String, String>,
) -> Result<LocalCatalogLoadResult, LocalCatalogError> {
  let Ok(metadata) = std::fs::metadata(path) else {
    return Ok(LocalCatalogLoadResult::default());
  };
  if !metadata.is_file() {
    return Err(LocalCatalogError::NotRegularFile {
      path: path.to_path_buf(),
    });
  }
  let bytes = read_bounded(path, MAX_LOCAL_CATALOG_BYTES)?;
  let file: LocalCatalogFile =
    serde_json::from_slice(&bytes).map_err(|error| LocalCatalogError::Json {
      path: path.to_path_buf(),
      line: error.line(),
      column: error.column(),
    })?;
  if file.version != 1 {
    return Err(LocalCatalogError::UnsupportedVersion {
      path: path.to_path_buf(),
    });
  }
  if file.entries.len() > MAX_LOCAL_CATALOG_ENTRIES {
    return Err(LocalCatalogError::TooManyEntries {
      path: path.to_path_buf(),
      count: file.entries.len(),
    });
  }
  let mut entries = Vec::with_capacity(file.entries.len());
  let mut seen_local = std::collections::HashSet::new();
  for (index, entry) in file.entries.iter().enumerate() {
    let refuse = |fault| {
      Err(LocalCatalogError::Entry {
        path: path.to_path_buf(),
        index,
        fault,
      })
    };
    if let Err(error) = entry.validate() {
      return refuse(LocalEntryFault::Invalid(error));
    }
    let id = entry.server.clone();
    if entry
      .provenance
      .iter()
      .any(|prov| prov.source != ProvenanceSource::User)
    {
      return refuse(LocalEntryFault::ForeignProvenance { id });
    }
    if entry.legacy_builtin {
      return refuse(LocalEntryFault::LegacyBuiltin { id });
    }
    if entry.verification.status != VerificationStatus::Unverified {
      return refuse(LocalEntryFault::Verified {
        id,
        status: "metadata-reviewed",
      });
    }
    if entry.setup.readiness.is_some() {
      return refuse(LocalEntryFault::Readiness { id });
    }
    if !seen_local.insert(id.clone()) {
      return refuse(LocalEntryFault::Duplicate { id });
    }
    if let Some(label) = reserved.get(&id) {
      return refuse(LocalEntryFault::Reserved {
        id,
        label: label.clone(),
      });
    }
    entries.push(entry.clone());
  }
  Ok(LocalCatalogLoadResult {
    entries,
    path: Some(path.to_path_buf()),
  })
}

fn read_bounded(path: &Path, max_bytes: u64) -> Result<Vec<u8>, LocalCatalogError> {
  use std::io::Read;
  let unreadable = |source| LocalCatalogError::Read {
    path: path.to_path_buf(),
    source,
  };
  let file = std::fs::File::open(path).map_err(unreadable)?;
  let mut reader = std::io::BufReader::new(file);
  let mut chunks: Vec<u8> = Vec::new();
  let mut total: u64 = 0;
  loop {
    let mut chunk = vec![0u8; READ_CHUNK];
    let read = reader.read(&mut chunk).map_err(unreadable)?;
    if read == 0 {
      break;
    }
    total += read as u64;
    if total > max_bytes {
      return Err(LocalCatalogError::TooLarge {
        path: path.to_path_buf(),
        max_bytes,
      });
    }
    chunk.truncate(read);
    chunks.extend_from_slice(&chunk);
  }
  Ok(chunks)
}
