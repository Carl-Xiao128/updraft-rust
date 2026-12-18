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

### The rest of the interface (second part)

All drawn with Slint, in `app/src/panel.rs`; `updraft-app --live`, `--history` and `--setup` open
them at start.

| Piece | What it is | Tried |
|---|---|---|
| Live bar | Strip at the top of the screen while Live is on: what Live is doing, the mode, Stop and Off | Shown against OpenAI on the pretend desktop: Connecting, Hold right option to talk, Working |
| Menu bar item | Show panel, Live, Live listens, Longer jobs go to, Mode, History, Setup, New session, Stop, Quit | Icon and menu seen; the entries were not clicked |
| Overlay | Where the agent is acting, and in guide mode points, boxes and arrows, on a see-through window that lets clicks through | A box and a point with labels, in guide mode on the pretend desktop |
| History | Every request written to `history.jsonl` (the file the Python version uses) and a window to browse it | One request recorded and listed; unit test |
| Setup | The OpenAI key (checked with OpenAI, kept in `.env`, owner-only), the planner, the permissions with a button to each settings page | Window seen; saving is unit-tested, never done with a real key |
| Panel | Fold button, right-click menu, earlier requests remembered within a session | Fold and unfold clicked |

Not tried: the bar's and menu's buttons, an arrow, that clicks really pass through the overlay,
more than one screen, the right-click menu, the key check against OpenAI from the window, the
permission buttons.


### Spoken answers and Gemini (third part)

- **Spoken answers** (`live/src/player.rs`, setting `live_voice`, menu "Speak replies"): the
  model's voice goes to the speakers; talking over it or Stop silences it; while it plays the
  microphone is sent as silence unless headphones are set or the talk key is held.
- **Gemini Live** (`core/src/wire.rs`, setting `live_provider = gemini`, menu "Live service"):
  both services sit behind one `Wire`, a port of `livewire.py`. Gemini wants 16 kHz sound, sends
  JSON in binary frames, says when it is ready, takes one picture a second, and always answers
  aloud (the words are shown from its transcript when spoken answers are off).
- **Gemini checks** (`decide_provider`): the same yes/no questions put to Google's model.
- `updraft-rs live --service gemini --voice`, and `updraft-rs decide "QUESTION" "TEXT"` to try
  the checking model by itself.

Tried, all on the pretend desktop against the real services: OpenAI spoke one sentence (the
speakers took 1.8 s of sound); Gemini acted on a typed request, on a recorded spoken request, and
spoke one sentence (1.4 s); both checking models answered yes and no correctly.

Not tried: whether the voice is pleasant to listen to (nobody listened), talking over a spoken
answer, the echo guard with real speakers and a real microphone, Gemini with a live microphone or
on the real screen, Gemini sessions past the 10-minute socket limit (resumption), the two new menu
entries, saving a Gemini key in the setup window.

Not built: the "for me?" check with Gemini (it cannot hold a reply), Traditional to Simplified
Chinese for what is heard.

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

### The rest (fourth part)

| Piece | Where | Tried | Not tried |
|---|---|---|---|
| One instance | `app/src/system.rs` (the same `app.lock` the Python app takes) | a second copy refused to start | against a running Python app |
| Start at login | menu "Start at login", a LaunchAgent file | the file's contents (unit test) | switching it on, a real login |
| Keychain keys | `config::get_key`: environment, `.env`, then the Keychain (service `updraft`) | nothing: it would read the real Keychain | all of it |
| Frameless panel | rounded, no title bar, moved by its title | seen; dragged 200 left and 100 down with the real mouse, landed exactly | resizing (it has no edge to pull) |
| Ask key | `ask_key` (F9): panel forward, unfolded, cursor in the request box | F9 unfolded the panel and the box showed the cursor | typing straight after it |
| Chinese | `Lang.zh` in every window, menu "Language / 语言" | panel and setup window seen in Chinese | switching while running; text that comes from Rust (permission names, notes) stays English |
| Edge glow | the overlay lights the screen's edges while working (amber) or hearing (green), setting `edge_glow` | seen amber and pulsing during a request, gone after | green while hearing |
| Tool server | `updraft-rs mcp` (`core/src/mcp.rs`), nine tools, the same gate | protocol and tools on the pretend desktop; `look` and `read_text` on the real screen; unit tests for the password refusal, a "no" from the person, Esc twice | a real client (Claude Code), any action on the real screen, the confirmation dialog |

The tool server leaves out, against Python: `look` with zoom and the system's change events. Its
question to the person is a system dialog on macOS; elsewhere it answers no.

