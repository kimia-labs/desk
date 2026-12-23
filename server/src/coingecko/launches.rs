//! Launch recorder: polls the newest Solana pools, stores them while history is on (cohort
//! backtests) and streams them to `launches` holders, with the graduation radar's new graduates.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use desk_model::{GraduationRow, LaunchEvent, LaunchKind, PoolInfo};
use desk_wire::StreamEvent;
use sqlx::PgPool;
use tokio::time::MissedTickBehavior;

use super::CoinGecko;
use super::limit::Class;
use super::pools;
use super::routes::graduating;
use crate::history::{History, now_secs};
use crate::hub::{Hub, Topic};

/// 2 credits/min: the "Launch recorder" budget line.
const EVERY: Duration = Duration::from_secs(30);
/// 3 credits/min while `launches` is held, shared with open radars: the "Graduation radar" line.
const GRADUATES_EVERY: Duration = Duration::from_secs(60);
const LAUNCHPADS: [&str; 3] = ["pump-fun", "meteora-dbc", "raydium-launchlab"];

pub async fn run(cg: Arc<CoinGecko>, hub: Arc<Hub>, history: Arc<History>) {
    let mut held = hub.cg_upstream();
    let mut seen = HashSet::new();
    let mut tick = tokio::time::interval(EVERY);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        if !history.enabled()
            && held
                .wait_for(|t| t.contains(&Topic::Launches))
                .await
                .is_err()
        {
            return;
        }
        tick.tick().await;
        let page = match pools::new_pools(&cg.client, Class::System).await {
            Ok(page) => page,
            Err(e) => {
                tracing::warn!(error = %e, "new pools poll failed");
                continue;
            }
        };
        let launches = fresh(&mut seen, &page);
        if let Some(db) = history.pool()
            && let Err(e) = store(db, &launches).await
        {
            tracing::warn!(error = %e, "launches not stored");
        }
        for launch in launches {
            hub.publish_stream(StreamEvent::Launch(launch));
        }
    }
}

/// Streams each new graduate once, while someone holds `launches`.
pub async fn run_graduates(cg: Arc<CoinGecko>, hub: Arc<Hub>) {
    let mut held = hub.cg_upstream();
    let mut told: HashMap<String, i64> = HashMap::new();
    let mut tick = tokio::time::interval(GRADUATES_EVERY);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        if held
            .wait_for(|t| t.contains(&Topic::Launches))
            .await
            .is_err()
        {
            return;
        }
        tick.tick().await;
        let rows = match graduating::graduates(&cg).await {
            Ok(rows) => rows,
            Err(e) => {
                tracing::warn!(error = %e, "graduates poll failed");
                continue;
            }
        };
        told.retain(|_, at| *at >= now_secs() - 2 * graduating::FRESH_SECS);
        for row in rows {
            let Some(event) = graduate(&row) else {
                continue;
            };
            if told.insert(event.mint.clone(), event.at).is_none() {
                hub.publish_stream(StreamEvent::Launch(event));
            }
        }
    }
}

fn graduate(row: &GraduationRow) -> Option<LaunchEvent> {
    let state = row.pool.launchpad.as_ref();
    Some(LaunchEvent {
        kind: LaunchKind::LaunchpadGraduated,
        at: row.completed_at?,
        from_pool: state.and_then(|s| s.curve_pool.clone()),
        pool: state.and_then(|s| s.migrated_pool.clone()),
        ..launch(&row.pool)
    })
}

/// Pools on this page that were not on the last one, oldest first.
fn fresh(seen: &mut HashSet<String>, page: &[PoolInfo]) -> Vec<LaunchEvent> {
    let new = page
        .iter()
        .rev()
        .filter(|p| !seen.contains(&p.address))
        .map(launch)
        .collect();
    *seen = page.iter().map(|p| p.address.clone()).collect();
    new
}

fn launch(p: &PoolInfo) -> LaunchEvent {
    let kind = if LAUNCHPADS.contains(&p.dex.as_str()) {
        LaunchKind::LaunchpadNew
    } else {
        LaunchKind::DexNew
    };
    LaunchEvent {
        kind,
        mint: p.base_mint.clone(),
        name: None,
        symbol: Some(p.base_symbol.clone()),
        pool: Some(p.address.clone()),
        from_pool: None,
        dex: Some(p.dex.clone()),
        at: p.created_at.unwrap_or_else(now_secs),
    }
}

async fn store(db: &PgPool, launches: &[LaunchEvent]) -> Result<(), sqlx::Error> {
    if launches.is_empty() {
        return Ok(());
    }
    let col = |f: fn(&LaunchEvent) -> String| launches.iter().map(f).collect::<Vec<_>>();
    sqlx::query(
        "INSERT INTO launches (pool, mint, kind, dex, symbol, at) \
         SELECT * FROM UNNEST($1::text[], $2::text[], $3::text[], $4::text[], $5::text[], \
                              $6::bigint[]) \
         ON CONFLICT (pool) DO NOTHING",
    )
    .bind(col(|l| l.pool.clone().unwrap_or_default()))
    .bind(col(|l| l.mint.clone()))
    .bind(col(|l| kind(l.kind).to_owned()))
    .bind(col(|l| l.dex.clone().unwrap_or_default()))
    .bind(
        launches
            .iter()
            .map(|l| l.symbol.clone())
            .collect::<Vec<_>>(),
    )
    .bind(launches.iter().map(|l| l.at).collect::<Vec<_>>())
    .execute(db)
    .await?;
    Ok(())
}

