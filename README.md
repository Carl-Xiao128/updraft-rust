# Updraft in Rust

The Rust version of Updraft, built one stage at a time next to the Python version (`updraft/`),
so the two can be compared. It builds with Rust 1.95 or later. Until a stage is listed as done here, the Python version is the product.

| Stage | Part | State |
|---|---|---|
| 1 | Command grammar and safety gate | done; agrees with Python on every generated case |
| 2 | Settings, instant commands, screen maths, the agent loop, planner models, command line | done on a pretend desktop; agrees with Python on every generated case |
| 3 | macOS layer: screen, controls, keys and mouse | works on a real Mac from the command line (`look`, `run --real`); see below for what was tried |
| 4 | Live: OpenAI and Gemini, microphone, decision checks | OpenAI Live works from the command line (`live`); Gemini and spoken answers not built; see below |
| 5 | Interface: menu bar, side panel, Live bar, setup, history | the side panel runs (`updraft-app`); the rest not built; see below |
| 6 | Windows layer and packaging | macOS app bundle builds and runs; Windows layer written and type-checked only, never run; see below |

## Stage 6: Windows and packaging (`windows/`, `packaging/`)

**macOS.** `sh rust/packaging/build_mac.sh` builds `rust/dist/Updraft Rust.app` (the panel, with
`updraft-rs` beside it) and signs it with the local certificate when there is one. It has its own
name and identifier (`app.updraft.UpdraftRust`), so it sits next to the Python version's app and
macOS keeps their permissions apart: it has to be allowed under Accessibility, Screen Recording,
Input Monitoring and Microphone itself. Tried: the bundle starts and shows the panel (pretend
desktop). Not tried: the bundle on the real screen with its own permissions.

**Windows.** `windows/` is the Windows desktop: pictures through GDI, input through SendInput,
controls through UI Automation, programs from the Start menu. It was written on a Mac and
`cargo check --target x86_64-pc-windows-msvc --workspace` passes there. **It has never been run**:
a Mac cannot link a Windows program, so there is no .exe yet. On a PC,
`rust\packaging\build_windows.ps1` builds it; start with `updraft-rs.exe doctor` and
`updraft-rs.exe look shot.jpg`, which change nothing.

Not built for Windows: the keyboard watch (talk key, Esc twice), leaving the panel out of the
pictures the model gets, an installer, one instance at a time. Not built anywhere: a release
workflow for the Rust version.

## Stage 5: the interface (`app/`)

`updraft-app` is the side panel, drawn with Slint: what was asked and each step as it happens, a
request box, the mode, a Live switch, Stop, and yes/no questions (confirmations, consent to share
the screen) asked in the panel. It stays on top, is left out of the pictures the model gets, and
hands the keyboard back to the window that was in front before a typed request runs. Options:
`--pretend` (pretend desktop), `--mode`, `--provider`, `--say "TEXT"` (a first request at start).
It needs Rust 1.95 or later (Slint 1.19).

Tried on one Mac: a request on the pretend desktop with the demo model; a request on the real
screen with `claude-cli:opus` in drive mode, which clicked into a scratch TextEdit file, typed
and saved it while the panel listed the steps.

Not tried: the Live switch, the question bar, Stop, the mode picker, Esc twice, that the model's
pictures really leave the panel out.

Not built: the menu bar item, the Live bar, the setup window, history, the on-screen overlay
(point, box, arrow and the reply bubble), start at login, one instance at a time.

## Stage 4: Live (`live/`, and `core/src/live.rs`, `core/src/decide.rs`)

`updraft-rs live` starts a Live session with OpenAI's realtime model: `--say "TEXT"` sends one typed
request, `--wav FILE` one spoken request from a recording (16-bit mono, 24 kHz), and with neither it
listens to the microphone (hold the talk key in hold-to-talk) and takes typed requests on its input.
`--real` acts on this Mac; without it the desktop is the pretend one. While it runs, the screen
and, in microphone use, the microphone go to OpenAI.

Tried against the real service, on one Mac:

- The messages that set a session up, the reading of the service's messages, the stop and
  "turn off Live" sentences and the decision-answer reading agree with Python on every generated case.
- A typed request and a spoken one (the system voice, recorded) on the pretend desktop: heard, acted
  on through the safety gate, answered.
- A spoken request on the real screen, mode drive: text put into a scratch TextEdit file and saved
  with cmd+s; the file held the text.
- The microphone and the keyboard watch start without an error.

