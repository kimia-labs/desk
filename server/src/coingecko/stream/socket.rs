//! CoinGecko stream socket (ActionCable framing): G2 pool trades, G3 pool OHLCV.
//! `set_pools` adds and `unset_pools` removes, so the socket tracks what it sent.

use std::collections::BTreeSet;
use std::time::Duration;

use desk_model::{Candle, Error, OrderSide, Result, Trade};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use crate::coingecko::client::CgClient;

const TRADES: &str = "OnchainTrade";
const OHLCV: &str = "OnchainOHLCV";
/// CoinGecko pings every few seconds; silence this long means the socket is dead.
const DEAD_AFTER: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Wire {
    Trades { pool: String },
    Candles { pool: String, interval: String },
}

#[derive(Debug, PartialEq)]
pub enum Msg {
    Trade {
        pool: String,
        trade: Trade,
    },
    Candle {
        pool: String,
        interval: String,
        candle: Candle,
    },
}

pub struct Socket {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    sent: BTreeSet<Wire>,
}

impl Socket {
    pub async fn connect(cg: &CgClient) -> Result<Self> {
        let (mut ws, _) = tokio_tungstenite::connect_async(cg.socket_request()?)
            .await
            .map_err(|e| Error::Network(format!("CoinGecko socket: {e}")))?;
        for channel in [TRADES, OHLCV] {
            let sub = json!({"command": "subscribe", "identifier": identifier(channel)});
            send(&mut ws, sub).await?;
        }
        Ok(Self {
            ws,
            sent: BTreeSet::new(),
        })
    }

    pub async fn sync(&mut self, want: &BTreeSet<Wire>) -> Result<()> {
        let gone: Vec<_> = self.sent.difference(want).cloned().collect();
        let added: Vec<_> = want.difference(&self.sent).cloned().collect();
        for (wire, action) in gone
            .iter()
            .map(|w| (w, "unset_pools"))
            .chain(added.iter().map(|w| (w, "set_pools")))
        {
            send(&mut self.ws, command(wire, action)).await?;
        }
        self.sent.clone_from(want);
        Ok(())
    }

    /// Next text frame; `None` once the socket is closed, failed or silent too long.
    pub async fn recv(&mut self) -> Option<String> {
        loop {
            match tokio::time::timeout(DEAD_AFTER, self.ws.next()).await {
                Ok(Some(Ok(Message::Text(text)))) => return Some(text.to_string()),
                Ok(Some(Ok(Message::Close(_)) | Err(_)) | None) | Err(_) => return None,
                Ok(Some(Ok(_))) => {}
            }
        }
    }
}

async fn send(ws: &mut WebSocketStream<MaybeTlsStream<TcpStream>>, msg: Value) -> Result<()> {
    ws.send(Message::text(msg.to_string()))
        .await
        .map_err(|e| Error::Network(format!("CoinGecko socket: {e}")))
}

fn identifier(channel: &str) -> String {
    json!({ "channel": channel }).to_string()
}

fn command(wire: &Wire, action: &str) -> Value {
    let (channel, data) = match wire {
        Wire::Trades { pool } => (
            TRADES,
            json!({"network_id:pool_addresses": [format!("solana:{pool}")]}),
        ),
        Wire::Candles { pool, interval } => (
            OHLCV,
            json!({
                "network_id:pool_addresses": [format!("solana:{pool}")],
                "interval": interval,
                "token": "base",
            }),
        ),
    };
    let mut data = data;
    data["action"] = action.into();
    json!({"command": "message", "identifier": identifier(channel), "data": data.to_string()})
}

