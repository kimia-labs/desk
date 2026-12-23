mod app;
mod auto;
mod awake;
mod backtests;
mod commands;
mod copy;
mod csp;
mod dead_man;
mod dto;
mod equity;
mod exits;
mod exports;
mod files;
mod guard;
mod history;
#[cfg(target_os = "macos")]
mod lifecycle;
mod lp;
mod moves;
mod options;
mod order_log;
mod own_rpc;
mod popouts;
mod quitting;
mod send;
mod server_venue;
mod spot;
mod spot_commands;
mod spot_limits;
mod strategies;
mod telegram;
mod telegram_commands;
#[cfg(test)]
mod tests;
mod timing;
mod transfers;
#[cfg(test)]
mod ts;
mod updates;
mod venue_extras;
mod wallets;

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use desk_hyperliquid::Hyperliquid;
use desk_jup_predict::JupPredict;
use desk_model::{
    Decimal, OrderSide, PredictionQuote, Pubkey, Result, Side, SignPurpose, Signer, Size, Venue,
};
use desk_pacifica::Pacifica;
use desk_phoenix::Phoenix;
use tauri::{Emitter, Manager};

use app::{App, Setup};

/// Longest a sleeping Mac waits for `lock_safely`.
const LOCK_WITHIN: std::time::Duration = std::time::Duration::from_secs(7);
const PUBLIC_RPC: &str = "https://api.mainnet-beta.solana.com";

/// The trader's own RPC, else the Helius URL baked in at build time (`HELIUS_RPC_URL`). May
/// contain a key: never log it.
fn rpc_url() -> String {
    if let Some(own) = own_rpc::url() {
        return own;
    }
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
    hyperliquid: Arc<Hyperliquid>,
}

