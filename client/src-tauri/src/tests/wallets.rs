//! Several wallets: the move from a single one, switching, and never signing with the wrong one.

use super::*;
use desk_signer::{HYPERLIQUID_AGENT, MAIN, PACIFICA_AGENT};

fn code<T: std::fmt::Debug>(r: Result<T>) -> String {
    match r {
        Err(Error::Rejected { code, .. }) => code,
        other => panic!("want a refusal, got {other:?}"),
    }
}

/// JSON as on disk, so a changed algo format fails here too.
fn algo_state(id: &str) -> serde_json::Value {
    json!({
        "id": id, "spec": twap_spec("4"), "status": "paused", "filled": "0", "avgPrice": null,
        "childOrders": 0, "slicesDone": 0, "resting": null, "anchor": null, "message": null,
        "startedAt": 1, "updatedAt": 1
    })
}

/// A data folder exactly as the single-wallet Desk left it.
fn old_folder(os: &FakeVault) -> (std::path::PathBuf, String) {
    let dir = temp_dir();
    let st = stores(os, &dir);
    st.file.init(PW, true).unwrap();
    let main = st.file_keys.create(MAIN).unwrap().to_string();
    st.file_keys.create(PACIFICA_AGENT).unwrap();
    let seed = desk_signer::parse_evm_secret(&format!("{:064x}", 7)).unwrap();
    st.file_keys.import_evm(&seed).unwrap();
    std::fs::write(dir.join("hyperliquid-account.txt"), "0xold").unwrap();
    std::fs::write(
        dir.join("algos.json"),
        json!([algo_state("mine")]).to_string(),
    )
    .unwrap();
    (dir, main)
}

/// What the previous Desk version does with the folder: read `main` from the same file.
fn old_app_reads(os: &FakeVault, dir: &std::path::Path) -> String {
    let ks = stores(os, dir).file_keys;
    ks.unlock(Some(PW)).unwrap();
    for name in [MAIN, PACIFICA_AGENT, HYPERLIQUID_AGENT] {
        ks.sign_blocking(name, b"x", SignPurpose::Trade).unwrap();
    }
    ks.pubkey(MAIN).unwrap().unwrap().to_string()
}

fn vault_items(dir: &std::path::Path) -> serde_json::Value {
    let raw = std::fs::read(dir.join("wallet.vault")).unwrap();
    serde_json::from_slice::<serde_json::Value>(&raw).unwrap()["items"].clone()
}

async fn add(r: &Rig, name: &str) -> WalletStatus {
    let made = r.app.wallet_create(pw(), true, Some(name.into())).await;
    made.unwrap().status
}

fn active(st: &WalletStatus) -> &WalletInfo {
    st.wallets.iter().find(|w| w.active).unwrap()
}

#[tokio::test]
async fn a_single_wallet_folder_opens_unchanged_and_an_old_desk_still_reads_it() {
    let os = keys();
    let (dir, main) = old_folder(&os);
    let before = std::fs::read(dir.join("wallet.vault")).unwrap();
    let old_items = vault_items(&dir);

    let r = rig_with(0, os.clone(), dir.clone());
    let st = r.app.wallet_status();
    assert_eq!(st.pubkey.as_deref(), Some(main.as_str()));
    assert_eq!(st.hyperliquid.as_deref(), Some("0xold"));
    assert!(st.pacifica_agent.is_some());
    assert_eq!(r.app.algo_list().len(), 1);
    assert_eq!(st.wallets.len(), 1);
    assert_eq!(
        (st.wallets[0].id.as_str(), st.wallets[0].name.as_str()),
        ("main", "Wallet 1")
    );
    assert_eq!(
        std::fs::read(dir.join("wallet.vault")).unwrap(),
        before,
        "opening rewrites no key"
    );
    assert!(!dir.join("wallets.json").exists());

    let second = add(&r, "Second").await;
    assert_ne!(second.pubkey.as_deref(), Some(main.as_str()));
    assert_eq!(second.hyperliquid, None, "links stay with their wallet");
    let items = vault_items(&dir);
    for (name, value) in old_items.as_object().unwrap() {
        assert_eq!(&items[name], value, "{name} untouched");
    }
    assert_eq!(old_app_reads(&os, &dir), main, "going back still works");
}

