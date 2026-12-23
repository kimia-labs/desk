//! Desk contract: normalized data shapes (Rust → UI) and the `Venue` / `Signer` traits.
//!
//! Rules:
//! - JSON shapes mirror `client/src/model.ts` (camelCase fields, snake_case enum values).
//! - Display data (`Ticker`, `Book`, `Position`…) uses `f64`. Anything that becomes an order uses
//!   `Decimal` so rounding to tick/lot is exact.
//! - Venue crates depend on this crate only. They never see a secret key: they ask a `Signer`.

pub mod candles;
mod error;
mod hilo;
pub mod intents;
mod onchain;
mod order;
mod signer;
mod types;
mod venue;

pub use error::{Error, Result};
pub use hilo::{HILO_EVERY, HiLoCache, high_low};
pub use onchain::*;
pub use order::{
    OrderKind, OrderRequest, OrderResult, OrderSide, OrderStatus, Size, TimeInForce, TpSl,
    TwapRequest,
};
pub use rust_decimal::Decimal;
pub use signer::{Pubkey, SignPurpose, Signature, Signer};
pub use types::*; // includes OpenOrder
pub use venue::{Event, OnBook, SentStop, StopCheck, Subscription, Venue};
