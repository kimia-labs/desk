//! Venue clients from config. Read-only use: the server never signs, so no state dirs.
//! No Jupiter Predict: its market data is Polymarket's, which the app fetches on the user's
//! device only (never through this server).

use std::sync::Arc;

use desk_model::Venue;
use desk_pacifica::Pacifica;
use desk_phoenix::Phoenix;

use crate::config::Config;

pub fn from_config(cfg: &Config) -> Vec<Arc<dyn Venue>> {
    let pacifica = Pacifica::new(desk_pacifica::Config {
        api_key: cfg.pacifica_api_key.clone(),
        rpc_url: Some(cfg.rpc_url.clone()),
        ..Default::default()
    });
    let phoenix = Phoenix::new(desk_phoenix::Config {
        rpc_url: cfg.rpc_url.clone(),
        ..Default::default()
    });
    vec![Arc::new(pacifica), Arc::new(phoenix)]
}
