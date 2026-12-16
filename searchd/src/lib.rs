//! Windows NTFS filename search daemon (Everything / UltraSearch style).
//!
//! * [`protocol`] — JSON-line wire types shared by daemon and clients.
//! * [`index`] — in-memory MFT/USN index and query engine (platform-neutral).
//! * `usn`, `win`, `daemon`, `client` — Windows-only implementation behind
//!   `cfg(windows)`.

pub mod index;
pub mod protocol;

#[cfg(windows)]
pub mod client;
#[cfg(windows)]
pub mod daemon;
#[cfg(windows)]
pub mod usn;
#[cfg(windows)]
pub mod win;

#[cfg(windows)]
pub use client::{ensure_daemon, search, send_request, status};
#[cfg(windows)]
pub use protocol::{DEFAULT_PIPE_NAME, SearchQuery};
