# Updraft in Rust

The Rust version of Updraft, built one stage at a time next to the Python version (`updraft/`),
so the two can be compared. Until a stage is listed as done here, the Python version is the product.

| Stage | Part | State |
|---|---|---|
| 1 | Command grammar and safety gate (`core`) | done; agrees with Python on every generated case |
| 2 | Settings, planner models, the agent loop, command line | not started |
| 3 | macOS layer: screen, controls, keys and mouse | not started |
| 4 | Live: OpenAI and Gemini, microphone, decision checks | not started |
| 5 | Interface: menu bar, side panel, Live bar, setup, history | not started |
| 6 | Windows layer and packaging | not started |

## Build and test

Needs Rust 1.80 or newer (`brew install rustup && rustup default stable`).

```
cargo test --manifest-path rust/Cargo.toml                 # the Python tests for these parts, as Rust tests
cargo build --release --manifest-path rust/Cargo.toml      # builds the `parity` program
.venv/bin/python rust/parity.py --cases 60000              # every case through Python and Rust; exit 0 when none differ
```

`parity.py` builds its cases from the lines the Python tests use plus random mixes of the same
pieces (commands, key combinations, targets to open, window and control names), and compares
the full answer: the parsed action, the gate's outcome, its reason text and whether it counts as routine.

## Where Rust differs from Python, on purpose

- **Digits.** Only ASCII digits are numbers. Python also reads digits of other scripts (`９`, `٣`)
  as coordinates and element numbers; the Rust version answers those lines with an error.
- **Very large numbers.** A coordinate beyond 64 bits is an error, not a huge integer.
- **Malformed web addresses.** `open "http://[::1"` makes Python's `urlsplit` raise inside the gate;
  the Rust gate refuses it as a malformed address.
