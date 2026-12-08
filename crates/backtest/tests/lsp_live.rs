//! Real language server: `DESK_PYTHON=<python3 with jedi-language-server + pynecore> cargo test
//! -p desk-backtest --test lsp_live -- --ignored --nocapture`. No network.

use std::path::PathBuf;
use std::time::Duration;

use desk_backtest::lsp::{Lsp, LspPaths, profile};
use serde_json::{Value, json};
use tokio::sync::mpsc;

const STRATEGY: &str = "\"\"\"@pyne\"\"\"\nfrom pynecore.lib import close, script, strategy, ta\n\n@script.strategy(\"t\")\ndef main():\n    x = ta.\n";

fn setup(tag: &str) -> (PathBuf, LspPaths) {
    let python = PathBuf::from(std::env::var("DESK_PYTHON").expect("DESK_PYTHON"));
    // a fake home with a "wallet" next to the strategies, like the app data dir
    let home = std::env::temp_dir().join(format!("desk-lsp-{tag}-{}", std::process::id()));
    let data = home.join("data");
    std::fs::create_dir_all(data.join("strategies")).unwrap();
    std::fs::write(data.join("wallet.json"), "secret").unwrap();
    std::fs::write(data.join("strategies/s.py"), STRATEGY).unwrap();
    let paths = LspPaths {
        python,
        strategies: data.join("strategies"),
        cache: data.join("lsp"),
        private: vec![home.clone(), data],
    };
    (home, paths)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "DESK_PYTHON with jedi-language-server"]
async fn completes_pynecore_and_answers_diagnostics() {
    let (home, paths) = setup("complete");
    let lsp = Lsp::new(paths);
    let root = lsp.root_uri();
    let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
    lsp.start(move |m| tx.send(serde_json::from_str(&m).unwrap()).is_ok())
        .await
        .unwrap();
    let send = |v: Value| {
        let lsp = &lsp;
        async move { lsp.send(&v.to_string()).await.unwrap() }
    };
    let uri = format!("{root}/s.py");
    send(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":root,"capabilities":{}}})).await;
    wait_for(&mut rx, |m| m["id"] == 1).await;
    send(json!({"jsonrpc":"2.0","method":"initialized","params":{}})).await;
    send(json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"languageId":"python","version":1,"text":STRATEGY}}})).await;
    // `x = ta.` is a syntax error: jedi publishes it on open
    let diag = wait_for(&mut rx, |m| {
        m["method"] == "textDocument/publishDiagnostics"
    })
    .await;
    assert!(!diag["params"]["diagnostics"].as_array().unwrap().is_empty());
    send(json!({"jsonrpc":"2.0","id":2,"method":"textDocument/completion","params":{"textDocument":{"uri":uri},"position":{"line":5,"character":11}}})).await;
    let reply = wait_for(&mut rx, |m| m["id"] == 2).await;
    let items = reply["result"]["items"]
        .as_array()
        .or(reply["result"].as_array())
        .cloned()
        .unwrap_or_default();
    let labels: Vec<&str> = items.iter().filter_map(|i| i["label"].as_str()).collect();
    println!(
        "{} completions, e.g. {:?}",
        labels.len(),
        &labels[..labels.len().min(8)]
    );
    assert!(labels.contains(&"sma"), "ta. should offer sma: {labels:?}");
    lsp.stop().await;
    let _ = std::fs::remove_dir_all(home);
}

#[tokio::test]
#[ignore = "DESK_PYTHON"]
async fn sandbox_hides_the_data_dir_but_not_strategies() {
    let (home, paths) = setup("sandbox");
    std::fs::create_dir_all(&paths.cache).unwrap();
    let read = |file: PathBuf| {
        let code = format!("open({:?}).read()", file.to_str().unwrap());
        std::process::Command::new("/usr/bin/sandbox-exec")
            .args(["-p", &profile(&paths)])
            .arg(&paths.python)
            .args(["-I", "-B", "-c", &code])
            .status()
            .unwrap()
            .success()
    };
    assert!(read(paths.strategies.join("s.py")));
    assert!(
        !read(home.join("data/wallet.json")),
        "wallet must be unreadable"
    );
    let net = std::process::Command::new("/usr/bin/sandbox-exec")
        .args(["-p", &profile(&paths)])
        .arg(&paths.python)
        .args([
            "-I",
            "-B",
            "-c",
            "import socket; socket.create_connection(('1.1.1.1', 53), 2)",
        ])
        .status()
        .unwrap();
    assert!(!net.success(), "network must be denied");
    let _ = std::fs::remove_dir_all(home);
}

async fn wait_for(rx: &mut mpsc::UnboundedReceiver<Value>, pred: impl Fn(&Value) -> bool) -> Value {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let m = rx.recv().await.expect("server closed");
            if pred(&m) {
                return m;
            }
        }
    })
    .await
    .expect("no reply within 60 s")
}
