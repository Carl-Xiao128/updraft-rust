//! The safety gate. Every action passes through `check` before it runs.
//!
//! Three outcomes:
//!   allow    run it
//!   confirm  ask the user first (things that cannot be undone, or that run things)
//!   deny     never run it (password fields, scripts, shells, guide mode acting)
//!
//! The gate is rule based and offline, and it assumes the model may have been talked into
//! anything by text on the screen. A model can ask for more caution with an `ask` line; it can
//! never get less.

use std::net::Ipv6Addr;
use std::sync::LazyLock;

use regex::Regex;

use crate::grammar::Action;
use crate::{first_chars, is_space, py_repr, strip, words};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Allow,
    Confirm,
    Deny,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Allow => "allow",
            Outcome::Confirm => "confirm",
            Outcome::Deny => "deny",
        }
    }
}

pub const MODES: [&str; 3] = ["dry-run", "drive", "guide"];
pub const CONFIRM_LEVELS: [&str; 3] = ["always", "risky", "never"];
const SHOWN_CHARS: usize = 600;

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a pattern of the gate")
}

// Words on a button or field that mean "this cannot be taken back" or "this runs something".
static RISKY_NAME: LazyLock<Regex> = LazyLock::new(|| {
    re(concat!(
        r"(?i)\b(send|submit|post|publish|reply all|tweet|share|",
        r"delete|remove|erase|discard|empty|format|uninstall|reset|wipe|",
        r"pay|buy|purchase|order|checkout|check out|subscribe|donate|transfer|",
        r"confirm|sign in|log in|login|sign out|log out|sign up|register|",
        r"accept|agree|allow|authorize|grant|install|run|yes|overwrite|replace|",
        r"shut down|restart|command prompt|powershell|terminal)\b",
        r"|发送|提交|发布|删除|移除|清空|卸载|支付|付款|购买|下单|确认|登录|注册|同意|允许|安装|运行",
    ))
});

// Key combos that close, delete, lock or launch without asking.
const RISKY_KEYS: &[&[&str]] = &[
    &["alt", "f4"], &["shift", "alt", "f4"], &["ctrl", "w"], &["ctrl", "shift", "w"], &["ctrl", "f4"],
    &["shift", "delete"], &["ctrl", "shift", "delete"], &["delete"], &["ctrl", "d"],
    &["win", "l"], &["ctrl", "alt", "delete"], &["ctrl", "enter"], &["ctrl", "shift", "enter"],
    &["win", "r"], &["win", "x"], &["ctrl", "shift", "esc"], &["alt", "s"],
    // macOS, where "win" is the Command key: close, quit, log out, force quit, lock, move to the
    // Trash, empty it, send, and Spotlight (which launches what is typed).
    &["win", "w"], &["shift", "win", "w"], &["alt", "win", "w"], &["win", "q"], &["shift", "win", "q"],
    &["alt", "win", "esc"], &["ctrl", "win", "q"], &["win", "delete"], &["win", "backspace"],
    &["shift", "win", "backspace"], &["shift", "alt", "win", "backspace"], &["win", "enter"],
    &["shift", "win", "enter"], &["shift", "win", "d"], &["win", "space"], &["alt", "win", "space"],
];

// Programs whose console window runs what is typed. They can also host an ordinary window, so
// these count only with a console window class (or none known).
const CONSOLE_HOSTS: &[&str] = &[
    "cmd.exe", "powershell.exe", "pwsh.exe", "windowsterminal.exe", "conhost.exe", "wt.exe", "bash.exe", "wsl.exe",
    "mintty.exe", "openconsole.exe",
];
const CONSOLE_CLASSES: &[&str] =
    &["consolewindowclass", "cascadia_hosting_window_class", "pseudoconsolewindow", "mintty", "virtualconsoleclass"];