#[tokio::test]
async fn a_crash_while_adding_a_wallet_loses_none() {
    let os = keys();
    let (dir, main) = old_folder(&os);
    let r = rig_with(0, os.clone(), dir.clone());
    let second = add(&r, "Second").await.pubkey.unwrap();
    let good = std::fs::read(dir.join("wallets.json")).unwrap();

    let reopened = |list: Option<&[u8]>| {
        match list {
            Some(raw) => std::fs::write(dir.join("wallets.json"), raw).unwrap(),
            None => std::fs::remove_file(dir.join("wallets.json")).unwrap(),
        }
        rig_with(0, os.clone(), dir.clone()).app.wallet_status()
    };
    // stopped after the key was stored but before the list was: both there, the old one in use
    // (then a list cut short, one from another folder, and a leftover temp file)
    std::fs::write(dir.join("wallets.json.tmp"), b"{\"act").unwrap();
    for list in [
        None,
        Some(&good[..good.len() / 2]),
        Some(&br#"{"active":"w9","wallets":{"w9":{"name":"gone"}}}"#[..]),
    ] {
        let st = reopened(list);
        assert_eq!(st.pubkey.as_deref(), Some(main.as_str()));
        let pubkeys: Vec<&str> = st.wallets.iter().map(|w| w.pubkey.as_str()).collect();
        assert_eq!(pubkeys, [main.as_str(), second.as_str()]);
    }
    let st = reopened(Some(&good));
    assert_eq!(st.pubkey, Some(second), "the last choice is kept");
    assert_eq!(active(&st).name, "Second");
    assert_eq!(old_app_reads(&os, &dir), main);
}

#[tokio::test]
async fn a_keychain_wallet_stays_first_beside_new_ones_and_still_moves() {
    let dir = temp_dir();
    let legacy = Keystore::new(Box::new(keys()), Box::new(SystemClock));
    let main = legacy.create(MAIN).unwrap().to_string();
    let mut st = stores(&keys(), &dir);
    st.legacy = Some(legacy.clone());
    let r = rig_stores(0, st, dir);
    let second = add(&r, "Second").await;
    assert_eq!(second.storage, WalletStorage::File);
    let back = r.app.wallet_switch("main".into(), false).await.unwrap();
    assert_eq!(back.pubkey.as_deref(), Some(main.as_str()));
    assert_eq!(back.storage, WalletStorage::Keychain);
    let moved = r.app.wallet_migrate(pw(), true).await.unwrap();
    assert_eq!(moved.pubkey.as_deref(), Some(main.as_str()));
    assert_eq!(moved.storage, WalletStorage::File);
    assert_eq!(moved.wallets.len(), 2);
    assert!(!legacy.has_pubkey(MAIN).unwrap());
}

#[tokio::test]
async fn each_wallet_signs_its_own_orders_and_locks_when_left() {
    let r = rig();
    let first = r.create().await.pubkey.unwrap();
    r.app.pacifica_bind_agent().await.unwrap();
    r.app.session_unlock(None).await.unwrap();
    r.app.on_event(Event::Account(acct(VenueId::Phoenix, 25.0)));
    let left = r.app.keys();
    assert!(left.status().unlocked);

    let second = add(&r, "Second").await;
    let (id, second) = (active(&second).id.clone(), second.pubkey.unwrap());
    assert!(!left.status().unlocked, "the wallet left behind is locked");
    assert!(!r.app.session_status().unlocked);
    assert_eq!(r.app.desk().total_equity_usd, 0.0, "its balances are gone");
    assert_eq!(
        *r.setup.main.lock().unwrap(),
        None,
        "Pacifica no longer trades for the first wallet"
    );
    assert!(r.app.wallet_status().pacifica_agent.is_none());

    for (switch, want) in [
        (None, &second),
        (Some("main".to_owned()), &first),
        (Some(id), &second),
    ] {
        if let Some(id) = switch {
            r.app.wallet_switch(id, false).await.unwrap();
        }
        r.app.place_order(VenueId::Phoenix, &req()).await.unwrap();
        let last = r.venues[1].signed_by.lock().unwrap().last().copied();
        assert_eq!(last.map(|p| p.to_string()).as_ref(), Some(want));
    }
    // keys of one can't be reached through the other's store
    assert_ne!(
        left.pubkey(MAIN).unwrap(),
        r.app.keys().pubkey(MAIN).unwrap()
    );
}

#[tokio::test]
async fn an_order_for_another_wallet_than_the_one_in_use_never_runs() {
    let r = rig();
    assert!(r.app.hold_shown(None).is_ok(), "no wallet, none shown");
    let first = r.create().await.pubkey.unwrap();
    assert_eq!(code(r.app.hold_shown(None)), "wallet_changed");
    let held = r.app.hold_shown(Some(&first)).unwrap();
    let r2 = add_err(&r).await;
    assert_eq!(r2, "wallet_busy", "no change while an order is on its way");
    drop(held);

    // a signer alone holds the wallet too (pairs, spot swaps, algos)
    let signer = r.app.signer(MAIN).await.unwrap();
    assert_eq!(add_err(&r).await, "wallet_busy");
    drop(signer);

    let second = add(&r, "Second").await.pubkey.unwrap();
    assert_eq!(code(r.app.hold_shown(Some(&first))), "wallet_changed");
    assert!(r.app.hold_shown(Some(&second)).is_ok());

    // while the wallet is changing nothing gets a signer
    let changing = r.app.exclusive().await.unwrap();
    assert_eq!(
        code(r.app.place_order(VenueId::Phoenix, &req()).await),
        "wallet_busy"
    );
    assert_eq!(code(r.app.algo_start(twap_spec("4")).await), "wallet_busy");
    drop(changing);
    assert!(r.venues[1].signed_by.lock().unwrap().is_empty());
}

async fn add_err(r: &Rig) -> String {
    code(r.app.wallet_create(pw(), true, Some("x".into())).await)
}

#[tokio::test]
async fn running_algos_keep_their_wallet_in_use() {
    let r = rig();
    r.app.start();
    r.create().await;
    let id = r.app.algo_start(twap_spec("4")).await.unwrap().id;
    assert_eq!(add_err(&r).await, "algos_running");
    assert_eq!(code(r.app.wallet_disconnect().await), "algos_running");
    assert_eq!(code(r.delete(None).await), "algos_running");
    assert!(r.app.keys().can_sign(MAIN).unwrap());

    r.app.pause_algos().await;
    add(&r, "Second").await;
    assert!(r.app.algo_list().is_empty(), "algos stay with their wallet");
    assert!(r.app.algo_resume(&id).await.is_err());
    let own = r.app.algo_start(twap_spec("4")).await.unwrap().id;
    assert_eq!(
        code(r.app.wallet_switch("main".into(), false).await),
        "algos_running"
    );
    r.app.wallet_switch("main".into(), true).await.unwrap();
    let ids = |app: &App| {
        app.algo_list()
            .into_iter()
            .map(|a| a.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&r.app), [id]);
    let second = r.app.wallet_status().wallets[1].id.clone();
    r.app.wallet_switch(second, false).await.unwrap();
    assert_eq!(ids(&r.app), [own]);
    assert_eq!(r.app.running_algos(), 0, "back paused, never on its own");
}

#[tokio::test]
async fn pairs_and_limits_do_not_cross_wallets() {
    let r = rig();
    r.create().await;
    r.app.pair_open(pair_spec()).await.unwrap();
    assert_eq!(r.app.pairs().len(), 1);
    add(&r, "Second").await;
    assert!(r.app.pairs().is_empty());
    r.app.wallet_switch("main".into(), false).await.unwrap();
    assert_eq!(r.app.pairs().len(), 1);
}

#[tokio::test]
async fn a_change_of_wallet_replaces_every_venue_stream() {
    let r = rig();
    r.app.start();
    r.create().await;
    settle().await;
    let runs = || r.venues[1].runs.load(Ordering::SeqCst);
    let before = runs();
    let second = add(&r, "Second").await.pubkey.unwrap();
    settle().await;
    assert_eq!(runs(), before + 1);
    let subs = r.venues[1].subs.lock().unwrap().clone();
    let owner = Pubkey::from_base58(&second).unwrap();
    assert_eq!(subs, [Subscription::Account { owner }]);
}

#[tokio::test]
async fn removing_a_wallet_takes_only_its_own_keys() {
    let os = keys();
    let (dir, main) = old_folder(&os);
    let r = rig_with(0, os.clone(), dir.clone());
    let made = r
        .app
        .wallet_create(pw(), true, Some(" Second ".into()))
        .await;
    let made = made.unwrap();
    assert_eq!(made.phrase.map(|p| p.split(' ').count()), Some(12));
    assert_eq!(active(&made.status).name, "Second");
    assert!(
        active(&made.status).needs_backup,
        "phrase not confirmed yet"
    );
    let sure = r.app.wallet_phrase_confirmed().await.unwrap();
    assert!(!active(&sure).needs_backup);

    // the user confirmed another wallet, or gave a wrong password: nothing goes
    let wrong = r.app.wallet_delete(None, Some(&main)).await;
    assert_eq!(code(wrong), "wallet_changed");
    let bad = Zeroizing::new("nope".to_owned());
    assert!(r.delete(Some(bad)).await.is_err());
    assert_eq!(r.app.wallet_status().wallets.len(), 2);

    let st = r.delete(Some(pw())).await.unwrap();
    assert_eq!(st.pubkey.as_deref(), Some(main.as_str()), "the next one");
    assert_eq!(st.hyperliquid.as_deref(), Some("0xold"));
    assert_eq!(r.app.algo_list().len(), 1);
    assert_eq!(st.wallets.len(), 1);
    assert_eq!(old_app_reads(&os, &dir), main);

    // the first can go while a later one stays; its place starts clean
    let third = add(&r, "Third").await.pubkey;
    r.app.wallet_switch("main".into(), false).await.unwrap();
    let st = r.delete(None).await.unwrap();
    assert_eq!(st.pubkey, third);
    assert!(st.password_set, "the file stays for the others");
    let fourth = add(&r, "Fourth").await;
    assert_eq!(active(&fourth).id, "main");
    assert!(r.app.algo_list().is_empty() && fourth.hyperliquid.is_none());

    r.delete(None).await.unwrap();
    let none = r.delete(None).await.unwrap();
    assert_eq!((none.kind, none.password_set), (WalletKind::None, false));
    assert!(!dir.join("wallet.vault").exists());
}

#[tokio::test]
async fn names_and_twins_are_checked() {
    let r = rig();
    let first = r.create().await;
    let watch = |pk: String, name: &str| r.app.wallet_watch(pk, Some(name.into()));
    let twin = watch(first.pubkey.clone().unwrap(), "again").await;
    assert_eq!(code(twin), "wallet_exists");
    let other = Pubkey([7; 32]).to_string();
    assert_eq!(code(watch(other.clone(), " ").await), "wallet_name");
    let st = watch(other, "Whale").await.unwrap();
    assert_eq!(st.kind, WalletKind::WatchOnly);
    assert!(r.app.place_order(VenueId::Phoenix, &req()).await.is_err());
    let st = r.app.wallet_rename("main", "Trading").await.unwrap();
    assert_eq!(st.wallets[0].name, "Trading");
    assert_eq!(code(r.app.wallet_rename("w9", "x").await), "wallet_unknown");
    assert_eq!(
        code(r.app.wallet_switch("w9".into(), false).await),
        "wallet_unknown"
    );
}

/// Through Tauri's own command handling, as the UI calls it.
#[test]
fn commands_refuse_a_call_that_names_another_wallet() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (r, first, second) = rt.block_on(async {
        let r = rig();
        let first = r.create().await.pubkey.unwrap();
        let second = add(&r, "Second").await.pubkey.unwrap();
        (r, first, second)
    });
    let tauri_app = tauri::test::mock_builder()
        .manage(r.app.clone())
        .invoke_handler(tauri::generate_handler![crate::commands::place_order])
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let window = tauri::WebviewWindowBuilder::new(&tauri_app, "main", Default::default())
        .build()
        .unwrap();
    let send = |wallet: serde_json::Value| {
        let mut body = json!({"venue": "phoenix", "req": req()});
        if !wallet.is_null() {
            body["wallet"] = wallet;
        }
        let answer = tauri::test::get_ipc_response(
            &window,
            tauri::webview::InvokeRequest {
                cmd: "place_order".into(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                url: "tauri://localhost".parse().unwrap(),
                body: tauri::ipc::InvokeBody::Json(body),
                headers: Default::default(),
                invoke_key: tauri::test::INVOKE_KEY.to_string(),
            },
        );
        match answer {
            Ok(_) => "sent".to_owned(),
            Err(e) => e["code"].as_str().unwrap_or("?").to_owned(),
        }
    };
    assert_eq!(send(json!(first)), "wallet_changed");
    assert_eq!(
        send(json!(null)),
        "wallet_changed",
        "a call that names none"
    );
    assert!(r.venues[1].signed_by.lock().unwrap().is_empty());
    assert_eq!(send(json!(second)), "sent");
    let signed = r.venues[1].signed_by.lock().unwrap().clone();
    assert_eq!(signed, [Pubkey::from_base58(&second).unwrap()]);
}

/// Through Tauri's own command handling: what the page gets, and what the clipboard gets.
#[test]
fn export_copies_the_key_and_never_answers_with_it() {
    use objc2_app_kit::NSPasteboardTypeString;

    let rt = tokio::runtime::Runtime::new().unwrap();
    let (r, wallet, secret) = rt.block_on(async {
        let r = rig();
        let wallet = r.create().await.pubkey.unwrap();
        let secret = r.app.wallet_export(Some(pw())).await.unwrap();
        (r, wallet, secret)
    });
    let tauri_app = tauri::test::mock_builder()
        .manage(r.app.clone())
        .invoke_handler(tauri::generate_handler![crate::commands::wallet_export])
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let window = tauri::WebviewWindowBuilder::new(&tauri_app, "main", Default::default())
        .build()
        .unwrap();
    let export = |password: &str| {
        tauri::test::get_ipc_response(
            &window,
            tauri::webview::InvokeRequest {
                cmd: "wallet_export".into(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                url: "tauri://localhost".parse().unwrap(),
                body: json!({"wallet": wallet, "password": password}).into(),
                headers: Default::default(),
                invoke_key: tauri::test::INVOKE_KEY.to_string(),
            },
        )
    };
    let board = crate::clipboard::board();
    board.clearContents();
    // SAFETY: AppKit's exported type constant.
    let text = || board.stringForType(unsafe { NSPasteboardTypeString });

    assert!(export("wrong password").is_err());
    assert!(text().is_none(), "nothing is copied without the password");

    let answer = export(PW).unwrap().deserialize::<serde_json::Value>();
    assert_eq!(answer.unwrap(), json!(null));
    assert!(text().is_some_and(|t| t.to_string() == *secret.expose()));
    let types = board.types().unwrap();
    let marks = ["ConcealedType", "TransientType"].map(|t| format!("org.nspasteboard.{t}"));
    assert!((marks.iter()).all(|m| types.iter().any(|t| t.to_string() == *m)));

    let stale = board.changeCount() - 1;
    crate::clipboard::clear(stale);
    assert!(text().is_some(), "a later copy is left alone");
    crate::clipboard::clear_on_exit();
    assert!(text().is_none());
}
