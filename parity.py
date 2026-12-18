"""Check the Rust grammar and safety gate against the Python ones, case by case.

    python rust/parity.py [--cases N] [--seed S]

Builds the cases (the ones the Python tests use, plus random mixes of the same pieces), asks the
Python modules and the Rust `parity` program for each answer, and reports every difference.
Exit status 0 only when there is none. A case where Python itself raises something other than a
ParseError is counted apart: there the Rust version answers instead of failing.
"""
from __future__ import annotations

import argparse
import dataclasses
import json
import random
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))

from updraft import grammar, safety  # noqa: E402

LINES = [
    "click 100 200", "click 100 200 right", "click 10 20 double", "click 10 20 middle x2", "click #3", "click #3 right double",
    "click #3 sideways", "click 10", "click", "click 1e3 2.5", "click 0.5 1.5", "click 2.5 3.5", "click 1_000 20", "click 10, 20,",
    "click abc def", "click inf 3", "click nan 3", "click 1e400 3", "click -5 -6", "CLICK 5 6", "Click #12 Double",
    "move 5 6", "move 5", "drag 1 2 3 4", "drag 1 2 3", "arrow 1 2 3 4 5", "scroll down", "scroll up 5", "scroll 100 200 down 3",
    "scroll 100 200 sideways", "scroll down 500", "scroll down 0", "scroll left", "scroll", "scroll 1 2", "scroll 1. 2 up",
    "key ctrl+s", "key Ctrl+Shift+T", "key ctrl shift t", "key +", "key ctrl++", "key ctrl+plus", "key cmd+space", "key a b",
    "key f12", "key f25", "key f0", "key f01", "key enter", "key return", "key", "key ctrl+", "key ++", "key a++b", "key shift+ctrl+alt+win+x",
    "key option+command+esc", "key delete", "key ctrl", "key win+shift+s", "key é", "key ctrl+é", "key spacebar", "key pgdn",
    "wait 500", "wait 99999", "wait -3", "wait", "wait abc",
    'type "hello"', 'type #4 "hello there"', "type hello", "type 'single quoted'", 'type "line one\\nline two"', 'type "tab\\there"',
    'type "quote \\" inside"', 'type "back\\\\slash"', 'type "unknown \\x escape"', 'type ""', 'type #4', 'type #4 ""', 'type #4"x"',
    'type   "  spaced  "  ', 'type "a" "b"', "type 'it''s'", 'type "中文 文本"', 'type "ends with backslash\\"',
    'open "notepad"', "open notepad", 'open "https://github.com"', 'open ""', 'ask "Which file?"', "ask which",
    'say "done here"', "say plain words", "say", 'done "all finished"', "done", "done  spaced  out ",
    'point 5 6 "press this"', "point #2 here it is", "point 5", "point", 'box 1 2 3 4', 'box 1 2 3 4 "label here"', "box 1 2 3",
    "clear", "clear everything", "", "   ", "```", "```python", "`click 1 2`", "- click 1 2", "* click 1 2", "• click 1 2", "1. click 1 2",
    "2) scroll down", "12.click 1 2", "-click 1 2", "Here is what I will do", "I will click the button", "clicking 1 2", "Open the file menu",
    "Type your name here", 'click "unbalanced 1 2', "click 1 2 \\", "point 1 2 'unbalanced", 'box 1 2 3 4 "a b" c', "point #2 \"quoted label\" tail",
    "click\t10\t20", "click\u00a010 20", "  click 7 8  ", "click 7 8\r", "key ctrl+s\n", "scroll -3 4 up", "scroll 1,2 3 up", "scroll 1, 2, up 4,",
    "key Ｋ", "KEY CTRL+S", "wait 2.5", "wait 3.5", "click 9e18 1", "click 123456789012345678 1",
]
# Meant to differ: Python reads digits of any script as numbers; the Rust version takes ASCII digits only
# and must answer these with an error, never with an action.
STRICTER = ["click ９ ９", "click #９", 'type #٣ "x"', "wait ５", "scroll down ３"]
KEYS = ["ctrl", "shift", "alt", "win", "cmd", "command", "option", "control", "s", "w", "q", "t", "f4", "f12", "delete", "del", "enter",
        "return", "space", "esc", "escape", "tab", "backspace", "back", "l", "r", "x", "d", "o", "down", "up", "+", "plus", "minus", "é", ""]
REQUESTS = ["", "open notepad", "open github.com please", "search for cats", "go to https://example.com/page", "打开记事本",
            "Open  Safari  and  go to  apple", "open the calculator app"]
