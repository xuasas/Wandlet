# Wandlet — 极简 Windows 桌面级提示词优化器

Wandlet 是一款基于 **纯 Rust + 原生 Win32 API** 构建的轻量级 Windows 后台提示词（Prompt）优化工具。常驻后台内存占用低、单文件绿色运行，无需浏览器内核。

## 核心特性

* **极简轻量**：无 Electron / WebView2 依赖，后台常驻内存低、单可执行文件体积小；浮空编辑窗**按需创建、用完即毁**。
* **无感感知与防抖**：
  * `SetWinEventHook` + `WH_KEYBOARD_LL` 监听输入停顿（默认 1 秒，可配置），支持中英文、标点、数字与 emoji 等任意非空白输入，**不记录任何输入明文**。
  * 自动识别中文输入法（IME）候选框/拼字状态、密码框及地址栏/搜索框，避免误触发。
* **不抢焦点的魔法棒悬浮窗**：采用 `WS_EX_NOACTIVATE` + `UpdateLayeredWindow` 抗锯齿渲染，点击时不打断原输入框状态；支持多显示器 **PerMonitorV2 DPI** 自适应与工作区边界钳制。
* **双通道文本读写引擎**：
  * **通道 A**：Windows UI Automation (`IUIAutomation2`，50ms 超时保护) 优先无感读取/写回。
  * **通道 B**：带剪贴板快照（`GetClipboardSequenceNumber()` 安全校验）的无痕 `Ctrl+A / Ctrl+C / Ctrl+V` 兜底，兼容 Chrome、Edge、Electron（Cursor/VS Code/飞书等）及微信等桌面应用。
* **3 层智能上下文感知（专为 AI 编程助手优化）**：
  * **层 1（宿主与窗口指纹）**：识别 Antigravity、VS Code、Cursor、Claude、Codex、终端等宿主环境与当前文件/项目标题线索。
  * **层 2（工作区技术栈 & Git/近期文件焦点）**：只读解析 `Cargo.toml` / `package.json` / `pyproject.toml` / `go.mod` 与最近修改文件，消除模型脱离项目瞎猜技术栈的问题。
  * **层 3（本地多轮记忆 & 克制输出策略）**：按项目/窗口记录最近优化意图并收敛输出篇幅；浮窗提供**上下文胶囊**一键查看、绑定项目目录及附带剪贴板片段。
* **OpenAI 兼容流式优化与用量统计**：支持 OpenAI、DeepSeek、通义千问、本地 Ollama 等兼容接口，支持主动拉取 `/models` 模型列表与关键词筛选、按模型/供应商/小时统计 Token 消耗，并支持界面中英文自动识别与一键切换。

## 快速开始

### 方式一：一键安装（推荐）

直接下载并双击运行仓库内置的 [dist/Wandlet-Setup.exe](dist/Wandlet-Setup.exe)（单文件 2.9 MB，无需管理员权限、无需安装依赖，自动识别系统中文/英文语言并生成桌面与开始菜单图标）。

### 方式二：从源码编译

```powershell
cargo build --release
.\target\release\wandlet.exe
```

编译产物位于 `target\release\wandlet.exe`。如需重新打包安装程序，运行：

```powershell
.\scripts\build-installer.ps1
```

### 2. 配置模型接口

首次启动会自动生成配置文件（默认路径 `%APPDATA%\Wandlet\config.toml`；若同目录存在 `config.toml` 则优先使用便携模式）：

1. 右键点击系统托盘中的 **Wandlet 魔法棒图标** -> **设置...**。
2. 选择预设（`OpenAI` / `DeepSeek` / `Ollama`）或填入自定义 `Base URL`、`API Key` 与 `模型名称`（也支持环境变量 `WANDLET_API_KEY`、`OPENAI_API_KEY`、`DEEPSEEK_API_KEY`）。
3. 点击 **测试连接** 验证接口畅通，然后点击 **保存并应用**。

### 3. 日常使用与快捷键

* **自动触发**：在白名单应用（如 Chrome、Edge、Cursor、VS Code、微信、ChatGPT 等）中输入提示词并停顿约 1.5 秒，输入框右下角会出现魔法棒图标；左键点击即可弹出优化浮窗，右键点击可暂隐本次提示。
* **全局热键兜底**：在任意可输入窗口按下 `Alt + E`（可在设置中修改）直接读取当前输入框内容并唤起优化浮窗。
* **浮窗快捷键**：
  * `Ctrl + Enter`：将优化结果一键写回原输入框并销毁浮窗。
  * `Esc`：关闭浮窗并停止当前流式生成。

## 诊断命令

```powershell
.\target\release\wandlet.exe --diagnose
```

可检查 DPI 感知、配置文件解析、`IUIAutomation2` 初始化与 50ms 超时设置、图标渲染及当前进程内存占用。