/// G2 / G3 data frames; pings, confirmations and status codes are `None`.
pub fn parse(text: &str) -> Option<Msg> {
    let v: Value = serde_json::from_str(text).ok()?;
    let num = |k: &str| v[k].as_f64();
    let pool = v["pa"].as_str()?.to_owned();
    if v["c"] == "G2" {
        let side = match v["ty"].as_str()? {
            "b" => OrderSide::Buy,
            "s" => OrderSide::Sell,
            _ => return None,
        };
        let trade = Trade {
            price: num("pu")?,
            size: num("to")?,
            side,
            time: v["t"].as_i64()?,
            liquidation: false,
            usd: num("vo"),
            trader: v["txf"].as_str().map(str::to_owned),
            tx: v["tx"].as_str().map(str::to_owned),
        };
        return Some(Msg::Trade { pool, trade });
    }
    if v["ch"] == "G3" {
        let candle = Candle {
            time: v["t"].as_i64()?,
            open: num("o")?,
            high: num("h")?,
            low: num("l")?,
            close: num("c")?,
            volume: num("v")?,
        };
        let interval = v["i"].as_str()?.to_owned();
        return Some(Msg::Candle {
            pool,
            interval,
            candle,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const POOL: &str = "58oQChx4yWmvKdwLLZzBi4ChoCc2fqCUWBkwMihLYQo2";

    #[test]
    fn parses_trades_and_candles() {
        let g2 = format!(
            r#"{{"bn":1,"c":"G2","n":"solana","pa":"{POOL}","pc":1,"pu":57.37,"t":1797243693000,"to":0.52,"toq":30,"tx":"T1","txf":"W1","ty":"s","vo":30.07}}"#
        );
        let Some(Msg::Trade { pool, trade }) = parse(&g2) else {
            panic!("no trade")
        };
        assert_eq!(pool, POOL);
        assert_eq!(
            (trade.side, trade.size, trade.time),
            (OrderSide::Sell, 0.52, 1_797_243_693_000)
        );
        assert_eq!(trade.usd, Some(30.07));

        let g3 = format!(
            r#"{{"c":57.1,"ch":"G3","h":57.3,"i":"1s","l":57.0,"n":"solana","o":57.2,"pa":"{POOL}","t":1797243660,"to":"base","v":920.8}}"#
        );
        let Some(Msg::Candle {
            interval, candle, ..
        }) = parse(&g3)
        else {
            panic!("no candle")
        };
        assert_eq!(
            (interval.as_str(), candle.time, candle.close),
            ("1s", 1_797_243_660, 57.1)
        );
    }

    #[test]
    fn control_frames_are_not_data() {
        for text in [
            r#"{"type":"ping","message":1}"#,
            r#"{"type":"confirm_subscription","identifier":"{\"channel\":\"OnchainTrade\"}"}"#,
            r#"{"code":2000,"message":"Subscription is successful for solana:X"}"#,
            "not json",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn commands_name_channel_pool_and_interval() {
        let wire = Wire::Candles {
            pool: POOL.into(),
            interval: "1m".into(),
        };
        let cmd = command(&wire, "set_pools");
        assert_eq!(cmd["identifier"], r#"{"channel":"OnchainOHLCV"}"#);
        let data: Value = serde_json::from_str(cmd["data"].as_str().unwrap()).unwrap();
        assert_eq!(
            data["network_id:pool_addresses"][0],
            format!("solana:{POOL}")
        );
        assert_eq!(
            (data["interval"].as_str(), data["action"].as_str()),
            (Some("1m"), Some("set_pools"))
        );
    }

    #[tokio::test]
    #[ignore = "live: needs CG_API_KEY"]
    async fn live_socket_streams_trades_and_candles() {
        let cfg = crate::Config::from_env().unwrap();
        let cg = CgClient::new(cfg.cg_api_key.as_ref().unwrap(), &cfg).unwrap();
        let mut socket = Socket::connect(&cg).await.unwrap();
        let want = BTreeSet::from([
            Wire::Trades { pool: POOL.into() },
            Wire::Candles {
                pool: POOL.into(),
                interval: "1s".into(),
            },
        ]);
        socket.sync(&want).await.unwrap();
        let (mut trade, mut candle) = (false, false);
        while !(trade && candle) {
            let text = tokio::time::timeout(Duration::from_secs(30), socket.recv())
                .await
                .unwrap()
                .unwrap();
            match parse(&text) {
                Some(Msg::Trade { pool, .. }) => trade = pool == POOL,
                Some(Msg::Candle { pool, .. }) => candle = pool == POOL,
                None => {}
            }
        }
    }
}
