//! Read-only audio evidence. Catalog identity and local file evidence stay separate.
mod cue;
pub(super) mod dsd;
mod probe;
mod types;

pub use cue::parse_cue_file;
pub(super) use probe::embedded_lyrics;
pub use probe::{probe, PARSER_VERSION};
pub use types::*;
