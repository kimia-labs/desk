//! `solana` venue streams: CoinGecko socket for a capped few, REST polling for the rest.

#[cfg_attr(not(test), expect(dead_code, reason = "stream socket, increment 16"))]
mod plan;
