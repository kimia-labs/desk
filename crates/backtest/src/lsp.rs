//! The Backtest editor's Python language server: `jedi-language-server` on stdio in the bundled
//! Python. It runs under sandbox-exec: no network, writes only to its own cache dir, and no reads
//! under the user's home or the app data dir except the runtime, the strategies folder and that
//! cache, so wallet files and keys stay out of its reach. Messages are LSP JSON strings; this
//! module only adds and strips the `Content-Length` framing. One server at a time.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::Mutex;

const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";
/// A bigger frame is a broken stream, not a message.
const MAX_MESSAGE: usize = 32 << 20;

pub struct LspPaths {
    /// The bundled interpreter (`…/python/bin/python3`).
    pub python: PathBuf,
    /// The workspace root: the strategies folder.
    pub strategies: PathBuf,
    /// jedi/parso caches; the server's `HOME`. The only writable place.
    pub cache: PathBuf,
    /// Never readable (contents): the user's home and the app data dir.
    pub private: Vec<PathBuf>,
}

pub struct Lsp {
    paths: LspPaths,
    /// The running server's stdin; dropping the child kills it.
    server: Mutex<Option<(Child, ChildStdin)>>,
}

impl Lsp {
    pub fn new(paths: LspPaths) -> Self {
        Self {
            paths,
            server: Mutex::default(),
        }
    }

    /// Workspace root, as the `file://` URI the client sends in `initialize`.
    pub fn root_uri(&self) -> String {
        file_uri(&real(&self.paths.strategies))
    }

    /// Starts a fresh server (replacing any running one). Each message it sends goes to
    /// `on_message`; when that returns false (nobody listening) or the server exits, reading stops.
    pub async fn start(
        &self,
        on_message: impl Fn(String) -> bool + Send + 'static,
    ) -> Result<(), String> {
        let mut server = self.server.lock().await;
        *server = None;
        std::fs::create_dir_all(&self.paths.cache).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&self.paths.strategies).map_err(|e| e.to_string())?;
        if !self.paths.python.exists() {
            return Err(format!(
                "python runtime missing at {}",
                self.paths.python.display()
            ));
        }
        let mut child = command(&self.paths)
            .spawn()
            .map_err(|e| format!("language server failed to start: {e}"))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            loop {
                match read_frame(&mut reader).await {
                    Ok(Some(msg)) => {
                        if !on_message(msg) {
                            return;
                        }
                    }
                    Ok(None) => return,
                    Err(e) => return tracing::debug!(%e, "language server stream ended"),
                }
            }
        });
        *server = Some((child, stdin));
        Ok(())
    }

    /// Sends one JSON message to the running server.
    pub async fn send(&self, message: &str) -> Result<(), String> {
        let mut server = self.server.lock().await;
        let (_, stdin) = server.as_mut().ok_or("language server is not running")?;
        let result = async {
            stdin.write_all(&frame(message)).await?;
            stdin.flush().await
        }
        .await;
        if let Err(e) = result {
            *server = None; // dead: the next start begins clean
            return Err(format!("language server: {e}"));
        }
        Ok(())
    }

    /// Kills the server (window closed).
    pub async fn stop(&self) {
        *self.server.lock().await = None;
    }
}

fn command(p: &LspPaths) -> Command {
    let mut cmd = Command::new(SANDBOX_EXEC);
    // -I: no user site / env; -B: no .pyc (the runtime is read-only, sealed in the app bundle).
    // The package has no __main__: call its console-script entry.
    cmd.args(["-p", &profile(p)])
        .arg(&p.python)
        .args([
            "-I",
            "-B",
            "-X",
            "utf8",
            "-c",
            "from jedi_language_server.cli import cli; cli()",
        ])
        .current_dir(&p.strategies)
        .env_clear()
        .env("HOME", real(&p.cache))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    cmd
}

