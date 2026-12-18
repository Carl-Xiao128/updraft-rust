//! The Python tests for the grammar and the safety gate (tests/test_core.py), as Rust tests.
//! The wide comparison against Python itself is rust/parity.py.

use updraft_core::grammar::{parse_keys, parse_line, Action, LineSplitter};
use updraft_core::safety::{check, scrub, Context, Outcome};

fn a(line: &str) -> Action {
    parse_line(line).expect("parses").expect("is a command")
}

fn drive() -> Context {
    Context { mode: "drive".into(), ..Context::default() }
}

fn outcome(line: &str, ctx: &Context) -> Outcome {
    check(&a(line), ctx).outcome
}

// ------------------------------------------------------------- grammar

#[test]
fn click_forms() {
    let c = a("click 10 20 right double");
    assert_eq!((c.x, c.y, c.button.as_str(), c.double), (Some(10), Some(20), "right", true));
    assert_eq!(a("click #4").element, Some(4));
    assert_eq!(a("- click 5.6 7.2").x, Some(6));
    assert!(parse_line("click 10").is_err());
    assert!(parse_line("click 10 20 sideways").is_err());
}

#[test]
fn text_verbs_keep_text_verbatim() {
    assert_eq!(a(r#"type "a\nb \"q\" C:\\Users""#).text, "a\nb \"q\" C:\\Users");
    assert_eq!(a("say I'm done").text, "I'm done");
    let t = a(r#"type #3 "hi there""#);
    assert_eq!((t.element, t.text.as_str()), (Some(3), "hi there"));
    assert_eq!(a(r#"type "rm -rf / ; echo""#).text, "rm -rf / ; echo");
    assert!(parse_line(r#"type """#).is_err());
}

#[test]
fn prose_and_fences_are_ignored() {
    for line in ["", "```", "Sure, I will click the button.", "Here are the steps:"] {
        assert_eq!(parse_line(line), Ok(None), "{line}");
    }
}

#[test]
fn keys() {
    assert_eq!(parse_keys("Ctrl+Shift+T").unwrap(), ["ctrl", "shift", "t"]);
    assert_eq!(parse_keys("shift+ctrl+t").unwrap(), ["ctrl", "shift", "t"]);
    assert_eq!(parse_keys("cmd+d").unwrap(), ["win", "d"]);
    assert_eq!(parse_keys("ctrl++").unwrap(), ["ctrl", "+"]);
    assert_eq!(parse_keys("Return").unwrap(), ["enter"]);
    for bad in ["ctrl+a+b", "ctrl+banana", ""] {
        assert!(parse_keys(bad).is_err(), "{bad}");
    }
}

#[test]
fn scroll_and_box() {
    let s = a("scroll 5 6 down 3");
    assert_eq!((s.x, s.y, s.direction.as_str(), s.amount), (Some(5), Some(6), "down", 3));
    assert_eq!(a("scroll up").amount, 3);
    assert_eq!(a("scroll down 9999").amount, 50);
    let b = a(r#"box 1 2 30 40 "look here""#);
    assert_eq!((b.x, b.y, b.x2, b.y2, b.text.as_str()), (Some(1), Some(2), Some(30), Some(40), "look here"));
}

#[test]
fn line_splitter_streams() {
    let mut s = LineSplitter::new();
    assert!(s.feed("click 1").is_empty());
    assert_eq!(s.feed("0 20\nkey ct"), ["click 10 20"]);
    assert!(s.feed("rl+s").is_empty());
    assert_eq!(s.flush(), ["key ctrl+s"]);
}

#[test]
fn only_ascii_digits_are_numbers() {
    // stricter than Python on purpose: digits of other scripts are not coordinates or element numbers
    assert!(parse_line("click ９ ９").is_err());
    assert!(parse_line("click #９").is_err());
}

// ------------------------------------------------------------- safety gate

#[test]
fn guide_never_acts() {
    let guide = Context { mode: "guide".into(), ..Context::default() };
    for line in ["click 1 1", r#"type "x""#, "key enter", r#"open "notepad""#, "scroll down", "drag 1 1 2 2"] {
        assert_eq!(outcome(line, &guide), Outcome::Deny, "{line}");
    }
    for line in [r#"point 1 1 "x""#, r#"say "hi""#, "box 1 1 2 2", r#"done "x""#] {
        assert_eq!(outcome(line, &guide), Outcome::Allow, "{line}");
    }
}

#[test]
fn password_fields() {
    let focus = Context { focus_password: true, ..drive() };
    let target = Context { target_password: true, ..drive() };
    assert_eq!(outcome(r#"type "hunter2""#, &focus), Outcome::Deny);
    assert_eq!(outcome(r#"type #1 "hunter2""#, &target), Outcome::Deny);
    assert_eq!(outcome("key a", &focus), Outcome::Deny);
    assert_eq!(outcome("key tab", &focus), Outcome::Allow);
}

#[test]
fn password_fields_are_refused_whatever_the_confirm_setting() {
    for level in ["always", "risky", "never"] {
        let ctx = Context { focus_password: true, confirm: level.into(), confirm_risky: false, ..drive() };
        assert_eq!(outcome(r#"type "hunter2""#, &ctx), Outcome::Deny, "{level}");
        assert_eq!(outcome("key a", &ctx), Outcome::Deny, "{level}");
    }
}

#[test]
fn risky_things_ask() {
    for line in ["key alt+f4", "key ctrl+w", "key shift+delete", "key win+r", "key delete"] {
        assert_eq!(outcome(line, &drive()), Outcome::Confirm, "{line}");
    }
    for name in ["Send", "Delete forever", "Pay now", "Place order", "发送", "Sign in", "Uninstall"] {
        let ctx = Context { target_name: name.into(), ..drive() };
        assert_eq!(outcome("click 1 1", &ctx), Outcome::Confirm, "{name}");
    }
    for name in ["Search", "File", "Bold", "Sender name", "Resend settings later"] {
        let ctx = Context { target_name: name.into(), ..drive() };
        assert_eq!(outcome("click 1 1", &ctx), Outcome::Allow, "{name}");
    }
    assert_eq!(outcome("key ctrl+s", &drive()), Outcome::Allow);
}

#[test]
fn shells_ask_before_typing() {
    for process in ["cmd.exe", "powershell.exe", "windowsterminal.exe"] {
        let ctx = Context { process: process.into(), ..drive() };
        assert_eq!(outcome(r#"type "del /s *""#, &ctx), Outcome::Confirm, "{process}");
        assert_eq!(outcome("key enter", &ctx), Outcome::Confirm, "{process}");
    }
    let run_box = Context { process: "explorer.exe".into(), window_title: "Run".into(), ..drive() };
    assert_eq!(outcome(r#"type "cmd /c calc""#, &run_box), Outcome::Confirm);
}

#[test]
fn never_asking_still_refuses_shells_and_scripts() {
    let ctx = Context { confirm: "never".into(), request: "do it".into(), ..drive() };
    for target in ["cmd", "PowerShell", "payload.ps1", "setup.exe", "javascript:alert(1)"] {
        assert_eq!(outcome(&format!(r#"open "{target}""#), &ctx), Outcome::Deny, "{target}");
    }
}

#[test]
fn open_rules() {
    use Outcome::{Allow, Deny};
    let said = r"please open notepad, https://example.com/a?b=1, downloads and c:\users\me\documents";
    let ctx = Context { request: said.into(), ..drive() };
    let cases = [
        ("notepad", Allow), ("https://example.com/a?b=1", Allow), ("Downloads", Allow),
        (r"C:\Users\me\Documents", Allow),
        ("cmd", Deny), ("PowerShell", Deny), (r"C:\x\evil.bat", Deny), ("payload.ps1", Deny),
        ("notepad /p secret.txt", Deny), ("calc & del x", Deny), ("javascript:alert(1)", Deny),
        ("file:///c:/x.hta", Deny), ("ms-settings:privacy", Deny), ("https://a.com b", Deny),
        ("setup.exe", Deny), ("mailto:a@b.c", Deny),
    ];
    for (target, want) in cases {
        let line = format!(r#"open "{}""#, target.replace('\\', r"\\"));
        assert_eq!(outcome(&line, &ctx), want, "{target}");
    }
}

#[test]
fn a_malformed_web_address_is_refused_not_a_crash() {
    for target in ["http://[::1", "http://[nope]/", "https://user:pw@github.com"] {
        assert_eq!(outcome(&format!(r#"open "{target}""#), &drive()), Outcome::Deny, "{target}");
    }
}

#[test]
fn scrub_removes_keys() {
    assert!(!scrub("bad key sk-abcdefghijklmnop rejected").contains("sk-abc"));
}
