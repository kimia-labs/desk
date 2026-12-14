//! Search, CoinGecko coins, token overview and token pools.

use axum::Json;
use axum::extract::{Path, State};
use desk_model::{CoinRef, TokenOverview};
use serde::Deserialize;

use super::{Cg, Q, Reply, cached, on, require};
use crate::coingecko::dto::Coin;
use crate::coingecko::limit::Class;
use crate::coingecko::{pools, valid};
use crate::gateway::ApiError;

#[derive(Deserialize)]
pub struct SearchQuery {
    q: String,
}

pub async fn search(State(cg): State<Cg>, q: Q<SearchQuery>) -> Reply {
    let cg = on(&cg)?;
    let q = q?.0.q;
    require(valid::query(&q), "query")?;
    let fetch = pools::search(&cg.client, &q, Class::Interactive);
    cached(cg, format!("search:{q}"), fetch).await
}

pub async fn coin(State(cg): State<Cg>, Path(id): Path<String>) -> Reply {
    let cg = on(&cg)?;
    require(valid::id(&id), "coin id")?;
    let fetch = async {
        let query = [
            "localization",
            "tickers",
            "market_data",
            "community_data",
            "developer_data",
        ]
        .map(|flag| (flag, "false".to_owned()));
        let coin: Coin = cg
            .client
            .get(&["coins", &id], &query, Class::Interactive)
            .await?;
        Ok(coin_ref(coin))
    };
    cached(cg, format!("coin:{id}"), fetch).await
}

pub async fn token(
    State(cg): State<Cg>,
    Path(mint): Path<String>,
) -> Result<Json<TokenOverview>, ApiError> {
    let cg = on(&cg)?;
    require(valid::address(&mint), "mint")?;
    Ok(Json(cg.token(&mint, Class::Interactive).await?))
}

pub async fn pools(State(cg): State<Cg>, Path(mint): Path<String>) -> Reply {
    let cg = on(&cg)?;
    require(valid::address(&mint), "mint")?;
    let fetch = pools::token_pools(&cg.client, &mint, Class::Interactive);
    cached(cg, format!("token_pools:{mint}"), fetch).await
}

fn coin_ref(coin: Coin) -> CoinRef {
    CoinRef {
        solana_mint: coin
            .platforms
            .get("solana")
            .cloned()
            .flatten()
            .filter(|m| !m.is_empty()),
        id: coin.id,
        symbol: coin.symbol,
        name: coin.name,
        image: coin.image.large,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coingecko::dto::tests::fixture;

    #[test]
    fn coin_ref_keeps_solana_mint() {
        let coin = coin_ref(fixture("coin"));
        assert_eq!(coin.id, "fartcoin");
        assert_eq!(
            coin.solana_mint.as_deref(),
            Some("9BB6NFEcjBCtnNLFko2FqVQBq8HHM13kCyYcdQbgpump")
        );
    }
}