#[async_trait]
impl Setup for Live {
    fn phoenix_fee(&self, level: dto::PhoenixFee) {
        use desk_phoenix::Priority;
        self.phoenix.set_priority(match level {
            dto::PhoenixFee::Low => Priority::Low,
            dto::PhoenixFee::Normal => Priority::Normal,
            dto::PhoenixFee::High => Priority::High,
        });
    }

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
    async fn hyperliquid_approval(&self, agent: &str) -> Result<desk_hyperliquid::Approval> {
        self.hyperliquid.approval(agent).await
    }
    fn hyperliquid_user(&self, account: Option<String>) {
        self.hyperliquid.set_user(account);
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
    let problems = [own_rpc::load(&dir), spot::jito::load(&dir)];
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
    let hyperliquid = Arc::new(Hyperliquid::new(desk_hyperliquid::Config {
        state_dir: Some(dir.clone()),
        ..Default::default()
    }));
    let venues: Vec<Arc<dyn Venue>> = vec![
        pacifica.clone(),
        phoenix.clone(),
        hyperliquid.clone(),
        jupiter.clone(),
    ];
    let app = App::new(
        venues,
        Box::new(Live {
            pacifica,
            phoenix,
            jupiter,
            hyperliquid,
        }),
        key_stores(&dir),
        dir,
    );
    problems.into_iter().flatten().for_each(|p| app.notice(p));
    app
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
    let mut context = tauri::generate_context!();
    // tauri's app_data_dir, needed before the app exists
    let data = std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
        .join("Library/Application Support")
        .join(&context.config().identifier);
    csp::allow_server(context.config_mut(), &data.join("desk.json"));
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_store::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let python = backtests::python_path(&app.path().resource_dir()?);
            app.manage(backtests::Backtests::new(&dir, python.clone()));
            let handle = app.handle().clone();
            let strategies = strategies::Strategies::new(&dir, python, move |text| {
                commands::alert(&handle, text)
            });
            app.manage(strategies.clone());
            let telegram = Arc::new(telegram::Telegram::new(&dir));
            app.manage(telegram.clone());
            quitting::own_quit_item(app.handle())?;
            #[cfg(target_os = "macos")]
            quitting::ask_on_terminate(app.handle());
            updates::init(app.handle());
            let core = build_app(dir);
            let (c, runs) = (core.clone(), strategies.clone());
            tauri::async_runtime::spawn(async move {
                c.start();
                runs.start(&c);
                tauri::async_runtime::spawn(exits::run(c.clone(), runs.clone()));
                telegram_commands::run(c, runs, telegram).await;
            });
            #[cfg(target_os = "macos")]
            {
                let c = core.clone();
                lifecycle::on_lock(move |why| {
                    tracing::info!(why, "locking keys");
                    // Holds the notification up, and with it the sleep, while algos pull their
                    // orders.
                    let (done, wait) = std::sync::mpsc::channel();
                    let app = c.clone();
                    tauri::async_runtime::spawn(async move {
                        app.lock_safely().await;
                        let _ = done.send(());
                    });
                    if wait.recv_timeout(LOCK_WITHIN).is_err() {
                        c.lock();
                    }
                });
            }
            let handle = app.handle().clone();
            core.on_session_locked(move || {
                strategies.pause_live("Desk locked");
                if let Err(e) = handle.emit("session-locked", ()) {
                    tracing::warn!(error = %e, "session-locked event not sent");
                }
            });
            let handle = app.handle().clone();
            core.on_notice(move |text| {
                commands::alert(&handle, text.to_owned());
                if let Err(e) = handle.emit("notice", ()) {
                    tracing::warn!(error = %e, "notice event not sent");
                }
            });
            let handle = app.handle().clone();
            core.on_panic_ask(move |window, ask| {
                // a widget's window that was closed meanwhile can't answer
                let to = match handle.get_webview_window(window) {
                    Some(_) => window,
                    None => "main",
                };
                if let Err(e) = handle.emit_to(to, "panic-ask", ask) {
                    tracing::warn!(error = %e, "panic-ask event not sent");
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
            popouts::widget_window_open,
            popouts::widget_window_close,
            popouts::windows_say,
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
            commands::implied_vol,
            commands::account,
            commands::fills,
            commands::trade_history,
            commands::desk,
            commands::equity_history,
            commands::venue_flows,
            commands::place_order,
            commands::order_log,
            commands::own_transfers,
            commands::send_prepare,
            commands::send_approve,
            commands::send_funds,
            commands::venue_transfers,
            commands::place_orders,
            commands::algo_start,
            commands::algo_pause,
            commands::algo_resume,
            commands::algo_cancel,
            exits::panic_run,
            exits::panic_answer,
            exits::panic_slippage_set,
            commands::algo_list,
            commands::notices_take,
            commands::pair_open,
            commands::pair_close,
            commands::pairs,
            commands::cancel_order,
            commands::move_order,
            commands::set_position_tpsl,
            commands::cancel_all,
            commands::leverage,
            venue_extras::margin_mode,
            venue_extras::margin_mode_set,
            venue_extras::margin_move,
            venue_extras::venue_twap_start,
            venue_extras::venue_twap_cancel,
            venue_extras::dead_man_get,
            venue_extras::dead_man_set,
            venue_extras::phoenix_fee_set,
            commands::order_status,
            commands::wallet_status,
            commands::wallet_create,
            commands::wallet_import,
            commands::wallet_watch,
            commands::wallet_export,
            commands::wallet_disconnect,
            commands::wallet_delete,
            commands::wallet_switch,
            commands::wallet_rename,
            commands::wallet_phrase_confirmed,
            commands::wallet_balances,
            commands::wallet_change_password,
            commands::wallet_set_touch_id,
            commands::wallet_migrate,
            commands::session_confirm,
            commands::session_confirm_orders,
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
            commands::hyperliquid_start,
            commands::hyperliquid_check,
            commands::hyperliquid_link,
            commands::hyperliquid_unlink,
            commands::pacifica_withdraw,
            commands::pacifica_deposit,
            commands::jupiter_claim,
            commands::prediction_quote,
            commands::spot_quote,
            commands::spot_swap,
            commands::spot_balance,
            commands::spot_unconfirmed,
            spot_commands::spot_protection,
            spot_commands::spot_protection_set,
            spot_commands::spot_orders,
            spot_commands::spot_order_place,
            spot_commands::spot_order_cancel,
            spot_commands::copy_list,
            spot_commands::copy_add,
            spot_commands::copy_update,
            spot_commands::copy_set_on,
            spot_commands::copy_remove,
            spot_commands::rpc_get,
            spot_commands::rpc_set,
            spot_commands::rpc_reset,
            commands::wallet_tokens,
            commands::lp_positions,
            commands::set_server_url,
            commands::loss_limit_get,
            commands::loss_limit_set,
            commands::alert_send,
            commands::telegram_get,
            commands::telegram_connect,
            commands::telegram_disconnect,
            telegram_commands::telegram_commands_set,
            commands::quit,
            commands::update_check,
            commands::update_install,
            commands::backtest_run,
            commands::backtest_cohort,
            commands::backtest_cancel,
            commands::backtest_runs,
            commands::backtest_result,
            commands::backtest_tables,
            commands::backtest_table,
            commands::backtest_table_open,
            commands::backtest_reveal,
            commands::trades_csv_open,
            commands::strategies,
            commands::strategy_read,
            commands::strategy_write,
            commands::strategy_delete,
            commands::strategy_open_external,
            commands::strategy_watch,
            commands::strategy_unwatch,
            commands::backtest_window_open,
            commands::strategy_runs,
            commands::strategy_paper,
            commands::strategy_go_live,
            commands::strategy_resume,
            commands::strategy_stop,
            commands::lsp_start,
            commands::lsp_send,
        ])
        // the editor's language server lives as long as the Backtest window
        .on_menu_event(|handle, event| {
            if event.id() == quitting::QUIT_ID && quitting::may_quit(handle) {
                quitting::exit(handle);
            }
        })
        .on_window_event(|window, event| {
            popouts::on_window_event(window, event);
            if window.label() == "main"
                && let tauri::WindowEvent::CloseRequested { api, .. } = event
                && !quitting::may_quit(window.app_handle())
            {
                api.prevent_close();
            }
            if window.label() == "backtest"
                && matches!(event, tauri::WindowEvent::Destroyed)
                && let Some(bts) = window.try_state::<Arc<backtests::Backtests>>()
            {
                let bts = bts.inner().clone();
                tauri::async_runtime::spawn(async move { bts.lsp().stop().await });
            }
        })
        .build(context)
        .expect("error while building tauri application")
        .run(|handle, ev| {
            if let tauri::RunEvent::Exit = ev
                && let Some(app) = handle.try_state::<Arc<App>>()
            {
                app.lock();
            }
        });
}
