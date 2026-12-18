![Updraft Rust edition, an AI desktop agent for macOS and Windows that reads your screen and works across apps](docs/images/social-preview.png)

# Updraft Rust

Use voice or text to operate your desktop and review each step as it happens. The Rust edition combines a Slint desktop interface, a command line, and an MCP server. It runs on macOS and offers a Windows preview.

[简体中文](README.zh-CN.md) · [Python edition](https://github.com/Carl-Xiao128/updraft) · [MIT License](LICENSE)

<img src="docs/images/dry-run.png" width="470" alt="Updraft Rust record panel previewing three steps for drafting a note in Dry-run mode.">

*The record panel with an example request in Dry-run mode.*

## Quick start

Install **Rust 1.95 or later**. On macOS, install the Xcode Command Line Tools. On Windows, use the MSVC toolchain and Visual Studio C++ Build Tools.

Run the CLI with the demo provider and simulated desktop. This requires no API key and produces a dry-run preview of the scroll.

```bash
git clone https://github.com/Carl-Xiao128/updraft-rust.git
cd updraft-rust
cargo run --locked -p updraft-cli -- run "scroll down" --mode dry-run --provider demo
```

The following command opens the app and records a request on the simulated desktop.

```bash
cargo run --locked -p updraft-app -- --pretend --mode dry-run --provider demo --say "scroll down"
```

## Build the desktop app

The Rust edition is distributed as source. Build the app with the script for your platform.

| Platform | Build | Output |
| --- | --- | --- |
| macOS on Apple silicon | `sh packaging/build_mac.sh` | `dist/Updraft Rust.app` |
| Windows x64 preview | `.\packaging\build_windows.ps1` | `dist\updraft-app.exe` and `dist\updraft-rs.exe` |

On macOS, open **Updraft Rust.app** and use **Setup (key and permissions)** in the menu bar. Settings shows the Accessibility, Screen Recording, and Input Monitoring permissions. macOS also requests microphone access when Live starts listening. The packaging script uses a local signing identity when one is available and signs ad hoc otherwise. [Apple's app-opening guidance](https://support.apple.com/en-us/102445)

The Windows backend passes a cross-compilation check. Validation of its desktop interaction on a real Windows system is pending. Global shortcuts and start-at-login are available on macOS.

## Set up voice and models

In **Setup**, choose OpenAI or Gemini for Live voice. Configure a planner for longer tasks. **Automatic** looks for an OpenAI key, an Anthropic key, or a signed-in Claude Code, in that order, then uses the demo planner. The CLI also supports OpenRouter, Ollama, and OpenAI-compatible endpoints.

<img src="docs/images/setup.png" width="600" alt="Updraft Rust setup window with OpenAI and Google service choices, an empty API key field, and macOS permissions.">

*The setup interface with example permissions and an empty key field.*

| Action | How to use it |
| --- | --- |
| Type a request | Choose **Ask** in the app menu or press **F9** on macOS. |
| Use voice | Enable **Live** with OpenAI or Gemini. On macOS, hold **Right Option** if Live uses hold-to-talk. |
| Preview or guide | Use **Dry-run** to review steps, **Guide** for highlights, or **Drive** to carry out allowed steps. |
| Review a request | Open **History** to see the request, steps, and reply. |
| Stop | Use **Stop** or press **Esc twice** on macOS. |

Voice input in Rust uses a configured Live service. For local push-to-talk transcription, see the [Python edition](https://github.com/Carl-Xiao128/updraft).

## Desktop tools over MCP

A local MCP client can start the CLI as a stdio server. This Claude Code example uses the simulated desktop. Replace the example path with the absolute path to your compiled binary.

```bash
claude mcp add --scope user updraft-rust -- /absolute/path/to/updraft-rs mcp --pretend
```

Start with `look` for a text snapshot of the active window and its numbered controls. Use `read_text` for a field or document. The server also provides `click`, `type_text`, `press_keys`, `scroll`, `drag`, `open_target`, and `resume`. To use the real desktop, grant the system permissions and register the CLI with `mcp` as its argument. On macOS, protected actions are confirmed in a system dialog.

## Screen, microphone, and controls

- A hosted planner can receive the request and screen context after you approve sharing. Live can send microphone audio and screen context to the selected service. **Live listens** controls when audio is sent.
- The action gate checks commands, blocks password-field access, and asks before flagged actions according to your confirmation setting.
- The default configuration and history directory is `~/.updraft`, shared with the Python edition. Set `UPDRAFT_HOME` for a separate directory.
- Keys come from the environment, `.env` under the Updraft home directory, or the macOS Keychain where available. The setup window stores a key in that directory's `.env`. [Environment variable examples](.env.example)

## Development

```bash
cargo test --workspace --locked
```

The workspace separates agent rules and desktop traits in `core/`, providers in `models/` and `live/`, OS adapters in `macos/` and `windows/`, and entry points in `cli/` and `app/`. The parity harness compares behavior against a separate Python checkout. Include the OS, build version, and reproduction steps when reporting an issue. [Development history and parity checks](docs/DEVELOPMENT-HISTORY.md#build-test-try) · [Issues](https://github.com/Carl-Xiao128/updraft-rust/issues)

## License and credits

Updraft's source is available under the [MIT License](LICENSE). Its desktop interface uses Slint, which has separate licensing terms. [Slint licenses](https://github.com/slint-ui/slint/blob/master/LICENSE.md)

Updraft was inspired by OpenAI Skydive and [Freefall](https://github.com/walidboulanouar/freefall).

[GitHub sharing artwork](docs/images/social-preview.png)