// Programs where typed text is run or launched whatever the window looks like.
const RUNNERS: &[&str] = &[
    "regedit.exe", "mmc.exe", "python.exe", "pythonw.exe", "node.exe", "wscript.exe", "cscript.exe",
    "searchhost.exe", "searchapp.exe", "startmenuexperiencehost.exe", "powertoys.powerlauncher.exe",
    "flow.launcher.exe", "taskschd.exe", "alacritty.exe", "wezterm-gui.exe", "putty.exe", "ubuntu.exe",
    "git-bash.exe",
    // macOS programs are known by bundle identifier: terminals, script runners and launchers.
    "com.apple.terminal", "com.googlecode.iterm2", "dev.warp.warp-stable", "org.alacritty", "net.kovidgoyal.kitty",
    "com.github.wez.wezterm", "com.mitchellh.ghostty", "co.zeit.hyper", "com.apple.scripteditor2",
    "com.apple.automator", "com.apple.spotlight", "com.raycast.macos", "com.runningwithcrayons.alfred",
];
const BROWSERS: &[&str] = &[
    "chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "opera.exe", "vivaldi.exe", "arc.exe",
    "com.apple.safari", "com.google.chrome", "org.mozilla.firefox", "com.microsoft.edgemac",
    "company.thebrowser.browser", "com.brave.browser", "com.operasoftware.opera", "com.vivaldi.vivaldi",
];
const FILE_PLACES: &[&str] = &["explorer.exe", "com.apple.finder"];
const ENTER_OPENS: &[&str] = &["explorer.exe"]; // in Finder, Enter renames; these open:
const FINDER_OPENS: &[&[&str]] = &[&["win", "o"], &["win", "down"], &["shift", "win", "o"]];
const DIALOG_CLASS: &str = "#32770";
const SAFE_KEYS: &[&[&str]] = &[&["tab"], &["shift", "tab"], &["esc"]];

static RUN_TITLES: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^(run|运行)$"));
static TERMINAL_NAME: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b(terminal|console|command prompt|powershell|bash|shell|repl)\b"));
static ADDRESS_NAME: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\baddress\b|地址"));

const EXEC_EXT: &str = concat!(
    "bat|cmd|ps1|psm1|vbs|vbe|js|jse|wsf|wsh|hta|scr|pif|msi|msp|reg|lnk|url|",
    "jar|py|pyw|sh|com|cpl|dll|exe|appx|msix|inf|gadget|application|",
    "app|command|tool|scpt|scptd|applescript|workflow|action|pkg|mpkg|dmg|zsh|bash|fish|rb|pl|terminal",
);
static SCRIPT_EXT: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"(?i)\.({EXEC_EXT})[\s\x1c-\x1f]*$")));
static EXEC_NAME: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"(?i)\.({EXEC_EXT})\b")));
static OPEN_BLOCKED: LazyLock<Regex> = LazyLock::new(|| {
    re(concat!(
        r"(?i)powershell|command prompt|terminal|registry|regedit|\bcmd\b|\bwsl\b|\bbash\b|\brun\b|",
        r"\bpython\b|\bidle\b|node\.?js|\bnode\b|task scheduler|power automate|",
        r"system configuration|hyper-v|remote desktop|quick assist|computer management|",
        r"windows tools|administrative|services|event viewer|ubuntu|debian|developer|",
        r"script editor|automator|\biterm|\bwarp\b|\bkitty\b|ghostty|alacritty|wezterm|\bhyper\b|",
        r"\bshortcuts\b|\bconsole\b|disk utility|keychain access|directory utility|boot camp|",
        r"osascript|\bzsh\b|\bfish\b|\bperl\b|\bruby\b|\bsh\b",
    ))
});
static SCHEME: LazyLock<Regex> = LazyLock::new(|| re(r"^[a-z][a-z0-9+.-]*:"));
static DRIVE_PATH: LazyLock<Regex> = LazyLock::new(|| re(r"^[a-z]:[\\/]"));
static ARGUMENT: LazyLock<Regex> = LazyLock::new(|| re(r"[\s\x1c-\x1f][-/]\w"));

/// What the gate knows about where an action would land.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Context {
    pub mode: String,
    /// The person's own words for this task.
    pub request: String,
    /// Name of the UI element under the action.
    pub target_name: String,
    pub target_type: String,
    pub target_password: bool,
    pub focus_password: bool,
    /// Name of the element with keyboard focus.
    pub focus_name: String,
    /// Foreground process file name (bundle identifier on macOS), lower case.
    pub process: String,
    pub window_title: String,
    /// Empty when unknown.
    pub window_class: String,
    pub confirm_risky: bool,
    /// Which confirmations are put to the person: always | risky | never.
    pub confirm: String,
}

