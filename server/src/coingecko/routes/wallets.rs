//! Wallet holdings and all-time PnL. Addresses stay out of logs: spans carry the route
//! template only (see `gateway::router`).

use axum::extract::{Path, State};
use desk_model::{WalletHolding, WalletHoldings, WalletPnl, WalletTokenPnl};

use super::{Cg, Reply, cached, on, require};
use crate::coingecko::dto::{WalletBalancesAttrs, WalletBalancesDoc, WalletPnlAttrs, WalletPnlDoc};
use crate::coingecko::limit::Class;
use crate::coingecko::valid;

const NETWORK: (&str, &str) = ("networks", "solana");

pub async fn holdings(State(cg): State<Cg>, Path(address): Path<String>) -> Reply {
    let cg = on(&cg)?;
    require(valid::address(&address), "wallet")?;
    let fetch = async {
        let path = ["onchain", "wallets", &address, "balances"];
        let query = [(NETWORK.0, NETWORK.1.to_owned())];
        let doc: WalletBalancesDoc = cg.client.get(&path, &query, Class::Interactive).await?;
        Ok(to_holdings(doc.data.attributes))
    };
    cached(cg, format!("holdings:{address}"), fetch).await
}

pub async fn pnl(State(cg): State<Cg>, Path(address): Path<String>) -> Reply {
    let cg = on(&cg)?;
    require(valid::address(&address), "wallet")?;
    let fetch = async {
        let path = ["onchain", "wallets", &address, "pnl"];
        let query = [(NETWORK.0, NETWORK.1.to_owned())];
        let doc: WalletPnlDoc = cg.client.get(&path, &query, Class::Interactive).await?;
        Ok(to_pnl(doc.data.attributes))
    };
    cached(cg, format!("pnl:{address}"), fetch).await
}

fn to_holdings(w: WalletBalancesAttrs) -> WalletHoldings {
    let rows = w
        .balances
        .into_iter()
        .filter(|b| b.network == NETWORK.1)
        .map(|b| WalletHolding {
            mint: b.address,
            symbol: b.symbol,
            name: b.name,
            amount: b.balance.unwrap_or(0.0),
            price_usd: b.price_usd,
            value_usd: b.value_usd,
        })
        .collect();
    WalletHoldings {
        total_value_usd: w.total_value_usd,
        rows,
    }
}

fn to_pnl(p: WalletPnlAttrs) -> WalletPnl {
    let tokens = p
        .token_stats
        .into_iter()
        .filter(|t| t.network == NETWORK.1)
        .map(|t| WalletTokenPnl {
            mint: t.address,
            symbol: t.symbol,
            realized_usd: t.realized_pnl_usd.unwrap_or(0.0),
            unrealized_usd: t.unrealized_pnl_usd.unwrap_or(0.0),
            avg_buy_usd: t.average_buy_price_usd,
            avg_sell_usd: t.average_sell_price_usd,
            bought_usd: t.total_buy_usd.unwrap_or(0.0),
            sold_usd: t.total_sell_usd.unwrap_or(0.0),
            buys: u32::try_from(t.total_buy_count).unwrap_or(u32::MAX),
            sells: u32::try_from(t.total_sell_count).unwrap_or(u32::MAX),
        })
        .collect();
    WalletPnl {
        address: p.wallet_address,
        realized_usd: p.total_realized_pnl_usd.unwrap_or(0.0),
        unrealized_usd: p.total_unrealized_pnl_usd.unwrap_or(0.0),
        tokens,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coingecko::dto::tests::fixture;

    #[test]
    fn maps_holdings_and_pnl() {
        let holdings = to_holdings(
            fixture::<WalletBalancesDoc>("wallet_balances")
                .data
                .attributes,
        );
        assert!(holdings.rows.iter().any(|r| r.symbol == "SOL"));
        let pnl = to_pnl(fixture::<WalletPnlDoc>("wallet_pnl").data.attributes);
        assert!(pnl.realized_usd > 0.0);
        assert_eq!(
            pnl.tokens[0].unrealized_usd, 0.0,
            "null upstream reads as 0"
        );
    }
}
