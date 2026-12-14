mod app;
mod backtests;
mod commands;
mod dto;
mod equity;
#[cfg(target_os = "macos")]
mod lifecycle;
mod lp;
mod server_venue;
mod spot;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod ts;

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use desk_jup_predict::JupPredict;
use desk_model::{
    Decimal, OrderSide, PredictionQuote, Pubkey, Result, Side, SignPurpose, Signer, Size, Venue,
};
use desk_pacifica::Pacifica;
use desk_phoenix::Phoenix;
use tauri::{Emitter, Manager};

use app::{App, Setup};

/// Commands whose slice hasn't landed yet.
fn not_built() -> desk_model::Error {
    desk_model::Error::Rejected {
        code: "not_built".into(),
        message: "lands with its slice".into(),
    }
}

const PUBLIC_RPC: &str = "https://api.mainnet-beta.solana.com";

/// Helius URL baked in at build time (`HELIUS_RPC_URL`). Contains the key: never log it.
fn rpc_url() -> String {
    match option_env!("HELIUS_RPC_URL") {
        Some(u) if !u.trim().is_empty() => u.trim().to_owned(),
        _ => {
            tracing::warn!(
                "HELIUS_RPC_URL not set at build time; using the public mainnet RPC (rate limited)"
            );
            PUBLIC_RPC.to_owned()
        }
    }
}

/// Pacifica's instruction type → the Solana one Phoenix's send path takes.
fn solana_ix(ix: &desk_pacifica::Instruction) -> desk_phoenix::Instruction {
    let pk = |p: &Pubkey| desk_phoenix::tx::spk(p);
    desk_phoenix::Instruction {
        program_id: pk(&ix.program_id),
        accounts: ix
            .accounts
            .iter()
            .map(|a| desk_phoenix::AccountMeta {
                pubkey: pk(&a.pubkey),
                is_signer: a.is_signer,
                is_writable: a.is_writable,
            })
            .collect(),
        data: ix.data.clone(),
    }
}

struct Live {
    pacifica: Arc<Pacifica>,
    phoenix: Arc<Phoenix>,
    jupiter: Arc<JupPredict>,
}

#[async_trait]
impl Setup for Live {
    async fn phoenix_register(&self, main: &dyn Signer) -> Result<String> {
        self.phoenix.register(main).await
    }
    async fn phoenix_funds(
        &self,
        deposit: bool,
        asset: &str,
        amount: Decimal,
        main: &dyn Signer,
    ) -> Result<String> {
        self.phoenix.move_funds(deposit, asset, amount, main).await
    }
    async fn pacifica_bind_agent(&self, main: &dyn Signer, agent: &Pubkey) -> Result<()> {
        self.pacifica.bind_agent_wallet(main, agent).await
    }
    async fn pacifica_claim_access(&self, main: &dyn Signer, code: &str) -> Result<()> {
        self.pacifica.claim_access_code(main, code).await
    }
    async fn pacifica_withdraw(&self, main: &dyn Signer, amount: Decimal) -> Result<()> {
        self.pacifica.withdraw(main, amount).await
    }
    async fn pacifica_deposit(&self, main: &dyn Signer, amount: Decimal) -> Result<String> {
        let ixs = [solana_ix(
            &self.pacifica.deposit_instruction(&main.pubkey(), amount)?,
        )];
        let no_journal = async |_: &str, _: u64| Ok(());
        let (sig, _) = (self.phoenix)
            .submit(&ixs, main, SignPurpose::Deposit, no_journal)
            .await?;
        Ok(sig)
    }
    fn pacifica_main(&self, main: Option<Pubkey>) {
        self.pacifica.set_main_account(main);
    }
    async fn jupiter_claim(&self, position: &str, main: &dyn Signer) -> Result<Option<String>> {
        self.jupiter.claim(position, main).await
    }
    async fn wallet_balances(&self, owner: &Pubkey) -> Result<(f64, f64)> {
        self.jupiter.wallet_balances(owner).await
    }
    async fn jupiter_quote(
        &self,
        symbol: &str,
        side: OrderSide,
        outcome: Side,
        size: &Size,
    ) -> Result<PredictionQuote> {
        self.jupiter.quote(symbol, side, outcome, size).await
    }
}

fn build_app(dir: PathBuf) -> Arc<App> {
    let rpc = rpc_url();
    let pacifica = Arc::new(Pacifica::new(desk_pacifica::Config {
        rpc_url: Some(rpc.clone()),
        state_dir: Some(dir.clone()),
        ..Default::default()
    }));
    let phoenix = Arc::new(Phoenix::new(desk_phoenix::Config {
        rpc_url: rpc.clone(),
        state_dir: Some(dir.clone()),
        ..Default::default()
    }));
    // Keyless: requests come from the user's IP.
    let jupiter = Arc::new(JupPredict::new(desk_jup_predict::Config {
        state_dir: Some(dir.clone()),
        ..desk_jup_predict::Config::new(rpc)
    }));
    let venues: Vec<Arc<dyn Venue>> = vec![pacifica.clone(), phoenix.clone(), jupiter.clone()];
    App::new(
        venues,
        Box::new(Live {
            pacifica,
            phoenix,
            jupiter,
        }),
        key_stores(&dir),
        dir,
    )
}

