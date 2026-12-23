//! One paper/live decision: replays a strategy over its stored bars in the sandbox and reads back
//! the position it wants. The process sees only a scratch folder (no network, no keys, no reads
//! under home or the app data), and nothing it writes is trusted: `Signal` is checked strictly.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use desk_model::{Candle, FundingRate, Market};
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::data::{DATA_DIR, candles_csv, file_stem, funding_csv};
use crate::lsp::{LspPaths, profile, quote, real};
use crate::run::{Scratch, kill_group, read_json, read_tail};
use crate::{BtError, RunSpec};

/// A real signal is under 100 bytes; more is not one.
const MAX_SIGNAL_BYTES: u64 = 1024;
/// Shown to the user when Python dies without `error.json`.
const SHOWN_STDERR: usize = 300;

/// The strategy's wanted position after `bar` closed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signal {
    /// Open time (unix s) of the last closed bar it saw.
    pub bar: i64,
    /// Signed base units: + long, - short, 0 flat.
    pub target: f64,
}

/// One market's stored history. The first is the traded one.
pub struct History<'a> {
    pub market: &'a Market,
    pub bars: &'a [Candle],
    pub funding: &'a [FundingRate],
}

pub struct Decide<'a> {
    pub python: &'a Path,
    /// Scratch folder: emptied first, and the only place the strategy can write.
    pub work: &'a Path,
    /// Never readable by the strategy.
    pub private: &'a [std::path::PathBuf],
    pub timeout: Duration,
    pub spec: &'a RunSpec,
    pub code: &'a str,
    pub histories: &'a [History<'a>],
    /// Unix s: bars before this one only warm the strategy up.
    pub live_from: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SignalFile<'a> {
    spec: &'a RunSpec,
    markets: Vec<&'a Market>,
    live_from: i64,
}

/// The strategy's signal for the last stored bar, or why there is none.
pub async fn decide(d: &Decide<'_>) -> Result<Signal, String> {
    let last = (d.histories.first())
        .and_then(|h| h.bars.last())
        .ok_or("no closed bars")?;
    write_inputs(d).map_err(|e| format!("work folder: {e}"))?;
    let scratch = Scratch::new().map_err(|e| format!("temp folder: {e}"))?;
    let mut child = command(d, &scratch)
        .spawn()
        .map_err(|e| format!("python failed to start: {e}"))?;
    let (stderr, pid) = (child.stderr.take(), child.id());
    let ended = tokio::time::timeout(d.timeout, async {
        tokio::join!(child.wait(), read_tail(stderr))
    })
    .await;
    // helpers it left behind die with it
    kill_group(pid);
    let Ok((status, stderr)) = ended else {
        let _ = child.wait().await;
        return Err(format!("strategy took over {} s", d.timeout.as_secs()));
    };
    if !status.is_ok_and(|s| s.success()) {
        let error = read_json::<BtError>(&d.work.join("error.json"));
        return Err(match error {
            Ok(e) => e.message.chars().take(SHOWN_STDERR).collect(),
            Err(_) => format!(
                "strategy process crashed: {}",
                stderr.trim().chars().take(SHOWN_STDERR).collect::<String>()
            ),
        });
    }
    read_signal(&d.work.join("signal.json"), last)
}

/// Strict: one small regular file, exactly the expected fields, for the bar that was asked, and
/// a finite size. (How large a size may be is the caller's limit.)
fn read_signal(path: &Path, last: &Candle) -> Result<Signal, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|_| "strategy gave no signal")?;
    if !meta.is_file() || meta.len() > MAX_SIGNAL_BYTES {
        return Err("strategy output isn't a signal".into());
    }
    let s: Signal = read_json(path).map_err(|e| format!("strategy output isn't a signal: {e}"))?;
    if s.bar != last.time {
        return Err(format!("signal is for bar {}, not {}", s.bar, last.time));
    }
    if !s.target.is_finite() {
        return Err("signal size isn't a number".into());
    }
    Ok(s)
}

fn write_inputs(d: &Decide<'_>) -> std::io::Result<()> {
    if d.work.exists() {
        std::fs::remove_dir_all(d.work)?;
    }
    let data = d.work.join(DATA_DIR);
    std::fs::create_dir_all(&data)?;
    let file = SignalFile {
        spec: d.spec,
        markets: d.histories.iter().map(|h| h.market).collect(),
        live_from: d.live_from,
    };
    std::fs::write(d.work.join("spec.json"), serde_json::to_vec(&file)?)?;
    std::fs::write(d.work.join("strategy.py"), d.code)?;
    for h in d.histories {
        let stem = data.join(file_stem(&h.market.id));
        std::fs::write(stem.with_extension("csv"), candles_csv(h.bars))?;
        std::fs::write(stem.with_extension("funding.csv"), funding_csv(h.funding))?;
    }
    Ok(())
}

fn command(d: &Decide<'_>, scratch: &Scratch) -> Command {
    let mut sandbox = profile(&LspPaths {
        python: d.python.to_path_buf(),
        strategies: d.work.to_path_buf(),
        cache: d.work.to_path_buf(),
        private: d.private.to_vec(),
    });
    let tmp = quote(&real(scratch.path()));
    sandbox += &format!(
        "(allow file-read* file-write* (subpath {tmp})){}",
        scratch.sockets()
    );
    // no Keychain or other system services, and no driving other apps
    sandbox += "(deny mach-lookup)(deny appleevent-send)(deny signal (target others))";
    let mut cmd = Command::new("/usr/bin/sandbox-exec");
    cmd.args(["-p", &sandbox])
        .arg(d.python)
        .args(["-I", "-B", "-u", "-X", "utf8", "-m", "kimia_bt"])
        .arg(d.work)
        .current_dir(d.work)
        .env_clear()
        .env("HOME", d.work)
        .env("TMPDIR", scratch.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_well_formed_signal_for_the_asked_bar_passes() {
        let path = std::env::temp_dir().join(format!("desk-signal-{}.json", std::process::id()));
        let last = Candle {
            time: 60,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
        };
        let read = |text: &str| {
            std::fs::write(&path, text).unwrap();
            read_signal(&path, &last)
        };
        assert_eq!(
            read(r#"{"bar":60,"target":-1.5}"#),
            Ok(Signal {
                bar: 60,
                target: -1.5
            })
        );
        for bad in [
            "",
            "[]",
            "buy",
            r#"{"bar":60}"#,
            r#"{"bar":0,"target":1}"#,
            r#"{"bar":120,"target":1}"#,
            r#"{"bar":60,"target":null}"#,
            r#"{"bar":60,"target":"1"}"#,
            r#"{"bar":60,"target":NaN}"#,
            r#"{"bar":60,"target":1e999}"#,
            r#"{"bar":60,"target":1,"side":"buy"}"#,
        ] {
            assert!(read(bad).is_err(), "{bad}");
        }
        assert!(read(&format!(r#"{{"bar":60,"target":1}}{}"#, " ".repeat(2000))).is_err());
        std::fs::remove_file(&path).unwrap();
        assert!(read_signal(&path, &last).is_err(), "missing");
        std::os::unix::fs::symlink("/etc/hosts", &path).unwrap();
        assert!(read_signal(&path, &last).is_err(), "symlink");
        std::fs::remove_file(&path).unwrap();
    }
}