impl Default for Context {
    fn default() -> Self {
        Context {
            mode: "dry-run".into(),
            request: String::new(),
            target_name: String::new(),
            target_type: String::new(),
            target_password: false,
            focus_password: false,
            focus_name: String::new(),
            process: String::new(),
            window_title: String::new(),
            window_class: String::new(),
            confirm_risky: true,
            confirm: "always".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub outcome: Outcome,
    pub reason: String,
    /// An everyday step (open an app, press Enter after typing), not one that cannot be undone.
    pub routine: bool,
}

impl Verdict {
    pub fn ok(&self) -> bool {
        self.outcome == Outcome::Allow
    }
}

fn allow() -> Verdict {
    Verdict { outcome: Outcome::Allow, reason: String::new(), routine: false }
}

fn confirm(reason: String) -> Verdict {
    Verdict { outcome: Outcome::Confirm, reason, routine: false }
}

fn routine(reason: String) -> Verdict {
    Verdict { outcome: Outcome::Confirm, reason, routine: true }
}

fn deny(reason: impl Into<String>) -> Verdict {
    Verdict { outcome: Outcome::Deny, reason: reason.into(), routine: false }
}

fn is_combo(keys: &[String], list: &[&[&str]]) -> bool {
    list.iter().any(|combo| combo.len() == keys.len() && combo.iter().zip(keys).all(|(a, b)| a == b))
}

/// Why text typed here would be executed or launched; "" when it would not.
pub fn runs_what_is_typed(ctx: &Context) -> String {
    let cls = ctx.window_class.to_lowercase();
    let console_class = CONSOLE_CLASSES.contains(&cls.as_str());
    if console_class || (CONSOLE_HOSTS.contains(&ctx.process.as_str()) && cls.is_empty()) {
        return "a command window".into();
    }
    if RUNNERS.contains(&ctx.process.as_str()) {
        return ctx.process.clone();
    }
    if RUN_TITLES.is_match(strip(&ctx.window_title)) {
        return "the Run box".into();
    }
    for name in [&ctx.focus_name, &ctx.target_name] {
        if TERMINAL_NAME.is_match(name) {
            return "a terminal".into();
        }
        if ADDRESS_NAME.is_match(name) && !BROWSERS.contains(&ctx.process.as_str()) {
            return "an address bar, which can start programs".into();
        }
    }
    String::new()
}

fn file_place(ctx: &Context) -> bool {
    FILE_PLACES.contains(&ctx.process.as_str()) || ctx.window_class == DIALOG_CLASS
}

/// What the gate says about one action. Refusals never depend on the person's settings; how often
/// Updraft stops to ask does: "always" asks for everything below, "risky" only for what cannot be
/// undone or runs something, "never" for nothing.
pub fn check(a: &Action, ctx: &Context) -> Verdict {
    let verdict = check_rules(a, ctx);
    if verdict.outcome == Outcome::Confirm && (ctx.confirm == "never" || (ctx.confirm == "risky" && verdict.routine)) {
        return allow();
    }
    verdict
}

fn check_rules(a: &Action, ctx: &Context) -> Verdict {
    let verb = a.verb.as_str();
    if matches!(verb, "say" | "done" | "wait" | "point" | "box" | "arrow" | "clear" | "ask") {
        return allow();
    }
    if ctx.mode == "guide" {
        return deny("Guide mode only explains and points; it never acts");
    }
    if !MODES.contains(&ctx.mode.as_str()) {
        return deny(format!("unknown mode {}", py_repr(&ctx.mode)));
    }
    if verb == "open" {
        return check_open(&a.text, &ctx.request);
    }

    let runner = runs_what_is_typed(ctx);
    let target = strip(&ctx.target_name);

    if verb == "type" {
        if ctx.target_password || ctx.focus_password {
            return deny("password fields are yours to fill in; Updraft never types into them");
        }
        let length = a.text.chars().count();
        if length > 2000 {
            return deny("text over 2,000 characters; split it");
        }
        if !runner.is_empty() {
            if length > SHOWN_CHARS {
                return deny(format!("too much text to show you before running it in {runner}"));
            }
            return confirm(format!("type this into {runner}:\n\n{}", a.text));
        }
        if file_place(ctx) && EXEC_NAME.is_match(&a.text) {
            return confirm(format!("type a program or script name: {}", first_chars(&a.text, SHOWN_CHARS)));
        }
        if a.text.contains(['\r', '\n']) && ctx.confirm_risky {
            return routine("type text that contains Enter, which may send it".into());
        }
        return allow();
    }

    if verb == "key" {
        // An empty combination cannot come from the grammar; refuse it rather than guess.
        let Some(last) = a.keys.last().map(String::as_str) else {
            return deny("empty key");
        };
        let combo = a.keys.join("+");
        if ctx.focus_password && !is_combo(&a.keys, SAFE_KEYS) {
            return deny("a password field has focus; Updraft does not type there");
        }
        if is_combo(&a.keys, RISKY_KEYS) {
            return confirm(format!("press {combo}"));
        }
        if !runner.is_empty() && !is_combo(&a.keys, SAFE_KEYS) {
            return confirm(format!("press {combo} in {runner}"));
        }
        if last == "enter" || last == "space" {
            let focus = strip(&ctx.focus_name);
            if ctx.confirm_risky && !focus.is_empty() && RISKY_NAME.is_match(focus) {
                return confirm(format!("press {combo} on “{}”", first_chars(focus, 60)));
            }
            if EXEC_NAME.is_match(focus) {
                return confirm(format!("open “{}”", first_chars(focus, 60)));
            }
            if last == "enter" && ctx.window_class == DIALOG_CLASS {
                return confirm(format!("press Enter in the dialog “{}”", first_chars(&ctx.window_title, 60)));
            }
            if last == "enter" && ENTER_OPENS.contains(&ctx.process.as_str()) {
                return confirm("press Enter in File Explorer, which opens what is selected".into());
            }
        }
        if is_combo(&a.keys, FINDER_OPENS) && ctx.process == "com.apple.finder" {
            return confirm(format!("press {combo} in Finder, which opens what is selected"));
        }
        return allow();
    }

    if verb == "click" || verb == "drag" {
        let shown = first_chars(target, 60);
        if !runner.is_empty() {
            let named = if target.is_empty() { String::new() } else { format!(": “{shown}”") };
            return confirm(format!("{verb} in {runner}{named}"));
        }
        if !target.is_empty() && EXEC_NAME.is_match(target) {
            return confirm(format!("{verb} the program or script “{shown}”"));
        }
        if verb == "click" && a.double && file_place(ctx) {
            let what = if shown.is_empty() { "the item under the pointer" } else { shown };
            return confirm(format!("open “{what}”"));
        }
        if ctx.confirm_risky && !target.is_empty() && RISKY_NAME.is_match(target) {
            return confirm(format!("{verb} “{shown}”"));
        }
        return allow();
    }

    allow() // move, scroll
}

/// The parts of a web address the gate looks at, split the way Python's `urlsplit` splits them.
struct WebAddress<'a> {
    host: String,
    has_user: bool,
    path: &'a str,
    query: &'a str,
    fragment: &'a str,
}

/// `None` when the address cannot be read. (Python raises on a bad bracketed host; here that is
/// simply a malformed address, which the gate refuses.)
fn web_address(t: &str) -> Option<WebAddress<'_>> {
    let rest = &t[t.find("://")? + 3..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (netloc, rest) = rest.split_at(end);
    let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (userinfo, hostinfo) = match netloc.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, netloc),
    };
    let host = if netloc.contains(['[', ']']) {
        let inner = hostinfo.strip_prefix('[')?.split_once(']')?.0;
        inner.parse::<Ipv6Addr>().ok()?;
        inner
    } else {
        hostinfo.split(':').next().unwrap_or("")
    };
    let has_user = userinfo.is_some_and(|info| match info.split_once(':') {
        Some((user, password)) => !user.is_empty() || !password.is_empty(),
        None => !info.is_empty(),
    });
    Some(WebAddress { host: host.to_lowercase(), has_user, path, query, fragment })
}