OPEN_TARGETS = [
    "notepad", "Notepad", "Safari", "calculator", "记事本", "https://github.com", "http://github.com/", "https://example.com/page",
    "https://evil.example.net/x?y=1", "https://github.com/a#frag", "https://user:pw@github.com", "https://@github.com", "https://:@github.com",
    "https://:pw@github.com", "https://github.com/setup.exe", "https://github.com/run.sh ", "https://exa mple.com", "https://", "http://[::1]/",
    "http://[::1", "http://[nope]/", "HTTPS://GitHub.com", "https://www.apple.com", "https://apple.co", "ftp://host/file", "file:///etc/passwd",
    "mailto:a@b.c", "javascript:alert(1)", "c:\\users\\me", "C:/Users/me/doc.txt", "\\\\server\\share", "//server/share", "cmd", "PowerShell",
    "terminal", "Terminal", "iTerm", "python", "node.js", "regedit", "services", "script editor", "Disk Utility", "run", "bash", "zsh", "sh",
    "setup.exe", "notes.txt", "run.sh", "my.app", "tool.command", "notepad /a", "notepad -x", "a | b", "a && b", "a;b", "50% off", "what?",
    "a\tb", "a\nb", "", "   ", "developer tools", "Ubuntu", "word", "the calculator app", "x" * 700, "https://example.com/" + "p" * 700,
]
NAMES = ["", "Send", "Submit order", "Delete", "删除", "Cancel", "Search", "Address and search bar", "地址栏", "Terminal", "Command Prompt",
         "setup.exe", "report.docx", "Run", "OK", "Reply All", "resend", "Sender name", "File name:", "Bash shell", "install.sh  ", "n" * 90]
PROCESSES = ["", "notepad.exe", "cmd.exe", "powershell.exe", "windowsterminal.exe", "explorer.exe", "chrome.exe", "python.exe",
             "searchhost.exe", "com.apple.finder", "com.apple.terminal", "com.apple.safari", "com.apple.spotlight", "com.apple.textedit"]
CLASSES = ["", "ConsoleWindowClass", "CASCADIA_HOSTING_WINDOW_CLASS", "Notepad", "#32770", "Chrome_WidgetWin_1"]
TITLES = ["", "Run", "运行", " run ", "Runner", "Untitled - Notepad", "Save As", "t" * 90]
TEXTS = [
    "", "plain words", "key sk-abcdefgh12345678 here", "ghp_ABCDEFGH12345678", "AKIAABCDEFGHIJKLMNOP", "Bearer abcdefghijkl.mnop", "bearer   tok_en-1234567890",
    "a" * 32, "a" * 31, "x " + "Z9_-" * 9 + " y", "github_pat_11AAAAAAA0aaaaaaaa", "xoxb-12345678-abcd", 'say "hi"  there\n\tnext', "refused: no",
    "Error: bad", "  failed to do", "not understood: x", "You said no", "stopped by you", "done", "ok: Done", "preferred", "pk_live_12345678",
    "中文 文本 和 sk_test_abcdefgh", "one\x1ctwo\x1fthree",
]


def cases(n: int, seed: int) -> list[dict]:
    rnd = random.Random(seed)
    out: list[dict] = [{"kind": "parse", "line": line} for line in LINES]
    out += [{"kind": "keys", "combo": c} for c in ["", " ", "+", "++", "a+b", "CTRL+S", "ctrl + s", "ctrl+\n", "shift+tab", "win+shift+backspace"]]
    out += [{"kind": k, "text": t} for t in TEXTS for k in ("scrub", "clean", "wrong")]
    out += [{"kind": "stream", "chunks": c} for c in (["click 1", " 2\nscro", "ll down\n", "done"], ["a\n\nb\n"], ["  "], [], ["x", "", "\n", "y\r\n", "z"])]

    def ctx() -> dict:
        c = {"mode": rnd.choice(["dry-run", "drive", "drive", "drive", "guide", "weird"]), "request": rnd.choice(REQUESTS),
             "confirm": rnd.choice(["always", "risky", "never"])}
        if rnd.random() < 0.7:
            c["target_name"] = rnd.choice(NAMES)
        if rnd.random() < 0.7:
            c["focus_name"] = rnd.choice(NAMES)
        if rnd.random() < 0.7:
            c["process"] = rnd.choice(PROCESSES)
        if rnd.random() < 0.5:
            c["window_class"] = rnd.choice(CLASSES)
        if rnd.random() < 0.5:
            c["window_title"] = rnd.choice(TITLES)
        for flag, p in (("target_password", 0.1), ("focus_password", 0.1)):
            if rnd.random() < p:
                c[flag] = True
        if rnd.random() < 0.2:
            c["confirm_risky"] = False
        return c

    def quoted(text: str) -> str:
        return '"' + text.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n").replace("\t", "\\t") + '"'

    def line() -> str:
        kind = rnd.random()
        if kind < 0.30:
            return "open " + quoted(rnd.choice(OPEN_TARGETS))
        if kind < 0.50:
            return "key " + "+".join(rnd.choice(KEYS) for _ in range(rnd.randint(1, 4)))
        if kind < 0.65:
            text = rnd.choice(["hello", "dir\n", "rm -rf x", "setup.exe", "report.docx", "y" * 650, "z" * 2100, "two\r\nlines", "名字"])
            return "type " + rnd.choice(["", "#3 "]) + quoted(text)
        if kind < 0.85:
            return rnd.choice(["click 10 20", "click #2", "click 10 20 double", "click #2 right", "drag 1 2 3 4", "move 3 4", "scroll down 2"])
        return rnd.choice(LINES)

    while len(out) < n:
        pick = rnd.random()
        if pick < 0.75:
            out.append({"kind": "check", "line": line(), "ctx": ctx()})
        elif pick < 0.90:
            out.append({"kind": "keys", "combo": rnd.choice(["", " "]).join([]) + "+".join(rnd.choice(KEYS) for _ in range(rnd.randint(1, 5)))})
        else:
            pieces = rnd.sample(LINES, 2)
            out.append({"kind": "parse", "line": rnd.choice([" ", "- ", "3. ", "`"]) + pieces[0] + rnd.choice(["", " ", " extra", "`"])})
    return out


