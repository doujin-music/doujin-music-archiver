mod archive;
pub mod bangumi;
pub mod cache;
pub mod lyrics;
pub mod models;
pub mod providers;
pub mod releases;
pub mod server;
pub mod sync;

// Keep the existing crate paths available to CLI and library consumers.
pub use archive::{cue, encoding, executor, planner, resolver, scanner};
pub use lyrics::sync as lyric_sync;
pub use sync::{incremental, vocadb_import};
