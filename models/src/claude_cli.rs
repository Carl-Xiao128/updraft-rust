//! Your Claude subscription through the `claude` command you signed in to.
//! Locked down: no tools, no MCP servers, no settings, nothing saved.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Lines, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use updraft_core::config;
use updraft_core::providers::{Chunks, Provider, ProviderError};
use updraft_core::safety::scrub;

/// Seconds a process started ahead of time is kept waiting.
const WARM_FOR: u64 = 60;
/// Seconds before a request with no answer is given up.
const GIVE_UP_AFTER: u64 = 180;

struct Started {
    child: Child,
    system: String,
    born: Instant,
}

pub struct ClaudeCli {
    model: String,
    /// A process already started and waiting for its message.
    warm: Option<Started>,
}

fn is_program(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// Where the `claude` command is, or None when it is not installed.
pub fn exe() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) { &["claude.cmd", "claude.exe"] } else { &["claude"] };
    let mut folders: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    // An app started from Finder or at login gets a short search path that leaves out where
    // command line tools are usually installed: look there too.
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        folders.extend([home.join(".local/bin"), home.join(".claude/local")]);
        folders.extend([PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin")]);
        folders.extend([home.join(".npm-global/bin"), home.join("bin")]);
    }
    folders.iter().flat_map(|folder| names.iter().map(move |name| folder.join(name))).find(|path| is_program(path))
}