fn check_open(target: &str, request: &str) -> Verdict {
    let t = strip(target);
    let low = t.to_lowercase();
    let said = words(&request.to_lowercase()).join(" ");
    if t.is_empty() {
        return deny("nothing to open");
    }
    if t.contains(['\r', '\n', '\t']) {
        return deny("open takes one name on one line");
    }
    if low.starts_with("\\\\") || low.starts_with("//") {
        return deny("Updraft does not open network paths");
    }
    if low.starts_with("http://") || low.starts_with("https://") {
        if t.chars().any(is_space) {
            return deny("a web address cannot contain spaces");
        }
        let Some(parts) = web_address(t) else {
            return deny("that web address is malformed");
        };
        if parts.host.is_empty() || parts.has_user {
            return deny("that web address is malformed");
        }
        if SCRIPT_EXT.is_match(parts.path) {
            return deny("Updraft does not download programs or scripts");
        }
        let after_scheme = low.split_once("://").map(|(_, rest)| rest).unwrap_or("").trim_end_matches('/');
        if said.contains(&low) || said.contains(after_scheme) {
            return allow();
        }
        const COMMON: [&str; 8] = ["www", "com", "org", "net", "io", "co", "app", "dev"];
        let named = parts
            .host
            .split('.')
            .any(|label| !COMMON.contains(&label) && label.chars().count() >= 3 && said.contains(label));
        if named && parts.query.is_empty() && parts.fragment.is_empty() {
            return allow();
        }
        return routine(format!("open a web address you did not name:\n\n{}", first_chars(t, SHOWN_CHARS)));
    }
    if SCHEME.is_match(&low) && !DRIVE_PATH.is_match(&low) {
        let scheme = low.split(':').next().unwrap_or("");
        return deny(format!("only http and https links can be opened, not {scheme}:"));
    }
    if OPEN_BLOCKED.is_match(&low) {
        return deny("Updraft does not open command shells, interpreters or admin tools");
    }
    if SCRIPT_EXT.is_match(&low) {
        return deny("Updraft does not open scripts or programs by file path");
    }
    if t.contains(['|', '&', ';', '<', '>', '^', '%', '`', '$', '"', '*', '?']) || ARGUMENT.is_match(t) {
        return deny("open takes one app, folder or web address, with no arguments");
    }
    if said.contains(&low) {
        return allow();
    }
    routine(format!("open “{}”, which you did not name", first_chars(t, 80)))
}

