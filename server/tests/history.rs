//! Candle history against a real Postgres. Needs DATABASE_URL, e.g.
//!   cd server && docker compose up -d postgres
//!   DATABASE_URL=postgres://desk:desk@localhost:5432/desk cargo test -p desk-server --test history -- --ignored

use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use desk_model::{
    Book, Candle, Error, Event, Market, OrderRequest, OrderResult, Pubkey, Result, Signer,
    Subscription, Ticker, Venue, VenueAccount, VenueId,
};
use desk_server::History;
use tokio::sync::{mpsc, watch};

/// Serves flat one-minute bars for any range and counts calls.
#[derive(Default)]
struct Bars {
    calls: AtomicUsize,
}

fn bar(time: i64, close: f64) -> Candle {
    Candle {
        time,
        open: close,
        high: close,
        low: close,
        close,
        volume: 1.0,
    }
}

#[async_trait]
impl Venue for Bars {
    fn id(&self) -> VenueId {
        VenueId::Pacifica
    }
    async fn markets(&self) -> Result<Vec<Market>> {
        Ok(vec![])
    }
    async fn tickers(&self) -> Result<Vec<Ticker>> {
        Ok(vec![])
    }
    async fn book(&self, _: &str) -> Result<Book> {
        Err(Error::Other("unused".into()))
    }
    async fn candles(&self, _: &str, _: &str, from: i64, to: i64) -> Result<Vec<Candle>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok((from..=to).step_by(60).map(|t| bar(t, 1.0)).collect())
    }
    async fn account(&self, _: &Pubkey) -> Result<VenueAccount> {
        Err(Error::NotOnboarded)
    }
    async fn run(
        &self,
        _: watch::Receiver<Vec<Subscription>>,
        _: mpsc::Sender<Event>,
    ) -> Result<()> {
        Ok(())
    }
    async fn place_order(&self, _: &OrderRequest, _: &dyn Signer) -> Result<OrderResult> {
        Err(Error::Other("unused".into()))
    }
    async fn cancel_order(&self, _: &str, _: &str, _: &dyn Signer) -> Result<()> {
        Err(Error::Other("unused".into()))
    }
    async fn order_status(&self, _: &Pubkey, _: &str) -> Result<Option<OrderResult>> {
        Err(Error::Other("unused".into()))
    }
}

#[tokio::test]
#[ignore = "needs DATABASE_URL (Postgres)"]
async fn backfills_once_then_serves_from_postgres_and_stores_streamed_bars() {
    let url = std::env::var("DATABASE_URL").expect("DATABASE_URL");
    let history = History::connect(Some(&url)).await.unwrap();
    // A market id no other run uses; rows from this and older runs are deleted so a dev
    // database keeps no test bars.
    let market = format!("pacifica:TEST{}", std::process::id());
    let db = sqlx::PgPool::connect(&url).await.unwrap();
    let cleanup = || sqlx::query("DELETE FROM candles WHERE market_id LIKE 'pacifica:TEST%'");
    cleanup().execute(&db).await.unwrap();
    let venue = Bars::default();
    let (from, to) = (60_000, 60_000 + 59 * 60); // one closed hour, long ago

    let first = history
        .candles(&venue, &market, "X", "1m", from, to)
        .await
        .unwrap();
    assert_eq!(first.len(), 60);
    let again = history
        .candles(&venue, &market, "X", "1m", from, to)
        .await
        .unwrap();
    assert_eq!(again, first, "same bars back from Postgres");
    assert_eq!(venue.calls.load(Ordering::SeqCst), 1, "venue asked once");

    history.record(&market, "1m", &bar(from, 2.0));
    history.record(&market, "1m", &bar(from, 3.0)); // latest update of a bar wins
    assert_eq!(history.flush().await.unwrap(), 1);
    let updated = history
        .candles(&venue, &market, "X", "1m", from, from)
        .await
        .unwrap();
    assert_eq!(
        updated[0].close, 3.0,
        "streamed bar overwrote the stored one"
    );
    assert!(history.healthy().await);
    cleanup().execute(&db).await.unwrap();
}