Not tried: a real voice through the microphone, the talk key and Esc twice in use, the "was that
for me?" check, `check` and `task` calls, talking over a running job, a dropped connection.

Not built: Gemini Live and Gemini decision checks, spoken answers (the session is always asked for
text), Traditional-to-Simplified conversion of what was heard, muting while Updraft itself makes sound.

One deliberate difference: a reply that calls a tool never ends the request, even when the tool
finished before the reply's last message arrived (Python can end it early there).

## Stage 3: the macOS layer (`macos/`)

`updraft-rs look [FILE.jpg]` shows what the model would be shown and changes nothing.
`updraft-rs run --real "..."` runs a request on this Mac: outside `--mode dry-run` it moves the real
mouse and keyboard. Without `--real`, `run` still acts on a pretend desktop. The terminal that
starts it needs Accessibility and Screen Recording (`updraft-rs doctor` says which is missing).

Tried on one Mac (macOS 27.2, one screen):

- The list of controls of the same window, read by both versions at the same moment: identical
  (120 controls, kinds, names and order).
- Two real requests in a TextEdit window on a scratch file, planner `claude-cli:opus`, mode drive:
  text put into the field, a click, cmd+a, backspace, text typed as keys (English, Chinese,
  shifted punctuation) and cmd+s. The saved file held the expected text both times.

Not tried: drag, scroll, double and right click, `open`, more than one screen, a browser's page
controls, password fields on a real window, running without the permissions.

Not in this layer yet: the keyboard watch (talk key, Esc twice), leaving Updraft's own windows out
of pictures (there are none yet), the change watch, speaking. The picture is resized and encoded
in about 100 ms here, slower than the Python version's; not looked into.

## Layout

- `core/`: no system access and no network. `grammar`, `safety`, `instant`, `frame` (picture and
  screen positions), `desktop` (the interface a system layer implements, and the pretend desktop),
  `config`, `providers` (the interface, the demo and the scripted model), `agent` (the loop).
- `models/`: planner models that reach a service: Claude Code (`claude-cli:`), anything that
  speaks OpenAI chat completions (`openai:`, `openrouter:`, `ollama:`, `compatible:`) and the
  Anthropic API (`anthropic:`).
- `cli/`: the `updraft-rs` command.
- `parity.py`: runs the same cases through Python and Rust and reports every difference.

## Build, test, try

Needs Rust 1.82 or newer (`brew install rustup && rustup default stable`).

```
cargo test --manifest-path rust/Cargo.toml                 # the Python tests for these parts, as Rust tests
cargo build --release --manifest-path rust/Cargo.toml      # builds `updraft-rs` and the `parity` program
.venv/bin/python rust/parity.py --cases 40000              # every case through Python and Rust; exit 0 when none differ

rust/target/release/updraft-rs doctor
rust/target/release/updraft-rs run "type hello into the editor" --mode dry-run
```

`updraft-rs run` uses the settings and keys of the Python version (`~/.updraft`), the real planner
model and the real safety gate, on a pretend desktop: a list of four controls, no picture, and
nothing is pressed whatever the mode.

`parity.py` builds its cases from the lines the Python tests use plus random mixes of the same
pieces, and compares the full answer: parsed actions, the gate's outcome and reason, instant
commands, picture sizes and positions, the element list and the instructions sent to the model,
and whole agent runs with a scripted model (result, every step, every action that reached the
desktop, every prompt, every question asked). It keeps the Python side away from the real
settings folder.

## Where Rust differs from Python, on purpose

- **Digits.** Only ASCII digits are numbers. Python also reads digits of other scripts (`９`, `٣`)
  as coordinates, element numbers and scroll amounts; the Rust version answers those with an
  error, or sends the request to the model.
- **Very large numbers.** A coordinate beyond 64 bits is an error, not a huge integer.
- **Malformed web addresses.** `open "http://[::1"` makes Python's `urlsplit` raise inside the gate;
  the Rust gate refuses it as a malformed address.
- **Settings file.** Saving keeps names this version does not know; Python drops them.
- **Keys.** Read from the environment and `~/.updraft/.env`. The system's credential store
  (Keychain, Credential Manager) is not read yet.
- **Timing log.** Written to `~/.updraft/logs-rs`, one file per UTC day (Python: local day).
- **Claude Code.** The instructions file is `system-rs-*.txt`, apart from Python's `system-*.txt`.
  A reply's program is stopped when the answer is complete instead of being left to finish.

## Not checked

- `anthropic:` has not been run against the real service (no API key was at hand).
- Nothing has been compiled or run on Windows.
- `clippy` has not been run.
