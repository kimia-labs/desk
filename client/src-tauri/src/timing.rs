//! How long an order takes, without the time the user spends on Touch ID.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use desk_model::{OrderResult, Pubkey, Result, SignPurpose, Signature, Signer};

use crate::dto::SentOrder;

/// Times a send from `new` to `sent`, leaving out time inside the signer: that is where Touch ID
/// waits, and the signature itself takes microseconds.
pub struct TimedSigner<'a> {
    inner: &'a dyn Signer,
    started: Instant,
    signing: Mutex<Duration>,
}

impl<'a> TimedSigner<'a> {
    pub fn new(inner: &'a dyn Signer) -> Self {
        Self {
            inner,
            started: Instant::now(),
            signing: Mutex::default(),
        }
    }

    pub fn sent(&self, result: OrderResult) -> SentOrder {
        SentOrder {
            result,
            latency_ms: Some(self.latency_ms()),
            fee_usd: None,
        }
    }

    pub fn latency_ms(&self) -> u32 {
        let signing = *self.signing.lock().unwrap_or_else(|e| e.into_inner());
        self.started.elapsed().saturating_sub(signing).as_millis() as u32
    }

    fn signed_since(&self, start: Instant) {
        *self.signing.lock().unwrap_or_else(|e| e.into_inner()) += start.elapsed();
    }
}

#[async_trait]
impl Signer for TimedSigner<'_> {
    fn pubkey(&self) -> Pubkey {
        self.inner.pubkey()
    }

    async fn sign(&self, message: &[u8], purpose: SignPurpose) -> Result<Signature> {
        let start = Instant::now();
        let r = self.inner.sign(message, purpose).await;
        self.signed_since(start);
        r
    }

    async fn sign_many(
        &self,
        messages: &[Vec<u8>],
        purpose: SignPurpose,
    ) -> Result<Vec<Signature>> {
        let start = Instant::now();
        let r = self.inner.sign_many(messages, purpose).await;
        self.signed_since(start);
        r
    }

    fn is_locked(&self) -> bool {
        self.inner.is_locked()
    }

    async fn sign_evm(&self, digest: [u8; 32], purpose: SignPurpose) -> Result<[u8; 65]> {
        let start = Instant::now();
        let r = self.inner.sign_evm(digest, purpose).await;
        self.signed_since(start);
        r
    }
}

#[cfg(test)]
mod tests {
    use desk_model::OrderStatus;

    use super::*;

    struct SlowTouchId;

    #[async_trait]
    impl Signer for SlowTouchId {
        fn pubkey(&self) -> Pubkey {
            Pubkey([1; 32])
        }
        async fn sign(&self, _: &[u8], _: SignPurpose) -> Result<Signature> {
            tokio::time::sleep(Duration::from_millis(600)).await;
            Ok(Signature([0; 64]))
        }
    }

    #[tokio::test]
    async fn leaves_out_the_touch_id_wait() {
        let timed = TimedSigner::new(&SlowTouchId);
        timed.sign(b"order", SignPurpose::Trade).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        let sent = timed.sent(OrderResult {
            client_id: "c".into(),
            venue_order_id: None,
            status: OrderStatus::Filled,
            filled_size: 1.0,
            avg_price: None,
            tx_signature: None,
            message: None,
        });
        let ms = sent.latency_ms.unwrap();
        assert!((50..500).contains(&ms), "{ms}");
        let json = serde_json::to_value(&sent).unwrap();
        assert_eq!(json["clientId"], "c", "result is flattened");
    }
}