/// Is the `claude` command installed and signed in?
pub fn cli_signed_in() -> bool {
    let Some(exe) = exe() else {
        return false;
    };
    let Ok(mut child) = Command::new(exe).args(["auth", "status"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else {
        return false;
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
    let mut out = String::new();
    let _ = child.stdout.take().map(|mut o| o.read_to_string(&mut out));
    serde_json::from_str::<Value>(&out).is_ok_and(|v| v["loggedIn"] == true)
}

/// The instructions in a file that is written once and reused (one per wording), so that no
/// temporary file is made for every request. Named apart from the Python version's file, which
/// clears its own old ones.
fn prompt_file(system: &str) -> Result<PathBuf, ProviderError> {
    let mut hasher = DefaultHasher::new();
    system.hash(&mut hasher);
    let home = config::home();
    let path = home.join(format!("system-rs-{:012x}.txt", hasher.finish() & 0xffff_ffff_ffff));
    if !path.exists() {
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(&home)?;
            for old in std::fs::read_dir(&home)?.flatten() {
                let name = old.file_name().to_string_lossy().into_owned();
                if name.starts_with("system-rs-") && name.ends_with(".txt") {
                    let _ = std::fs::remove_file(old.path());
                }
            }
            std::fs::write(&path, system)
        };
        write().map_err(|e| ProviderError(format!("Claude Code could not be started: {e}")))?;
    }
    Ok(path)
}

fn discard(mut started: Started) {
    let _ = started.child.kill();
    std::thread::spawn(move || started.child.wait());
}

impl ClaudeCli {
    pub fn new(model: &str) -> ClaudeCli {
        ClaudeCli { model: if model.is_empty() { "opus" } else { model }.to_string(), warm: None }
    }

    fn spawn(&self, system: &str) -> Result<Started, ProviderError> {
        let exe = exe().ok_or_else(|| ProviderError("The `claude` command is not installed.".into()))?;
        // The prompt goes in a file: claude.cmd would cut a multi-line argument at the first line.
        let prompt = prompt_file(system)?;
        let mut command = Command::new(exe);
        command
            .args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages"])
            .args(["--tools", "", "--strict-mcp-config", "--setting-sources", "", "--disable-slash-commands", "--no-session-persistence"])
            .args(["--model", &self.model, "--effort", "low", "--system-prompt-file"])
            .arg(prompt)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let child = command.spawn().map_err(|e| ProviderError(format!("Claude Code could not be started: {e}")))?;
        Ok(Started { child, system: system.to_string(), born: Instant::now() })
    }

    fn take(&mut self, system: &str) -> Option<Started> {
        let mut warm = self.warm.take()?;
        let alive = matches!(warm.child.try_wait(), Ok(None));
        if alive && warm.system == system && warm.born.elapsed() < Duration::from_secs(WARM_FOR) {
            return Some(warm);
        }
        discard(warm);
        None
    }
}

impl Drop for ClaudeCli {
    fn drop(&mut self) {
        if let Some(warm) = self.warm.take() {
            discard(warm);
        }
    }
}

impl Provider for ClaudeCli {
    fn name(&self) -> String {
        format!("claude-cli:{}", self.model)
    }

    fn recipient(&self) -> Option<String> {
        Some("Anthropic (through Claude Code)".into())
    }

    fn tier(&self) -> &str {
        "high"
    }

    /// Start the program now, so that the next request does not wait for it to start (about half a
    /// second). An unused one is stopped when the next is started, or when this provider goes away.
    fn prepare(&mut self, system: &str) {
        if let Some(warm) = self.warm.as_mut() {
            let alive = matches!(warm.child.try_wait(), Ok(None));
            if alive && warm.system == system && warm.born.elapsed() < Duration::from_secs(WARM_FOR / 2) {
                return;
            }
        }
        if let Some(old) = self.warm.take() {
            discard(old);
        }
        self.warm = self.spawn(system).ok();
    }

    fn stream(&mut self, system: &str, text: &str, image_b64: Option<&str>) -> Result<Chunks, ProviderError> {
        let mut content = Vec::new();
        if let Some(image) = image_b64.filter(|i| !i.is_empty()) {
            content.push(json!({"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": image}}));
        }
        content.push(json!({"type": "text", "text": text}));
        let message = json!({"type": "user", "message": {"role": "user", "content": content}});

        let mut started = match self.take(system) {
            Some(warm) => warm,
            None => self.spawn(system)?,
        };
        let no_answer = || ProviderError("Claude Code gave no answer.".into());
        let mut stdin = started.child.stdin.take().ok_or_else(no_answer)?;
        let stdout = started.child.stdout.take().ok_or_else(no_answer)?;
        let stderr = started.child.stderr.take();
        // A broken pipe here shows up as an empty answer below, with what the program said.
        let _ = writeln!(stdin, "{message}");
        drop(stdin);

        let errors = Arc::new(Mutex::new(String::new()));
        if let Some(mut stderr) = stderr {
            let errors = errors.clone();
            std::thread::spawn(move || {
                let mut said = String::new();
                let _ = stderr.read_to_string(&mut said);
                *errors.lock().unwrap() = said;
            });
        }

        let child = Arc::new(Mutex::new(started.child));
        let timed_out = Arc::new(AtomicBool::new(false));
        let (finished, wait) = channel::<()>();
        {
            let (child, timed_out) = (child.clone(), timed_out.clone());
            std::thread::spawn(move || {
                if wait.recv_timeout(Duration::from_secs(GIVE_UP_AFTER)) == Err(RecvTimeoutError::Timeout) {
                    timed_out.store(true, Ordering::SeqCst);
                    let _ = child.lock().unwrap().kill();
                }
            });
        }
        Ok(Box::new(Reply { lines: BufReader::new(stdout).lines(), child, timed_out, errors, streamed: false, over: false, _finished: finished }))
    }
}

/// The answer of one `claude` run, passed on while it is being written. The turn ends when the model
/// says so, not when the program has finished its own closing work (2 to 3 more seconds).
struct Reply {
    lines: Lines<BufReader<ChildStdout>>,
    child: Arc<Mutex<Child>>,
    timed_out: Arc<AtomicBool>,
    errors: Arc<Mutex<String>>,
    streamed: bool,
    over: bool,
    /// Dropping this tells the give-up timer that the reply is done with.
    _finished: Sender<()>,
}

impl Reply {
    fn end(&mut self) -> Option<Result<String, ProviderError>> {
        self.over = true;
        if self.timed_out.load(Ordering::SeqCst) {
            return Some(Err(ProviderError("Claude Code did not answer within 3 minutes.".into())));
        }
        if self.streamed {
            return None; // cut off mid-answer: the agent works with what arrived
        }
        std::thread::sleep(Duration::from_millis(200)); // let the program's own last words arrive
        let said = self.errors.lock().unwrap().trim().to_string();
        let tail: String = said.chars().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect();
        Some(Err(ProviderError(scrub(&format!("Claude Code gave no answer: {tail}")))))
    }
}

impl Iterator for Reply {
    type Item = Result<String, ProviderError>;

    fn next(&mut self) -> Option<Self::Item> {
        while !self.over {
            let Some(Ok(line)) = self.lines.next() else {
                return self.end();
            };
            let Ok(event) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            match event["type"].as_str().unwrap_or("") {
                "stream_event" => {
                    let e = &event["event"];
                    if e["type"] == "content_block_delta" && e["delta"]["type"] == "text_delta" {
                        self.streamed = true;
                        return Some(Ok(e["delta"]["text"].as_str().unwrap_or("").to_string()));
                    }
                    if e["type"] == "message_stop" && self.streamed {
                        self.over = true;
                    }
                }
                "result" => {
                    self.over = true;
                    let out = event["result"].as_str().unwrap_or("").to_string();
                    if event["is_error"] == true {
                        if out.to_lowercase().contains("not logged in") || out.contains("/login") {
                            return Some(Err(ProviderError(
                                "Claude Code is not signed in. Run `claude` in a terminal and type /login, then try again.".into(),
                            )));
                        }
                        let start: String = out.chars().take(300).collect();
                        return Some(Err(ProviderError(scrub(&format!("Claude Code failed: {start}")))));
                    }
                    if !self.streamed && !out.is_empty() {
                        return Some(Ok(out));
                    }
                }
                _ => {}
            }
        }
        None
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        // Nothing is saved by the program (no session persistence), so it can simply be stopped.
        let child = self.child.clone();
        std::thread::spawn(move || {
            let mut child = child.lock().unwrap();
            let _ = child.kill();
            let _ = child.wait();
        });
    }
}
