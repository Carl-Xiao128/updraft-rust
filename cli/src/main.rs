//! `updraft-rs`: the Rust version's command line.
//!
//! This stage has no system layer yet, so `run` works on a pretend desktop: nothing is captured and
//! nothing is pressed, whatever the mode. The model, the safety gate and the loop are the real ones.

use std::io::{BufRead, IsTerminal, Write};
use std::process::ExitCode;
use std::time::Instant;

use updraft_core::agent::Agent;
use updraft_core::config::{self, Settings};
use updraft_core::desktop::{el, Element, FakeDesktop};
use updraft_core::safety::MODES;

const HELP: &str = "updraft-rs: Updraft's Rust version (in progress)

  updraft-rs run \"TEXT\" [--mode dry-run|drive|guide] [--provider SPEC] [--yes]
                           run one request and exit; --yes agrees to share the screen with the model
  updraft-rs config        show the settings
  updraft-rs set NAME VALUE  change a setting
  updraft-rs doctor        check the setup
  updraft-rs --version

Providers: auto, demo, claude-cli:<model>, anthropic:<model>, openai:<model>, openrouter:<model>,
ollama:<model>, compatible:<model>. Settings and keys are the Python version's (~/.updraft).";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let outcome = match args.first().map(String::as_str) {
        Some("run") => run(&args[1..]),
        Some("config") => show_config(),
        Some("set") => set(&args[1..]),
        Some("doctor") => doctor(),
        Some("--version" | "-V") => {
            println!("updraft-rs {}", env!("CARGO_PKG_VERSION"));
            Ok(true)
        }
        Some("help" | "--help" | "-h") | None => {
            println!("{HELP}");
            Ok(true)
        }
        Some(other) => Err(format!("there is no command called {other}; try `updraft-rs help`")),
    };
    match outcome {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(2)
        }
    }
}

fn yes_or_no(question: &str) -> bool {
    if !std::io::stdin().is_terminal() {
        println!("{question} -> no (nobody is at the keyboard to answer)");
        return false;
    }
    print!("{question} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    let _ = std::io::stdin().lock().read_line(&mut answer);
    matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
}

/// What the pretend desktop shows: a text editor with a few controls, enough for a model to plan against.
fn pretend_controls() -> Vec<Element> {
    let place = |mut e: Element, left: i64, top: i64, right: i64, bottom: i64| {
        (e.left, e.top, e.right, e.bottom) = (left, top, right, bottom);
        e
    };
    vec![
        place(el(1, "MenuItem", "File"), 10, 30, 50, 52),
        place(el(2, "MenuItem", "Edit"), 54, 30, 94, 52),
        place(el(3, "Document", "Text editor"), 0, 60, 1920, 1040),
        place(el(4, "Button", "Close"), 1870, 0, 1920, 30),
    ]
}

fn run(args: &[String]) -> Result<bool, String> {
    let mut cfg = config::load();
    let (mut text, mut provider, mut agree) = (None, None, false);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--mode" => {
                let mode = rest.next().ok_or("--mode needs a value")?;
                if !MODES.contains(&mode.as_str()) {
                    return Err(format!("--mode is one of: {}", MODES.join(", ")));
                }
                cfg.set("mode", serde_json::json!(mode));
            }
            "--provider" => provider = Some(rest.next().ok_or("--provider needs a value")?.clone()),
            "--yes" => agree = true,
            flag if flag.starts_with("--") => return Err(format!("run has no option {flag}")),
            words if text.is_none() => text = Some(words.to_string()),
            _ => return Err("put the request in quotes: updraft-rs run \"open notepad\"".into()),
        }
    }
    let text = text.ok_or("run needs a request: updraft-rs run \"open notepad\"")?;
    let spec = provider.unwrap_or_else(|| cfg.text("provider").to_string());
    let model = updraft_models::make(&spec, &cfg).map_err(|e| e.0)?;

    println!("(pretend desktop: nothing is captured or pressed; the model gets a list of controls and no picture)");
    println!("model: {}   mode: {}", model.name(), cfg.text("mode"));
    let desk = FakeDesktop::new(pretend_controls());
    let state = desk.state.clone();
    let mut agent = Agent::new(cfg, Box::new(desk), Some(model));
    agent.log_dir = Some(config::home().join("logs-rs"));
    agent.confirm = Some(Box::new(yes_or_no));
    agent.consent = Some(Box::new(move |who| agree || yes_or_no(&format!("Share the screen with {who}?"))));
    agent.on_settings_changed = Some(Box::new(|cfg: &Settings| {
        if let Err(e) = config::save(cfg) {
            eprintln!("the settings could not be saved: {e}");
        }
    }));
    let started = Instant::now();
    agent.on_event = Some(Box::new(move |kind, text| println!("{:6.2}s  {kind:6} {text}", started.elapsed().as_secs_f64())));
    let result = agent.run(&text);
    let calls = state.lock().unwrap().calls.len();
    println!("{} step(s), {} action(s) reached the pretend desktop, {:.2} s", result.steps.len(), calls, started.elapsed().as_secs_f64());
    Ok(result.ok)
}

fn show_config() -> Result<bool, String> {
    let cfg = config::load();
    println!("{}", config::path().display());
    let width = cfg.values.keys().map(String::len).max().unwrap_or(0);
    for (name, value) in &cfg.values {
        println!("  {name:width$}  {value}");
    }
    Ok(true)
}

fn set(args: &[String]) -> Result<bool, String> {
    let [name, value] = args else {
        return Err("set needs a name and a value: updraft-rs set mode dry-run".into());
    };
    let mut cfg = config::load();
    cfg.set_from_text(name, value)?;
    if name == "mode" && !MODES.contains(&value.as_str()) {
        return Err(format!("mode is one of: {}", MODES.join(", ")));
    }
    config::save(&cfg).map_err(|e| format!("the settings could not be saved: {e}"))?;
    println!("{name} = {}", cfg.values[name.as_str()]);
    Ok(true)
}

fn doctor() -> Result<bool, String> {
    let cfg = config::load();
    println!("updraft-rs {}", env!("CARGO_PKG_VERSION"));
    println!("settings      {}{}", config::path().display(), if config::path().exists() { "" } else { " (not there yet: defaults)" });
    println!("mode          {}   asks: {}", cfg.text("mode"), cfg.text("confirm"));
    for (vendor, env) in config::KEY_ENV {
        if !config::get_key(vendor).is_empty() {
            println!("key           {vendor}: found ({env})"); // never the key itself
        }
    }
    let signed_in = updraft_models::cli_signed_in();
    println!("claude        {}", if signed_in { "installed and signed in" } else { "not installed, or not signed in" });
    let spec = cfg.text("provider");
    let resolved = if matches!(spec, "" | "auto") { updraft_models::resolve_auto() } else { spec.to_string() };
    println!("planner       {spec} -> {resolved}");
    println!("desktop       none yet: this stage of the Rust version acts on a pretend desktop only");
    Ok(true)
}
