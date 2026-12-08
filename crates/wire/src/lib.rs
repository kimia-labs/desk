//! Desk stream protocol, shared by the desktop app (Tauri channel) and desk-server (WebSocket).
//!
//! - A client sends its full desired set of [`Sub`]s; the producer diffs it.
//! - It receives JSON arrays of [`StreamEvent`], one array per [`BATCH_EVERY`] tick, built by
//!   [`Batch`] (latest-wins per snapshot key, causal order kept).

mod batch;
mod error;
mod event;
mod sub;

use std::time::Duration;

pub use batch::Batch;
pub use error::{ErrorDto, ErrorKind};
pub use event::{BookUpdate, CandleUpdate, StatusUpdate, StreamEvent, TradesUpdate};
pub use sub::{BookVenue, Merged, Sub};

/// Stream events go out at most this often, one message per chunk.
pub const BATCH_EVERY: Duration = Duration::from_millis(50);

/// Merged-book `marketId` prefix: "merged:{symbol}".
pub const MERGED_PREFIX: &str = "merged";