Still not built: speech recognition on this computer (the voice path without Live; it needs a
speech model of about 470 MB), the animated voice capsule (the Live bar stands in for it), and on
Windows the keyboard watch, the menu's start at login and the tool server's question dialog.

### The interface, matched to the Python one (fifth part)

The Python interface was read as the specification and the Rust one changed to match.

| Part | Now | Checked |
| --- | --- | --- |
| Record panel | Not a control window any more. It comes up when the talk key goes down, when Live hears speech, or when a request arrives; it lists the request, at most nine steps, what was said and the result; it goes `panel_seconds` (60) after the result. Moves by dragging, folds by the arrow or a double click. Logic in `app/src/record.rs`. | Unit tests for when it shows and goes. Run on the pretend desktop with the stay set to 8 s: off the screen at start, up during the request, gone within 10 s of the result. Also seen with Live (OpenAI, typed request). |
| Keyboard focus | Floating windows are made once and then put up and taken down with `orderFrontRegardless` / `orderOut:`, so the program the person is in keeps the keyboard. | The frontmost program stayed the same at start, during a request and after it. |
| Ask box | Its own small window, from the ask key (F9) or "Ask…" first in the menu. Enter sends, Esc closes and hands the keyboard back. | F9, typed two letters, Esc, on the real desktop in dry-run. Sending from it, and the menu entry, not tried. |
| Questions | Their own card with Yes / No; no answer in 60 s is a no. | Seen on screen with the countdown. Buttons not clicked. |
| Capsule | Bottom centre, with the state word and a line of detail; stays away while Live is on (the Live bar says it). | Seen (waiting, problem). No spectrum bars while listening: not built. |
| Edge light | Red and pink while hearing, many colours while working, green or red for 1.8 s at the end. | Working and the green end seen. Hearing not seen. |

The panel, card and setup window were then tried by hand with the real mouse on a test copy:
"Yes" on the question card (the consent was saved and the request went on), dragging the panel,
folding it by a double click and unfolding by the arrow, and its right-click menu.

The setup window now follows the Python one: two service tiles with "key saved" marks, the key
box, the permissions with "Open settings", "Check again" and "Restart Updraft" (when run from the
bundle), planner chips, an "Advanced" Live model box, and "Finish and turn Live on". Seen and
clicked on a test copy with scratch settings: service tile, planner chip, Advanced, drag, close.
Not tried: saving a key through it, "Restart Updraft", and "Finish and turn Live on".

Still different from Python: the capsule has no spectrum bars while listening, and the dot has
no ripple. On Windows the Rust app has never been run; its floating windows fall back to plain
show and hide there, and the talk key, the ask key and start at login are macOS only so far.

"Automatic" for longer jobs now means OpenAI `gpt-6.3-astra` when there is an OpenAI key, then an
Anthropic key, then a signed-in Claude Code. The Python version does the same.

### Packaging, release and the first start

- On a Mac: `sh rust/packaging/build_mac.sh` builds and signs `rust/dist/Updraft Rust.app`
  (with the local certificate from `packaging/make_signing_identity.sh` when there is one, so the
  permissions survive a rebuild; ad hoc otherwise). Copy it to Applications or open it where it is.
- On Windows: `rust\packaging\build_windows.ps1` puts `updraft-app.exe` and `updraft-rs.exe` in `rust\dist`.
- `.github/workflows/tests.yml` runs `cargo test` on both systems; `release.yml` builds
  `Updraft-Rust-<version>-macos-arm64.dmg` and `Updraft-Rust-<version>-windows-x64.zip` on a tag and
  attaches them to the same release as the Python builds. The tag must match the version in
  `rust/Cargo.toml` as well as the Python one. Neither workflow has been run with these jobs.
- Every start, as in the Python version: one line at the bottom of the screen, either "Updraft is
  ready (model, mode) · hold the talk key to talk, F9 to type" or the permissions still missing.
  When some are missing macOS is asked for them and System Settings opens on the first missing page.
  The setup window comes up by itself only on a first start (no key, setup never finished); it
  lists the permissions with "Open settings", "Check again" and "Restart Updraft". No other window
  shows at start. Tried with the bundle, with and without the permissions. Granting them and
  "Restart Updraft" were not tried. The microphone is asked for by macOS the
  first time Live listens.


The history window follows the Python one: totals on top (sessions, requests, success, actions,
total time), search, the requests on the left grouped by session, the chosen one in full on the
right, and a question before clearing. Seen with three made-up requests; search, the arrow keys
and clearing were not tried by hand.