fn kind(k: LaunchKind) -> &'static str {
    match k {
        LaunchKind::LaunchpadNew => "launchpad_new",
        LaunchKind::LaunchpadGraduated => "launchpad_graduated",
        LaunchKind::DexNew => "dex_new",
    }
}

#[cfg(test)]
mod tests {
    use desk_model::VenueId;

    use super::*;
    use crate::coingecko::dto::tests::fixture;
    use crate::coingecko::fake::{Fake, Reply};
    use crate::coingecko::tests::cg;

    fn page() -> Vec<PoolInfo> {
        pools::infos(fixture("new_pools"))
    }

    #[test]
    fn launchpad_pools_are_launchpad_launches() {
        let kinds: Vec<_> = page()
            .iter()
            .map(|p| (p.dex.clone(), launch(p).kind))
            .collect();
        assert_eq!(
            kinds,
            [
                ("pump-fun".into(), LaunchKind::LaunchpadNew),
                ("meteora-dbc".into(), LaunchKind::LaunchpadNew),
                ("pumpswap".into(), LaunchKind::DexNew),
            ]
        );
        let l = launch(&page()[0]);
        assert!(l.at > 1_700_000_000 && l.at < 1_900_000_000, "unix secs");
    }

    #[test]
    fn only_unseen_pools_oldest_first() {
        let page = page();
        let mut seen = HashSet::new();
        let first = fresh(&mut seen, &page[1..]);
        assert_eq!(first[0].pool.as_deref(), Some(page[2].address.as_str()));
        let next = fresh(&mut seen, &page);
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].pool.as_deref(), Some(page[0].address.as_str()));
        assert!(fresh(&mut seen, &page).is_empty());
    }

    #[tokio::test]
    async fn polls_only_while_held_without_history() {
        let fake = Fake::start().await;
        let path = "/onchain/networks/solana/new_pools";
        fake.reply(path, [Reply::fixture("new_pools")]);
        let hub = Hub::new(&[VenueId::Solana]);
        tokio::spawn(run(
            cg(&fake.url),
            hub.clone(),
            Arc::new(History::disabled()),
        ));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(fake.hits(path), 0, "nobody holds launches");

        let mut rx = hub.subscribe();
        let held = HashSet::from([Topic::Launches]);
        hub.retopic(&HashSet::new(), &held);
        for _ in 0..3 {
            let got = rx.recv().await.unwrap();
            assert!(matches!(got.event, StreamEvent::Launch(_)));
        }
        assert_eq!(fake.hits(path), 1);
    }

    #[tokio::test]
    async fn a_graduate_reaches_holders_once() {
        let fake = Fake::start().await;
        let est = "AD8sFenqXx2uH7bDTs2QVVJLxo2h83Pm3YsdX11vpump";
        let filter = "/onchain/pools/megafilter";
        fake.reply(filter, [Reply::fixture("megafilter")]);
        let at = chrono::DateTime::from_timestamp(now_secs() - 60, 0).unwrap();
        let multi = format!(
            "/onchain/networks/solana/tokens/multi/{est}%2C{}%2C{}",
            page_mint("megafilter", 1),
            page_mint("megafilter", 2)
        );
        let pad = serde_json::json!({"graduation_percentage": 100.0, "completed": true,
            "completed_at": at.to_rfc3339(), "migrated_destination_pool_address": "Mig"});
        fake.reply(
            &multi,
            [Reply::ok(
                serde_json::json!({"data": [{"id": "x", "type": "token",
                "attributes": {"address": est, "name": "x", "symbol": "EST",
                               "launchpad_details": pad}}]}),
            )],
        );
        let hub = Hub::new(&[VenueId::Solana]);
        tokio::spawn(run_graduates(cg(&fake.url), hub.clone()));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(fake.hits(filter), 0, "nobody holds launches");

        let mut rx = hub.subscribe();
        hub.retopic(&HashSet::new(), &HashSet::from([Topic::Launches]));
        let StreamEvent::Launch(l) = rx.recv().await.unwrap().event.clone() else {
            panic!("not a launch");
        };
        assert_eq!(l.kind, LaunchKind::LaunchpadGraduated);
        assert_eq!((l.mint.as_str(), l.at), (est, at.timestamp()));
        assert_eq!(l.pool.as_deref(), Some("Mig"));
        assert!(rx.try_recv().is_err(), "once");
    }

    fn page_mint(name: &str, i: usize) -> String {
        pools::infos(fixture(name))[i].base_mint.clone()
    }

    #[tokio::test]
    #[ignore = "needs DATABASE_URL"]
    async fn stores_each_pool_once() {
        let url = std::env::var("DATABASE_URL").unwrap();
        let history = History::connect(Some(&url)).await.unwrap();
        let db = history.pool().unwrap();
        let launches = fresh(&mut HashSet::new(), &page());
        store(db, &launches).await.unwrap();
        store(db, &launches).await.unwrap();
        let pools: Vec<String> = launches.iter().filter_map(|l| l.pool.clone()).collect();
        let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM launches WHERE pool = ANY($1)")
            .bind(&pools)
            .fetch_one(db)
            .await
            .unwrap();
        assert_eq!(n, 3);
    }
}