/// The encrypted wallet file, plus the Keychain wallet when one was made before it (until
/// the user moves it). A wallet already in the file always wins.
fn key_stores(dir: &std::path::Path) -> app::KeyStores {
    use desk_signer::{FileVault, KeychainVault, Keystore, MAIN, SystemClock};
    let file = FileVault::open(dir.join("wallet.vault"), Box::new(KeychainVault::new()))
        .unwrap_or_else(|e| panic!("wallet file unusable: {e}"));
    let file_keys = Keystore::new(Box::new(file.clone()), Box::new(SystemClock));
    let legacy = Keystore::keychain();
    let has = |ks: &Keystore| ks.has_pubkey(MAIN).unwrap_or(false);
    let legacy = (!has(&file_keys) && has(&legacy)).then_some(legacy);
    app::KeyStores {
        file,
        file_keys,
        legacy,
    }
}

fn init_tracing() {
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_tracing();
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_store::Builder::new().build())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let python = backtests::python_path(&app.path().resource_dir()?);
            app.manage(backtests::Backtests::new(&dir, python));
            let core = build_app(dir);
            let c = core.clone();
            tauri::async_runtime::spawn(async move { c.start() });
            #[cfg(target_os = "macos")]
            {
                let c = core.clone();
                lifecycle::on_lock(move |why| {
                    tracing::info!(why, "locking keys");
                    c.lock();
                });
            }
            let handle = app.handle().clone();
            core.on_session_locked(move || {
                if let Err(e) = handle.emit("session-locked", ()) {
                    tracing::warn!(error = %e, "session-locked event not sent");
                }
            });
            app.manage(core);
            let news = Arc::new(desk_news::News::new(desk_news::Config {
                // build-time like HELIUS_RPC_URL; absent = RSS only
                cryptopanic_token: option_env!("CRYPTOPANIC_TOKEN")
                    .filter(|t| !t.trim().is_empty())
                    .map(|t| t.trim().to_owned()),
                ..Default::default()
            }));
            let n = news.clone();
            tauri::async_runtime::spawn(async move { n.run().await });
            app.manage(news);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::stream_open,
            commands::stream_set,
            commands::venue_restart,
            commands::markets,
            commands::tickers,
            commands::events,
            commands::book,
            commands::candles,
            commands::funding_history,
            commands::news,
            commands::calendar,
            commands::account,
            commands::fills,
            commands::desk,
            commands::equity_history,
            commands::place_order,
            commands::place_orders,
            commands::algo_start,
            commands::algo_pause,
            commands::algo_resume,
            commands::algo_cancel,
            commands::algo_list,
            commands::pair_open,
            commands::pair_close,
            commands::pairs,
            commands::cancel_order,
            commands::set_position_tpsl,
            commands::cancel_all,
            commands::order_status,
            commands::wallet_status,
            commands::wallet_create,
            commands::wallet_import,
            commands::wallet_watch,
            commands::wallet_export,
            commands::wallet_disconnect,
            commands::wallet_delete,
            commands::wallet_balances,
            commands::wallet_change_password,
            commands::wallet_set_touch_id,
            commands::wallet_migrate,
            commands::session_confirm,
            commands::security_get,
            commands::security_set,
            commands::session_unlock,
            commands::session_lock,
            commands::session_status,
            commands::session_activity,
            commands::phoenix_register,
            commands::phoenix_deposit,
            commands::phoenix_withdraw,
            commands::pacifica_bind_agent,
            commands::pacifica_claim_access,
            commands::pacifica_withdraw,
            commands::pacifica_deposit,
            commands::jupiter_claim,
            commands::prediction_quote,
            commands::spot_quote,
            commands::spot_swap,
            commands::lp_positions,
            commands::set_server_url,
            commands::backtest_run,
            commands::backtest_cohort,
            commands::backtest_cancel,
            commands::backtest_runs,
            commands::backtest_result,
            commands::backtest_tables,
            commands::backtest_table,
            commands::backtest_table_open,
            commands::backtest_reveal,
            commands::strategies,
            commands::strategy_read,
            commands::strategy_write,
            commands::strategy_delete,
            commands::strategy_open_external,
            commands::strategy_watch,
            commands::strategy_unwatch,
            commands::backtest_window_open,
            commands::lsp_start,
            commands::lsp_send,
        ])
        // the editor's language server lives as long as the Backtest window
        .on_window_event(|window, event| {
            if window.label() == "backtest"
                && matches!(event, tauri::WindowEvent::Destroyed)
                && let Some(bts) = window.try_state::<Arc<backtests::Backtests>>()
            {
                let bts = bts.inner().clone();
                tauri::async_runtime::spawn(async move { bts.lsp().stop().await });
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|handle, ev| {
            if let tauri::RunEvent::Exit = ev
                && let Some(app) = handle.try_state::<Arc<App>>()
            {
                app.lock();
            }
        });
}