/// Is this the name of something `open` never starts (a shell, an interpreter, an admin tool)?
pub fn never_open(name: &str) -> bool {
    OPEN_BLOCKED.is_match(name)
}

/// A name from the screen made safe to place in a prompt: one line, no quotes.
pub fn clean(text: &str, limit: usize) -> String {
    let one_line = words(text).join(" ").replace('"', "'");
    first_chars(&one_line, limit).to_string()
}

const BAD_STARTS: [&str; 6] = ["refused", "error", "failed", "not understood", "you said no", "stopped"];

/// Did this step or request end badly? One rule for the panel, the history and Live.
pub fn went_wrong(outcome: &str) -> bool {
    let low = strip(outcome).to_lowercase();
    BAD_STARTS.iter().any(|start| low.starts_with(start))
}

static SECRET_PREFIXED: LazyLock<Regex> =
    LazyLock::new(|| re(r"\b(sk|pk|rk|ghp|gho|ghs|github_pat|xox[abprs])[-_][A-Za-z0-9_-]{8,}"));
static SECRET_CLOUD: LazyLock<Regex> = LazyLock::new(|| re(r"\b(AKIA|ASIA)[A-Z0-9]{12,}\b"));
static SECRET_BEARER: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(bearer[\s\x1c-\x1f]+)[A-Za-z0-9._~+/=-]{12,}"));
static SECRET_LONG: LazyLock<Regex> = LazyLock::new(|| re(r"\b[A-Za-z0-9_-]{32,}\b"));

/// Remove anything shaped like a secret from text that is shown or logged.
pub fn scrub(text: &str) -> String {
    let text = SECRET_PREFIXED.replace_all(text, "[redacted]");
    let text = SECRET_CLOUD.replace_all(&text, "[redacted]");
    let text = SECRET_BEARER.replace_all(&text, "${1}[redacted]");
    SECRET_LONG.replace_all(&text, "[redacted]").into_owned()
}
