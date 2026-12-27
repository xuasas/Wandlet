<div align="center">

<img src="assets/wandlet.ico" width="84" height="84" alt="Wandlet Logo" />

# Wandlet

**极简、零依赖的 Windows 桌面级 AI 提示词优化器**

纯 Rust + 原生 Win32 API 打造 · 常驻后台低至 ~12–15 MB 内存 · 在任意输入框停顿 1 秒即唤起魔法棒

[![License: MIT](https://img.shields.io/badge/License-MIT-4F46E5.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011-0078D4.svg)](https://github.com/xuasas/Wandlet/releases)
[![Built with Rust](https://img.shields.io/badge/Built%20with-Rust%20%2B%20Win32-orange.svg)](Cargo.toml)
[![Release](https://img.shields.io/github/v/release/xuasas/Wandlet?color=6366F1&label=Download)](https://github.com/xuasas/Wandlet/releases/latest)

[立即下载安装包 (Releases)](https://github.com/xuasas/Wandlet/releases/latest) · [核心特性](#核心特性) · [界面预览](#界面预览) · [支持应用](#支持的-ai-与编程工具) · [源码编译](#源码编译)

</div>

---

## 界面预览

### 1. 无感悬浮触发（OpenCode 实拍）
在 OpenCode、VS Code、Cursor、Antigravity、浏览器或微信等任意白名单输入框中输入内容（支持中文、英文、标点、数字与 emoji）并停顿 **1 秒**，输入框右侧自动浮现半透明抗锯齿魔法棒；点击或按下 `Alt + E` 即可流式改写并一键替换回原输入框。

<p align="center">
  <img src="assets/screenshots/opencode-wand.png" width="88%" alt="Wandlet floating magic wand next to OpenCode prompt box" />
</p>

### 2. 现代原生设置与接口管理
支持 OpenAI、DeepSeek、通义千问、Ollama 及任意 OpenAI 兼容接口，内置一键拉取 `/models` 列表与关键词过滤，自适应 Windows 深浅色主题，安装即自动识别系统语言并支持中英文实时切换。

<p align="center">
  <img src="assets/screenshots/settings-api.png" width="49%" alt="Wandlet Settings API Configuration" />
  <img src="assets/screenshots/settings-usage.png" width="49%" alt="Wandlet Usage Analytics Dashboard" />
</p>

### 3. 一键绿色安装程序
提供约 **2.9 MB** 单文件原生安装器 `Wandlet-Setup.exe`，无需管理员权限即可完成当前用户安装，自动注册图标、快捷方式与开机自启，支持无痕卸载。

<p align="center">
  <img src="assets/screenshots/installer.png" width="62%" alt="Wandlet Fluent Setup Installer" />
</p>

---

## 核心特性

* **极致轻量、纯原生 Win32**：无 Electron / WebView2 运行时开销；浮空优化窗按需创建、用完即毁；空闲内存占用低至约 `12–15 MB`（`Private ~2 MB`）。
* **智能防抖与全输入支持**：
  * `SetWinEventHook` + `WH_KEYBOARD_LL` 监听输入停顿（默认 `1000 ms`，可自定义），任意非空白字符（中英文、标点、emoji）均触发，**不记录任何输入明文**。
  * 自动避让中文输入法（IME）候选窗、密码框及浏览器地址栏/短搜索框，避免误触发。
* **不抢焦点的魔法棒 + 双通道读写**：
  * `WS_EX_NOACTIVATE` + `UpdateLayeredWindow` 4 倍超采样渲染，不打断原输入状态，支持多显示器 **PerMonitorV2 DPI** 自适应与工作区边界钳制。
  * **通道 A**：Windows UI Automation (`IUIAutomation2`) 无感直接读取/写回。
  * **通道 B**：带剪贴板快照保护的 `Ctrl+A / Ctrl+C / Ctrl+V` 兜底，兼容 Chromium / Electron / WebView2 桌面软件。
* **3 层工程上下文感知（专为 AI 编程打造）**：
  * **层 1（宿主与窗口指纹）**：识别 OpenCode、Antigravity、VS Code、Cursor、Claude、Codex、终端等宿主及当前文件/项目标题线索。
  * **层 2（工作区技术栈 & Git/近期文件焦点）**：只读解析 `Cargo.toml`、`package.json`、`pyproject.toml`、`go.mod` 与最近修改源码，让第 1 句提示词也能贴合真实项目技术栈。
  * **层 3（本地会话记忆 & 浮窗上下文胶囊）**：按窗口/项目保留近几轮优化脉络，浮窗支持一键开关上下文、绑定项目目录或临时附带剪贴板报错片段。
* **多协议大模型、模型拉取 & 用量趋势**：
  * 支持多套命名配置档（Profile），原生兼容 **OpenAI**、**Anthropic**、**Gemini** 协议与自定义请求头，自动适配推理模型（思考状态提示 + `max_completion_tokens` / `temperature` 自动降级）。
  * 一键请求 `/models` 拉取可用模型清单并按关键词快速筛选。
  * 自动统计真实 `usage`（流式未返回时自动估算并标注），支持 **24h / 7 天 / 30 天** 柱状趋势图、单价费用估算、滚轮翻页与 **CSV 导出**。
* **选区优先、Diff 对比 & 浮窗内二轮微调**：
  * 热键触发默认 **选区优先**（只替换选中文本，保护长文档与终端窗口安全不误发 `SIGINT`）。
  * 浮窗内置 **Diff 红绿对比视图** 与 **快捷微调芯片**（更精简 / 更详细 / 转英文 / 结构化）及自由追问框。
* **隐私安全、历史记录与日常效率**：
  * 非便携模式下使用 **Windows DPAPI** 加密保存 API Key；可选发送前 **本地敏感信息脱敏**（自动占位 `sk-...` / GitHub Token / JWT / PEM / `.env` 密钥并在回填前本地还原）。
  * 支持按应用类型自动路由模板、本地 **优化历史**（检索/置顶/复用）、托盘 **撤回上次替换**、**开机自启开关**、**热键录制器**、从运行窗口一键添加过滤应用、模板 JSON 导入/导出及手动 **检查更新**。
* **中英文自动识别与切换**：启动按 Windows 系统语言自动匹配中文 / English，可在设置页右上角或托盘菜单一键切换。

---

## 快速开始

### 方式一：下载安装包（推荐）

前往 [GitHub Releases](https://github.com/xuasas/Wandlet/releases/latest) 下载最新版的 **`Wandlet-Setup.exe`**，双击即可完成安装（无需管理员权限，支持 `/S` 静默安装与控制面板标准卸载）。

### 方式二：配置大模型接口

首次启动会在 `%APPDATA%\Wandlet\config.toml` 自动生成配置（若程序同目录存在 `config.toml` 则启用便携模式）：

1. 单击或右键系统托盘中的 **Wandlet 紫色魔棒图标** → **设置**（或在任意编辑器按下 `Alt + E` 后点击弹窗）。
2. 选择快速预设（`OpenAI` / `DeepSeek` / `通义千问` / `Ollama`）或填写 `Base URL`、`API Key`（也支持环境变量 `WANDLET_API_KEY` / `OPENAI_API_KEY` / `DEEPSEEK_API_KEY`）。
3. 点击 **获取模型列表** 选择模型，点击 **测试连接** 验证畅通后 **保存并应用**。

### 快捷键

| 快捷键 | 说明 |
|---|---|
| `Alt + E` | 全局兜底热键，立即读取当前输入框并弹出优化浮窗（可在设置修改） |
| `Ctrl + Enter` | 在优化浮窗中一键将结果写回原输入框并关闭浮窗 |
| `Esc` | 关闭优化浮窗或停止流式生成 |

---

## 支持的 AI 与编程工具

默认白名单开箱支持 40+ 款国内外桌面端与浏览器工具（也可随时在设置 → **应用过滤** 自由增删或切换黑名单/全部应用模式）：

* **AI IDE 与编辑器**：`OpenCode`、`Antigravity`、`VS Code` / `Code - Insiders` / `VSCodium`、`Cursor`、`Windsurf`、`Trae` / `Trae CN`、`Qoder` / `Qoder IDE`、`CodeBuddy` / `CodeBuddy CN`、`Kiro`、`Void`、`Positron`、`Zed`、JetBrains 全家桶（`IDEA` / `PyCharm` / `WebStorm` / `CLion` / `GoLand` / `RustRover` / `Rider` / `PhpStorm` / `Android Studio`）、`Visual Studio`
* **AI 桌面助手与客户端**：`Claude`、`ChatGPT`、`Codex`、`Kimi`、`通义千问 (Qianwen / Qwen)`、`MiniMax`、`豆包 (Doubao)`、`腾讯元宝 (Yuanbao)`、`DeepSeek`、`Cherry Studio`、`LobeChat`、`Perplexity`
* **浏览器与日常工具**：`Chrome`、`Edge`、`Firefox`、`Brave`、`Windows Terminal`、`微信`、`QQ`、`飞书 / Lark`、`钉钉`、`Slack`、`Discord`、`Notion`、`Obsidian`、`记事本`

---

## 源码编译

环境要求：Windows 10 / 11 + Rust 工具链（MSVC）+ Windows SDK（含 `rc.exe` 用于嵌入图标资源）。

```powershell
# 1. 运行单元测试与静态检查
cargo test
cargo clippy --all-targets -- -D warnings

# 2. 编译主程序（target\release\wandlet.exe）
cargo build --release

# 3. 打包单文件安装器（输出到 dist\Wandlet-Setup.exe）
.\scripts\build-installer.ps1
```

### 诊断命令

```powershell
.\target\release\wandlet.exe --diagnose
```

可检查 PerMonitorV2 DPI 感知、配置文件解析、`IUIAutomation2` 探测、图标渲染及内存占用。

---

## 开源协议

本项目基于 [MIT License](LICENSE) 开源。如果觉得有帮助，欢迎点一个 **Star ⭐** 支持！
