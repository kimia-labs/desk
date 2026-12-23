//! Spawns `kimia_bt` in the bundled Python, streams its progress, and stops it on timeout or
//! Cancel. The child gets its own process group so helper processes die with it.

use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::process::{Child, Command};

use crate::lsp::{quote, real};
use crate::{BacktestEvent, BacktestResult, BtError, Job, OnEvent};

/// Strategy code gets no network: its data is already in the run folder.
const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";
const SANDBOX_PROFILE: &str = "(version 1)(allow default)(deny network*)";

/// A run's own temp folder, removed on drop. Second markets (`request.security`) run in helper
/// processes that meet over a unix socket in it. It sits in the system temp dir because a socket
/// path is at most 104 bytes, which a folder under Application Support already exceeds.
pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn new() -> std::io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("kd{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    /// Unix sockets in this folder only: still no network.
    pub(crate) fn sockets(&self) -> String {
        let dir = quote(&real(&self.0));
        format!(
            "(allow network* (local unix-socket (subpath {dir})))(allow network* (remote unix-socket (subpath {dir})))"
        )
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
/// Last bytes of stderr kept for the error shown when Python dies without `error.json`.
const STDERR_KEEP: usize = 16 * 1024;
const MAX_LOG_LINES: usize = 1_000;

pub struct Runtime {
    /// The bundled interpreter (`…/python/bin/python3`).
    pub python: PathBuf,
    pub sandbox: bool,
    pub timeout: Duration,
}

#[derive(Debug, PartialEq)]
pub enum Exit {
    Done(BacktestResult),
    Failed(BtError),
    Cancelled,
    TimedOut,
}

pub async fn run(rt: &Runtime, dir: &Path, job: &Job<'_>) -> Exit {
    let scratch = match Scratch::new() {
        Ok(s) => s,
        Err(e) => return Exit::Failed(BtError::msg(format!("temp folder: {e}"))),
    };
    let mut child = match command(rt, dir, &scratch).spawn() {
        Ok(c) => c,
        Err(e) => return Exit::Failed(BtError::msg(format!("python failed to start: {e}"))),
    };
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (stopped, (), stderr_tail) = tokio::join!(
        supervise(&mut child, rt.timeout, job),
        forward_stdout(stdout, job.on),
        read_tail(stderr),
    );
    match stopped {
        Ok(status) => read_outcome(dir, status, stderr_tail),
        Err(exit) => exit,
    }
}

fn command(rt: &Runtime, dir: &Path, scratch: &Scratch) -> Command {
    let mut cmd = if rt.sandbox {
        let mut c = Command::new(SANDBOX_EXEC);
        let profile = format!("{SANDBOX_PROFILE}{}", scratch.sockets());
        c.args(["-p", &profile]).arg(&rt.python);
        c
    } else {
        Command::new(&rt.python)
    };
    // -I: no user site / env vars; -u: unbuffered progress; utf8 regardless of locale.
    // -B: never write .pyc into the (signed, read-only) app bundle
    cmd.args(["-I", "-B", "-u", "-X", "utf8", "-m", "kimia_bt"])
        .arg(dir)
        .current_dir(dir)
        .env_clear()
        .env("TMPDIR", scratch.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    cmd
}

/// Waits for exit, or kills the process group on timeout / Cancel.
async fn supervise(
    child: &mut Child,
    timeout: Duration,
    job: &Job<'_>,
) -> Result<ExitStatus, Exit> {
    let mut cancel = job.cancel.clone();
    let cancelled = async {
        if cancel.wait_for(|c| *c).await.is_err() {
            std::future::pending::<()>().await; // sender gone: nobody can cancel
        }
    };
    let stop = tokio::select! {
        status = child.wait() => return status.map_err(|e| Exit::Failed(BtError::msg(e.to_string()))),
        () = tokio::time::sleep(timeout) => Exit::TimedOut,
        () = cancelled => Exit::Cancelled,
    };
    kill_group(child.id());
    let _ = child.wait().await;
    Err(stop)
}

pub(crate) fn kill_group(pid: Option<u32>) {
    if let Some(pid) = pid {
        // SAFETY: plain syscall; the group id is the child's pid (process_group(0)).
        unsafe { libc::killpg(pid as libc::pid_t, libc::SIGKILL) };
    }
}

#[derive(Deserialize)]
struct Progress {
    progress: f64,
}

async fn forward_stdout(stdout: Option<impl AsyncRead + Unpin>, on: OnEvent<'_>) {
    let Some(stdout) = stdout else { return };
    let mut lines = BufReader::new(stdout).lines();
    let mut logged = 0;
    while let Ok(Some(line)) = lines.next_line().await {
        if let Ok(p) = serde_json::from_str::<Progress>(&line) {
            on(BacktestEvent::Running {
                progress: p.progress,
            });
        } else if logged < MAX_LOG_LINES {
            logged += 1;
            on(BacktestEvent::Log { line });
        }
    }
}

pub(crate) async fn read_tail(stderr: Option<impl AsyncRead + Unpin>) -> String {
    let Some(mut stderr) = stderr else {
        return String::new();
    };
    let (mut tail, mut buf) = (Vec::new(), [0u8; 8192]);
    while let Ok(n @ 1..) = stderr.read(&mut buf).await {
        tail.extend_from_slice(&buf[..n]);
        if tail.len() > 2 * STDERR_KEEP {
            tail.drain(..tail.len() - STDERR_KEEP);
        }
    }
    let start = tail.len().saturating_sub(STDERR_KEEP);
    String::from_utf8_lossy(&tail[start..]).into_owned()
}

fn read_outcome(dir: &Path, status: ExitStatus, stderr_tail: String) -> Exit {
    if status.success() {
        return match read_json::<BacktestResult>(&dir.join("result.json")) {
            Ok(r) => Exit::Done(r),
            Err(e) => Exit::Failed(BtError::msg(format!("bad result.json: {e}"))),
        };
    }
    Exit::Failed(read_json(&dir.join("error.json")).unwrap_or(BtError {
        message: format!("strategy process exited ({status})"),
        line: None,
        trace: stderr_tail,
    }))
}

pub(crate) fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}
