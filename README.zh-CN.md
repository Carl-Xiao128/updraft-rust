![Updraft Rust 版，适用于 macOS 和 Windows 的 AI 桌面操作助手，可读取屏幕并跨应用完成任务](docs/images/social-preview.png)

# Updraft Rust

用语音或文字操作桌面，并在记录面板里查看每一步。Rust 版包含 Slint 桌面界面、命令行和 MCP 服务。支持 macOS，并提供 Windows 预览版。

[English](README.md) · [Python 版](https://github.com/Carl-Xiao128/updraft) · [MIT 许可证](LICENSE)

<img src="docs/images/dry-run.png" width="470" alt="Updraft Rust 版记录面板在演练模式下预览起草笔记的三个步骤。">

*演练模式中，记录面板展示一个示例请求。*

## 快速开始

安装 **Rust 1.95 或更新版本**。macOS 需要 Xcode Command Line Tools。Windows 需要 MSVC 工具链和 Visual Studio C++ Build Tools。

先用模拟桌面和演示模型运行命令行。此命令无需 API 密钥，会展示一次滚动操作的演练结果。

```bash
git clone https://github.com/Carl-Xiao128/updraft-rust.git
cd updraft-rust
cargo run --locked -p updraft-cli -- run "scroll down" --mode dry-run --provider demo
```

下面的命令会启动应用，并记录同一条模拟请求。

```bash
cargo run --locked -p updraft-app -- --pretend --mode dry-run --provider demo --say "scroll down"
```

## 构建桌面应用

Rust 版目前从源码构建。按系统运行对应脚本。

| 平台 | 构建命令 | 产物 |
| --- | --- | --- |
| Apple 芯片 Mac | `sh packaging/build_mac.sh` | `dist/Updraft Rust.app` |
| Windows x64 预览 | `.\packaging\build_windows.ps1` | `dist\updraft-app.exe` 和 `dist\updraft-rs.exe` |

在 macOS 上打开 **Updraft Rust.app**，再从菜单栏进入 **设置（密钥与权限）**。设置窗口列出辅助功能、屏幕录制和输入监控权限。Live 开始监听时，macOS 还会请求麦克风权限。构建脚本会优先使用本地签名证书，否则使用临时签名。[Apple 应用打开说明](https://support.apple.com/zh-cn/102445)

Windows 后端已通过交叉编译检查，真实 Windows 桌面上的操作仍待验证。全局快捷键和登录时启动目前可在 macOS 上使用。

## 配置语音和模型

在 **设置**中为 Live 选择 OpenAI 或 Gemini，并为较长任务配置规划模型。**自动**依次查找 OpenAI 密钥、Anthropic 密钥、已登录的 Claude Code，最后使用演示模型。命令行还支持 OpenRouter、Ollama 和兼容 OpenAI 的端点。

<img src="docs/images/setup.png" width="600" alt="Updraft Rust 版设置窗口显示 OpenAI、Google 服务选项、空白密钥输入框和 macOS 权限。">

*演示设置窗口中的权限列表与空白密钥输入框。*

| 场景 | 操作方式 |
| --- | --- |
| 输入请求 | 在应用菜单中选择 **提问**，或在 macOS 上按 **F9**。 |
| 用语音 | 启用 OpenAI 或 Gemini 的 **Live**。macOS 上选择按住说话时，按住 **右 Option**。 |
| 演练或引导 | **演练**展示步骤，**引导**标出操作位置，**代操作**执行获准的步骤。 |
| 回看请求 | 打开 **历史**，查看请求、步骤和回复。 |
| 停止 | 点击 **停止**，或在 macOS 上**连按两次 Esc**。 |

Rust 版通过配置好的 Live 服务处理语音输入。需要在本机转写按住说话的录音时，可使用 [Python 版](https://github.com/Carl-Xiao128/updraft)。

## 通过 MCP 使用桌面工具

本地 MCP 客户端可以通过标准输入输出启动命令行服务。下面的 Claude Code 示例使用模拟桌面。将示例路径替换为已构建的程序的绝对路径。

```bash
claude mcp add --scope user updraft-rust -- /absolute/path/to/updraft-rs mcp --pretend
```

用 `look` 查看当前窗口文字和编号控件，用 `read_text` 读取字段或文档。服务也支持 `click`、`type_text`、`press_keys`、`scroll`、`drag`、`open_target` 和 `resume`。要使用真实桌面，请授予系统权限，并以 `mcp` 为参数注册命令行程序。在 macOS 上，需要确认的操作会显示系统对话框。

## 屏幕、麦克风与操作权限

- 同意分享后，托管规划模型可以接收请求和屏幕内容。Live 可以把麦克风音频和屏幕内容发送给选定的服务。可通过 **Live 监听方式**选择发送音频的时机。
- 安全检查覆盖每条指令，阻止访问密码字段，并按确认设置询问有风险的操作。
- 配置和历史默认存放在 `~/.updraft`，与 Python 版共用。可设置 `UPDRAFT_HOME` 使用独立目录。
- 密钥按顺序从环境变量、Updraft 数据目录中的 `.env`、可用时的 macOS 钥匙串读取。设置窗口把密钥保存到数据目录里的 `.env`。[环境变量示例](.env.example)

## 开发

```bash
cargo test --workspace --locked
```

`core/` 包含代理规则和桌面接口，`models/` 与 `live/` 连接模型服务，`macos/` 和 `windows/` 是系统适配层，`cli/` 和 `app/` 是命令行和界面入口。对照脚本可与独立的 Python 仓库比较行为。报告问题时请附上操作系统、构建版本和复现步骤。[开发历史与对照测试](docs/DEVELOPMENT-HISTORY.md#build-test-try) · [提交问题](https://github.com/Carl-Xiao128/updraft-rust/issues)

## 许可证与致谢

Updraft 源代码采用 [MIT 许可证](LICENSE)。桌面界面依赖 Slint，Slint 有独立的许可条款。[Slint 许可证](https://github.com/slint-ui/slint/blob/master/LICENSE.md)

Updraft 的灵感来自 OpenAI Skydive 和 [Freefall](https://github.com/walidboulanouar/freefall)。

[GitHub 分享图](docs/images/social-preview.png)
