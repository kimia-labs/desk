//! Venue clients from config. Read-only use: the server never signs, so no state dirs.

use std::sync::Arc;

use desk_jup_predict::JupPredict;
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
    let jupiter = JupPredict::new(desk_jup_predict::Config {
        api_key: cfg.jupiter_api_key.clone(),
        ..desk_jup_predict::Config::new(cfg.rpc_url.clone())
    });
    vec![Arc::new(pacifica), Arc::new(phoenix), Arc::new(jupiter)]
}