/// Python install root: `<root>/bin/python3` → `<root>` (and the symlink target's root, for venvs).
fn runtime_roots(python: &Path) -> Vec<PathBuf> {
    let root = |p: &Path| p.parent().and_then(Path::parent).map(real);
    [root(python), root(&real(python))]
        .into_iter()
        .flatten()
        .collect()
}

/// sandbox-exec profile (later rules win): everything but network; writes only to the cache;
/// no file contents under the private dirs except the runtime, strategies and cache. Metadata
/// (stat) stays allowed so path resolution works.
pub fn profile(p: &LspPaths) -> String {
    let mut s = String::from("(version 1)(allow default)(deny network*)(deny file-write*)");
    s += "(allow file-write* (literal \"/dev/null\"))";
    s += &format!("(allow file-write* (subpath {}))", quote(&real(&p.cache)));
    for dir in &p.private {
        s += &format!("(deny file-read* (subpath {}))", quote(&real(dir)));
    }
    s += "(allow file-read-metadata)";
    for dir in runtime_roots(&p.python)
        .into_iter()
        .chain([real(&p.strategies), real(&p.cache)])
    {
        s += &format!("(allow file-read* (subpath {}))", quote(&dir));
    }
    s
}

/// Canonical path (the sandbox matches resolved paths: /tmp → /private/tmp); as-is if missing.
pub(crate) fn real(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

pub(crate) fn quote(p: &Path) -> String {
    let s = p.to_string_lossy();
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn file_uri(p: &Path) -> String {
    let mut uri = String::from("file://");
    for b in p.to_string_lossy().bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                uri.push(b as char)
            }
            _ => uri += &format!("%{b:02X}"),
        }
    }
    uri
}

pub fn frame(message: &str) -> Vec<u8> {
    format!("Content-Length: {}\r\n\r\n{message}", message.len()).into_bytes()
}

/// One `Content-Length` framed message; `None` at end of stream.
pub async fn read_frame<R: AsyncBufRead + Unpin>(r: &mut R) -> io::Result<Option<String>> {
    let mut len = None;
    let mut line = String::new();
    loop {
        line.clear();
        if r.read_line(&mut line).await? == 0 {
            return Ok(None);
        }
        let header = line.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            len = value.trim().parse::<usize>().ok();
        }
    }
    let len = len
        .filter(|n| *n <= MAX_MESSAGE)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "bad Content-Length"))?;
    let mut body = vec![0; len];
    r.read_exact(&mut body).await?;
    String::from_utf8(body)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frames_round_trip() {
        let mut bytes = frame(r#"{"a":"é"}"#);
        bytes.extend(b"content-length: 2\r\nContent-Type: x\r\n\r\n{}");
        let mut r = BufReader::new(&bytes[..]);
        assert_eq!(read_frame(&mut r).await.unwrap().unwrap(), r#"{"a":"é"}"#);
        assert_eq!(read_frame(&mut r).await.unwrap().unwrap(), "{}");
        assert_eq!(read_frame(&mut r).await.unwrap(), None);
        let mut bad = BufReader::new(&b"Content-Length: x\r\n\r\n"[..]);
        assert!(read_frame(&mut bad).await.is_err());
    }

    #[test]
    fn uri_and_profile() {
        assert_eq!(
            file_uri(Path::new("/a b/c\"d")),
            "file:///a%20b/c%22d".to_owned()
        );
        let p = LspPaths {
            python: "/rt/bin/python3".into(),
            strategies: "/home/u/data/strategies".into(),
            cache: "/home/u/data/lsp".into(),
            private: vec!["/home/u".into()],
        };
        let s = profile(&p);
        let deny = s.find("(deny file-read* (subpath \"/home/u\"))").unwrap();
        let allow = s
            .find("(allow file-read* (subpath \"/home/u/data/strategies\"))")
            .unwrap();
        assert!(deny < allow, "allows must come after the deny: {s}");
        assert!(s.contains("(allow file-read* (subpath \"/rt\"))"));
        assert!(s.contains("(deny network*)"));
    }
}
