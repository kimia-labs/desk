//! Read-only Polymarket market data. No keys, no signing, never places orders.
//!
//! - [`Gamma`]: market metadata (token ids, tick, min size, resolution). CDN-cached ~300s,
//!   so never use it for live prices.
//! - [`Clob`]: books, midpoints, best bid/ask, midpoint price history.
//! - [`market_stream`]: market WebSocket, keeps local books, emits [`WsEvent`]s.
//!
//! Prices are 0..1 per outcome token; sizes are shares.

mod book;
mod clob;
#[cfg(test)]
mod fake;
mod gamma;
mod http;
mod ws;

pub use book::{Book, Level};
pub use clob::{CLOB_URL, Clob};
pub use gamma::{GAMMA_URL, Gamma, GammaMarket};
pub use ws::{MAX_IDS, WS_URL, WsEvent, market_stream};
