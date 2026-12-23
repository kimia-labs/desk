//! Moving a resting order: never two of them, never a guess.

use super::*;
use desk_model::{OnBook, TimeInForce};

/// One resting order "old", and what the venue does with a move.
#[derive(Default)]
struct Book1 {
    /// Unfilled size of "old"; None = the venue can't say.
    left: Mutex<Option<Decimal>>,
    is_open: AtomicBool,
    /// Fills while the cancel is on its way.
    fills_late: Mutex<Decimal>,
    /// The one-step edit's answer; None = it has none.
    native: Mutex<Option<Result<OrderResult>>>,
    /// The refusal of a one-step edit still took the old order.
    drops_old: AtomicBool,
    refuse_new: AtomicBool,
    placed: Mutex<Vec<OrderRequest>>,
    cancels: AtomicUsize,
}

fn d(s: &str) -> Decimal {
    s.parse().unwrap()
}

fn answer(id: &str) -> OrderResult {
    OrderResult {
        client_id: "c1".into(),
        venue_order_id: Some(id.into()),
        status: OrderStatus::Open,
        filled_size: 0.0,
        avg_price: None,
        tx_signature: None,
        message: None,
    }
}

#[async_trait]
impl Venue for Book1 {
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
        Err(Error::Timeout)
    }
    async fn candles(&self, _: &str, _: &str, _: i64, _: i64) -> Result<Vec<Candle>> {
        Ok(vec![])
    }
    async fn account(&self, _: &Pubkey) -> Result<VenueAccount> {
        Ok(acct(VenueId::Pacifica, 10.0))
    }
    async fn run(
        &self,
        _: watch::Receiver<Vec<Subscription>>,
        _: mpsc::Sender<Event>,
    ) -> Result<()> {
        Ok(())
    }
    async fn on_book(&self, _: &Pubkey, _: &str, _: &str) -> Result<Option<OnBook>> {
        let is_open = self.is_open.load(Ordering::SeqCst);
        Ok((*self.left.lock().unwrap()).map(|left| OnBook { is_open, left }))
    }
    async fn move_order(
        &self,
        _: &str,
        req: &OrderRequest,
        _: &dyn Signer,
    ) -> Result<Option<OrderResult>> {
        let Some(r) = self.native.lock().unwrap().clone() else {
            return Ok(None);
        };
        if self.drops_old.load(Ordering::SeqCst) {
            self.is_open.store(false, Ordering::SeqCst);
        }
        self.placed.lock().unwrap().push(req.clone());
        r.map(Some)
    }
    async fn place_order(&self, req: &OrderRequest, _: &dyn Signer) -> Result<OrderResult> {
        assert!(
            !self.is_open.load(Ordering::SeqCst),
            "two orders would rest"
        );
        if self.refuse_new.load(Ordering::SeqCst) {
            return Err(Error::Rejected {
                code: "x".into(),
                message: "too small".into(),
            });
        }
        self.placed.lock().unwrap().push(req.clone());
        Ok(answer("new"))
    }
    async fn cancel_order(&self, _: &str, _: &str, _: &dyn Signer) -> Result<()> {
        self.cancels.fetch_add(1, Ordering::SeqCst);
        self.is_open.store(false, Ordering::SeqCst);
        if let Some(left) = &mut *self.left.lock().unwrap() {
            *left -= *self.fills_late.lock().unwrap();
        }
        Ok(())
    }
    async fn order_status(&self, _: &Pubkey, _: &str) -> Result<Option<OrderResult>> {
        Ok(None)
    }
}

async fn app(left: &str) -> (Arc<App>, Arc<Book1>) {
    let v = Arc::new(Book1::default());
    *v.left.lock().unwrap() = Some(d(left));
    v.is_open.store(true, Ordering::SeqCst);
    (trading_app(vec![v.clone()]).await.0, v)
}

fn to(price: i64, size: &str) -> OrderRequest {
    OrderRequest {
        kind: OrderKind::Limit {
            price: Decimal::from(price),
            tif: TimeInForce::Gtc,
        },
        size: Size::Base(d(size)),
        ..req()
    }
}

async fn go(a: &App, was_left: &str, req: &OrderRequest) -> Result<MoveOutcome> {
    a.move_order(VenueId::Pacifica, "old", d(was_left), req)
        .await
}

fn sizes(v: &Book1) -> Vec<Size> {
    let placed = v.placed.lock().unwrap();
    placed.iter().map(|r| r.size.clone()).collect()
}

#[tokio::test]
async fn a_replacement_is_never_bigger_than_what_is_left() {
    // the screen said 1, 0.2 filled since, and 0.3 more before the cancel landed
    let (a, v) = app("0.8").await;
    *v.fills_late.lock().unwrap() = d("0.3");
    let out = go(&a, "1", &to(101, "1")).await.unwrap();
    assert!(out.result.is_some() && out.error.is_none());
    assert_eq!(sizes(&v), [Size::Base(d("0.5"))]);
    assert_eq!(v.cancels.load(Ordering::SeqCst), 1);

    let (a, v) = app("1").await;
    *v.fills_late.lock().unwrap() = d("1");
    let out = go(&a, "1", &to(101, "1")).await.unwrap();
    assert_eq!(out.error.unwrap().code.as_deref(), Some("order_gone"));
    assert!(sizes(&v).is_empty());
}

#[tokio::test]
async fn the_venues_own_edit_is_used_and_nothing_is_cancelled() {
    let (a, v) = app("1").await;
    *v.native.lock().unwrap() = Some(Ok(answer("new")));
    let out = go(&a, "1", &to(101, "2")).await.unwrap();
    let id = out.result.unwrap().result.venue_order_id;
    assert_eq!(id.as_deref(), Some("new"));
    assert_eq!(sizes(&v), [Size::Base(d("2"))]);
    assert_eq!(v.cancels.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_refused_edit_says_whether_the_old_order_is_left() {
    let refused = || {
        Some(Err(Error::Rejected {
            code: "x".into(),
            message: "would match".into(),
        }))
    };
    let (a, v) = app("1").await;
    *v.native.lock().unwrap() = refused();
    assert!(go(&a, "1", &to(101, "1")).await.is_err(), "old one stands");

    let (a, v) = app("1").await;
    *v.native.lock().unwrap() = refused();
    v.drops_old.store(true, Ordering::SeqCst);
    let out = go(&a, "1", &to(101, "1")).await.unwrap();
    assert!(out.result.is_none());
    assert!(out.error.unwrap().message.contains("would match"));
    assert_eq!(v.cancels.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_unknown_edit_is_never_followed_by_another_order() {
    let (a, v) = app("1").await;
    *v.native.lock().unwrap() = Some(Err(Error::Unknown("lost".into())));
    let e = go(&a, "1", &to(101, "1")).await.unwrap_err();
    assert!(matches!(e, Error::Unknown(_)), "{e:?}");
    assert_eq!(sizes(&v).len(), 1);
    assert_eq!(v.cancels.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_refused_replacement_says_the_old_order_is_gone() {
    let (a, v) = app("1").await;
    v.refuse_new.store(true, Ordering::SeqCst);
    let out = go(&a, "1", &to(101, "1")).await.unwrap();
    assert!(out.error.unwrap().message.contains("too small"));

    // gone before anything was sent
    let (a, v) = app("1").await;
    v.is_open.store(false, Ordering::SeqCst);
    assert!(go(&a, "1", &to(101, "1")).await.is_err());
    assert_eq!(v.cancels.load(Ordering::SeqCst), 0);
}