def python_answer(case: dict) -> dict:
    kind = case["kind"]
    try:
        if kind == "parse":
            a = grammar.parse_line(case["line"])
            return {"none": True} if a is None else {"action": dataclasses.asdict(a)}
        if kind == "keys":
            return {"keys": grammar.parse_keys(case["combo"])}
        if kind == "check":
            a = grammar.parse_line(case["line"])
            if a is None:
                return {"none": True}
            v = safety.check(a, safety.Context(**case["ctx"]))
            return {"outcome": v.outcome, "reason": v.reason, "routine": v.routine}
        if kind == "scrub":
            return {"text": safety.scrub(case["text"])}
        if kind == "clean":
            return {"text": safety.clean(case["text"])}
        if kind == "wrong":
            return {"wrong": safety.went_wrong(case["text"])}
        if kind == "stream":
            s, lines = grammar.LineSplitter(), []
            for chunk in case["chunks"]:
                lines += s.feed(chunk)
            return {"lines": lines + s.flush()}
    except grammar.ParseError as e:
        return {"error": str(e)}
    except Exception as e:                       # Python itself fails here; the Rust version must not
        return {"python_raises": type(e).__name__}
    raise ValueError(kind)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--cases", type=int, default=20000)
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--show", type=int, default=12)
    args = ap.parse_args()
    binary = ROOT / "rust" / "target" / "release" / "parity"
    if not binary.exists():
        print(f"build it first: cargo build --release --manifest-path {ROOT / 'rust' / 'Cargo.toml'}")
        return 2
    todo = cases(args.cases, args.seed)
    sent = "\n".join(json.dumps(c, ensure_ascii=False) for c in todo) + "\n"
    got = subprocess.run([str(binary)], input=sent, capture_output=True, text=True, encoding="utf-8")
    if got.returncode != 0:
        print("the Rust program failed:", got.stderr[-600:])
        return 2
    rust = [json.loads(line) for line in got.stdout.splitlines()]
    assert len(rust) == len(todo), (len(rust), len(todo))
    differ, python_failed, kinds = [], [], {}
    for case, r in zip(todo, rust):
        kinds[case["kind"]] = kinds.get(case["kind"], 0) + 1
        p = python_answer(case)
        if "python_raises" in p:
            python_failed.append((case, p, r))
        elif p != r:
            differ.append((case, p, r))
    stricter = [{"kind": "parse", "line": line} for line in STRICTER]
    answers = subprocess.run([str(binary)], input="\n".join(json.dumps(c, ensure_ascii=False) for c in stricter) + "\n",
                             capture_output=True, text=True, encoding="utf-8").stdout.splitlines()
    for case, r in zip(stricter, map(json.loads, answers)):
        if "action" not in python_answer(case) or "error" not in r:
            differ.append((case, python_answer(case), r))
    print(f"{len(todo)} cases {kinds}: {len(differ)} differ; Python itself raises on {len(python_failed)}; "
          f"{len(stricter)} cases where Rust is stricter on purpose")
    for case, p, r in differ[:args.show]:
        print("  DIFF", json.dumps(case, ensure_ascii=False)[:230], "\n    python:", json.dumps(p, ensure_ascii=False)[:230],
              "\n    rust:  ", json.dumps(r, ensure_ascii=False)[:230])
    seen = set()
    for case, p, r in python_failed:
        key = (p["python_raises"], case.get("line", "")[:60])
        if key not in seen and len(seen) < 6:
            seen.add(key)
            print("  PYTHON RAISES", p["python_raises"], "on", json.dumps(case, ensure_ascii=False)[:160], "-> rust:", json.dumps(r, ensure_ascii=False)[:120])
    return 1 if differ else 0


if __name__ == "__main__":
    raise SystemExit(main())
