//! Pools by address (one or up to 50) and the megafilter.

use axum::extract::{Path, State};
use desk_model::Error;
use serde::Deserialize;

use super::{Cg, Q, Reply, cached, on, require};
use crate::coingecko::limit::Class;
use crate::coingecko::{pools, valid};

const MAX_FILTER_PAGE: u32 = 10;

#[derive(Deserialize)]
pub struct MultiQuery {
    addresses: String,
}

/// Megafilter on Solana. `sort` is a CoinGecko sort key (`pool_created_at_desc`, ...).
#[derive(Deserialize)]
pub struct FilterQuery {
    dexes: Option<String>,
    sort: Option<String>,
    fdv_min: Option<f64>,
    page: Option<u32>,
}

pub async fn pool(State(cg): State<Cg>, Path(address): Path<String>) -> Reply {
    let cg = on(&cg)?;
    require(valid::address(&address), "pool")?;
    let fetch = async {
        pools::pool(&cg.client, &address, Class::Interactive)
            .await?
            .ok_or_else(|| Error::Rejected {
                code: "not_found".into(),
                message: "pool has no price".into(),
            })
    };
    cached(cg, format!("pool:{address}"), fetch).await
}

pub async fn multi(State(cg): State<Cg>, q: Q<MultiQuery>) -> Reply {
    let cg = on(&cg)?;
    let q = q?.0;
    let addresses = valid::batch(&q.addresses, valid::address);
    require(addresses.is_some(), "addresses")?;
    let fetch = pools::pools(
        &cg.client,
        addresses.as_deref().unwrap_or_default(),
        Class::Interactive,
    );
    cached(cg, format!("pools:{}", q.addresses), fetch).await
}

pub async fn filter(State(cg): State<Cg>, q: Q<FilterQuery>) -> Reply {
    let cg = on(&cg)?;
    let q = q?.0;
    let dexes_ok = q
        .dexes
        .as_deref()
        .is_none_or(|d| valid::batch(d, valid::id).is_some());
    require(dexes_ok, "dexes")?;
    require(q.sort.as_deref().is_none_or(valid::id), "sort")?;
    require(
        q.fdv_min.is_none_or(|f| f.is_finite() && f >= 0.0),
        "fdv_min",
    )?;
    require(
        q.page.is_none_or(|p| (1..=MAX_FILTER_PAGE).contains(&p)),
        "page",
    )?;
    let mut query = vec![];
    query.extend(q.dexes.map(|d| ("dexes", d)));
    query.extend(q.sort.map(|s| ("sort", s)));
    query.extend(q.fdv_min.map(|f| ("fdv_usd_min", f.to_string())));
    query.extend(q.page.map(|p| ("page", p.to_string())));
    let key = format!("filter:{query:?}");
    cached(
        cg,
        key,
        pools::megafilter(&cg.client, &query, Class::Interactive),
    )
    .await
}
