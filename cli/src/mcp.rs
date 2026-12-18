//! `updraft-rs mcp`: the tool server on standard input and output, one JSON message a line.

use std::io::{BufRead, Write};
use std::sync::atomic::Ordering;

use updraft_core::agent::Agent;
use updraft_core::config;
use updraft_core::desktop::{Desktop, FakeDesktop};
use updraft_core::mcp::Server;

/// Ask the person in a dialog of the system's own. The question travels as an argument, never as
/// script text. No answer, or no way to ask: no.
fn ask(question: &str) -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    let script = "on run argv\ntry\ndisplay dialog (item 1 of argv) with title \"Updraft\" buttons {\"No\", \"Yes\"} default button \"No\" giving up after 60\n\
                  return button returned of result\non error\nreturn \"No\"\nend try\nend run";
    std::process::Command::new("/usr/bin/osascript")
        .args(["-e", script, "--", question])
        .output()
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "Yes")
}

pub fn serve(args: &[String]) -> Result<bool, String> {
    let pretend = args.iter().any(|arg| arg == "--pretend");
    let cfg = config::load();
    let desk: Box<dyn Desktop> = if pretend { Box::new(FakeDesktop::new(crate::pretend_controls())) } else { crate::real_desktop()? };
    let mut agent = Agent::new(cfg, desk, None);
    agent.confirm = Some(Box::new(ask));
    agent.consent = Some(Box::new(|_| true)); // nothing is sent anywhere by Updraft here: the client reads the results
    let mut server = Server::new(agent, if cfg!(target_os = "macos") { "Mac" } else { "Windows PC" });
    if pretend {
        server.agent.cfg.set("mode", serde_json::json!("dry-run"));
    }

    // Esc twice: stop, and stay stopped until the person says to go on.
    #[cfg(target_os = "macos")]
    if !pretend {
        use std::sync::Mutex;
        use std::time::{Duration, Instant};
        let (stopped, stop_now, last) = (server.stopped.clone(), server.agent.stopper(), Mutex::new(None::<Instant>));
        updraft_macos::keys::watch(move |code, down| {
            if code == updraft_macos::keys::ESCAPE && down {
                let mut last = last.lock().unwrap();
                if last.is_some_and(|at| at.elapsed() < Duration::from_millis(600)) {
                    stopped.store(true, Ordering::SeqCst);
                    stop_now.store(true, Ordering::SeqCst);
                    *last = None;
                } else {
                    *last = Some(Instant::now());
                }
            }
        });
    }

    // The protocol owns standard output: nothing else is printed there.
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(message) = serde_json::from_str::<serde_json::Value>(line.trim()) else { continue };
        if let Some(answer) = server.handle(&message) {
            if writeln!(out, "{answer}").and_then(|()| out.flush()).is_err() {
                break;
            }
        }
    }
    let _ = server.stopped.load(Ordering::SeqCst);
    Ok(true)
}
