# RemoteTest Bridge

> **零 VPS、低延迟 WebRTC + Tailscale 远程测试工具，内置「手机冻结画红框 → AI MCP 自动修代码」闭环。**

外出只带 Android 手机时，你可以直接通过浏览器/PWA 实时操作运行在 Windows 开发机上的桌面端 EXE 或 Web 应用；发现 Bug 后一键冻结画面、用手指画红框并语音/文字描述提交，随后由 **Claude Code / Codex / OpenCode / Antigravity** 通过 **MCP** 自动读取高清红框截图、最近 20 步操作轨迹与项目日志，定位修复代码并通知手机端复测。

---

## 核心特性

- **零 VPS 组网**：基于 **Tailscale + `tailscale serve`** 实现 Windows ↔ Android 加密直连与免费 Let's Encrypt HTTPS，无需公网服务器、无需自建 TURN。
- **WebRTC H.264 低延迟流**：Rust `host-agent` 基于 `Windows.Graphics.Capture`（DXGI 硬件捕获，彻底告别 Electron/Chrome/GPU 黑屏）→ `Lanczos3` 缩放 → `BGRA→I420` → `OpenH264` 编码 → `webrtc-rs` 推流，Android Chrome 原生硬件解码。
- **单窗裁剪模式（含微信等无主右键弹窗）**：支持独立捕获主屏幕，也支持单应用窗口捕获——底层通过显示器 WGC 合成并按目标窗口真实 DWM 边界实时裁剪，既只看目标窗口、又完整保留微信/Electron/Qt 的独立右键菜单与弹窗。
- **精准触控与 PWA 体验**：纯原生免构建 HTML/JS/CSS PWA，支持双指捏合缩放（最高 4x）、单指平移、横屏全屏沉浸模式、单指长按 450ms 震动触发右键、滚轮滑动、Unicode 中文/语音输入与常用快捷键。
- **Windows 工程级细节**：Per-Monitor V2 DPI 感知、DWM 剔除隐形阴影边框、虚拟桌面多屏精准坐标回注、自动防休眠/防自动锁屏、随机高熵 Token + 二维码配对、全局紧急退出热键（`Ctrl+Alt+Shift+Q`）。
- **AI 反馈闭环（Python FastMCP）**：手机端冻结画面画红框提交 → Rust 在未压缩高清原图上合成 `annotated.png` 并记录最近 20 条操作轨迹 → Python MCP Server 暴露 4 个工具供 AI 读图、读日志、主动截屏自检并回推修复通知到手机。

---

## 系统架构

```mermaid
flowchart LR
    Phone["Android 手机 (Chrome / PWA)\nWebRTC 播放 · 双指缩放 · 红框标注"]
    TS["Tailscale + tailscale serve\n私有加密直连 · 自动 HTTPS (零 VPS)"]
    Agent["host-agent (Rust / Windows)\nWGC 捕获 · OpenH264 · webrtc-rs · SendInput"]
    Store[".remote-test/feedback/\n高清红框图 · 原图 · 操作轨迹"]
    MCP["ai-bridge (Python FastMCP)\nClaude Code / Codex / OpenCode / Antigravity"]

    Phone <-->|"WebRTC H.264 + DataChannel"| TS
    TS <-->|"HTTPS 信令 + UDP"| Agent
    Agent --> Store
    MCP --> Store
    MCP -.->|"本地 HTTP IPC (127.0.0.1:8765)"| Agent
```

---

## 目录结构

```text
remote-test/
├── host-agent/            # Rust (Windows 宿主核心)
│   ├── Cargo.toml
│   └── src/
│       ├── main.rs        # 启动入口、DPI V2、防休眠、DataChannel 路由
│       ├── config.rs      # CLI 参数与随机/固定 Token 配置
│       ├── window.rs      # 窗口枚举、DWM 真实边界、多屏信息、防休眠
│       ├── capture.rs     # WGC 显示器捕获 + DWM 实时裁剪 + Lanczos3 + I420 + OpenH264
│       ├── rtc.rs         # webrtc-rs 推流、RTCP PLI 关键帧、Tailscale ICE 锁定、DataChannel
│       ├── input.rs       # 虚拟桌面坐标映射、SendInput 回注、20 步操作环形缓冲
│       ├── feedback.rs    # 高清原图画红框 (image + imageproc) 与反馈包落盘
│       ├── hotkey.rs      # 终端二维码打印与 Ctrl+Alt+Shift+Q 全局紧急退出
│       ├── protocol.rs    # 信令、DataChannel 与本地 IPC 协议结构
│       └── server.rs      # Axum 静态页托管、/api/offer、/api/windows 与 /local/* IPC
├── mobile-web/            # 纯原生免构建 PWA（由 host-agent 静态托管）
│   ├── index.html
│   ├── manifest.json
│   ├── styles.css
│   ├── app.js             # 工具条、窗口列表、全屏、快捷键与通知
│   ├── rtc.js             # Non-Trickle ICE 建连、3s 心跳与断线重连
│   ├── gesture.js         # 4x 双指缩放/平移、坐标逆映射、450ms 长按右键、滚轮模式
│   └── annotate.js        # 冻结 video 帧到 Canvas、手指画红框与反馈提交
├── ai-bridge/             # Python FastMCP Server
│   ├── pyproject.toml
│   ├── server.py          # MCP 工具定义（兼容 mcp 1.x FastMCP 与 2.x MCPServer）
│   ├── collectors.py      # 项目日志末尾 80 行截取 + 可选浏览器 CDP 诊断
│   └── tests/
│       └── test_bridge.py # 单元测试
├── docs/
│   ├── design.md          # 架构设计方案
│   └── protocol.md        # 完整通信协议、Tailscale 与 MCP 配置指南
├── start-host.bat         # Windows 一键启动脚本
└── LICENSE
```

---

## 快速开始

### 前置依赖
- **Windows 10/11** 开发机：
  - [Rust 工具链](https://rustup.rs/)（含 MSVC 构建工具）
  - [Tailscale](https://tailscale.com/download)（与手机登录同一账号）
  - [Python 3.10+](https://www.python.org/) 与 [`uv`](https://docs.astral.sh/uv/)（用于运行 `ai-bridge` MCP）
- **Android 手机**：安装 Tailscale App 与 Chrome 浏览器。

---

### 第 1 步：配置 Tailscale HTTPS 转发（只需做一次）

1. 打开 Tailscale 后台 [DNS 设置页](https://login.tailscale.com/admin/dns)，开启 **MagicDNS** 与 **HTTPS Certificates**。
2. 在 Windows PowerShell 运行一次（`--bg` 会后台持久化）：
   ```powershell
   tailscale serve --bg http://127.0.0.1:8765
   ```

---

### 第 2 步：启动 Windows `host-agent`

直接双击根目录下的 [`start-host.bat`](start-host.bat)（或命令行运行）：

```powershell
cd host-agent
$dns = ((tailscale status --json | ConvertFrom-Json).Self.DNSName).TrimEnd('.')
cargo run --release -- --public-url "https://$dns"
```

启动后终端会打印配对链接和二维码。如需固定 Token（方便手机「添加到主屏幕」后免扫码一键打开）：

```powershell
cargo run --release -- --public-url "https://$dns" --token "your-strong-secret-token"
```

#### 常用 CLI 参数（均支持环境变量）

| 参数 | 环境变量 | 默认值 | 说明 |
| :--- | :--- | :--- | :--- |
| `--bind` | `RTB_BIND` | `127.0.0.1:8765` | 本地监听地址 |
| `--public-url` | `RTB_PUBLIC_URL` | 无 | Tailscale HTTPS 域名（用于生成二维码） |
| `--token` | `RTB_TOKEN` | 自动生成 32 位随机串 | 会话访问 Token |
| `--max-edge` | `RTB_MAX_EDGE` | `1920` | 推流长边分辨率上限（自动偶数对齐） |
| `--fps` | `RTB_FPS` | `20` | 目标帧率（范围 5~60） |
| `--bitrate` | `RTB_BITRATE` | `3500000` | H.264 目标码率（bps，默认 3.5 Mbps） |
| `--allow-sleep` | `RTB_ALLOW_SLEEP` | `false` | 设为 true 时不再阻止系统自动休眠/锁屏 |

> 按 **`Ctrl + Alt + Shift + Q`** 可在任何时候全局紧急退出 `host-agent`。

---

### 第 3 步：手机端连接与操作

1. 手机打开 **Tailscale** 并连接。
2. 用手机 Chrome 扫描终端二维码（或直接打开 `https://<你的电脑>.<tailnet>.ts.net/?token=<token>`）。
3. 推荐点 Chrome 菜单 **「添加到主屏幕」**，以后像原生 App 一样全屏打开；也可点击页面右上角 **「全屏」** 隐藏地址栏。
4. 点击底部 **「窗口」** 选择目标应用（或选第一项 **「🖥️ 主屏幕」** 完整控制桌面）。

#### 手势与工具条说明
- **双指捏合 / 拖动**：最高 4 倍放大查看小字按钮，点右上角 `1.0x` 重置缩放。
- **单指轻点 / 双击**：精准映射到目标窗口物理像素坐标。
- **单指长按 450ms**：自动触发右键并伴随震动反馈。
- **滚轮模式**：开启后单指上下滑动即滚动目标窗口。
- **⌨️ 输入**：支持中文与 Android 语音转文字，内置 `Enter / Esc / Tab / Ctrl+A/C/V/Z / F5` 等快捷键。
- **🐛 报 Bug**：冻结当前画面 → 手指拖动画红框 → 语音/文字描述 → 提交后自动落盘高清红框图。

---

### 第 4 步：接入 AI（Claude Code / Codex / OpenCode / Antigravity）

`ai-bridge` 为标准 Stdio MCP Server，**无需手动启动**，配置后由 AI 客户端按需自动拉起。

#### 暴露的 MCP 工具
| 工具名 | 功能 |
| :--- | :--- |
| `get_latest_mobile_feedback()` | 获取最新未处理反馈：文字描述、`annotated.png` 绝对路径、最近 20 步操作轨迹、日志末尾 80 行与可选 CDP 诊断 |
| `list_mobile_feedback(limit=5)` | 列出最近的反馈记录及处理状态 |
| `mark_feedback_resolved(id, summary)` | 标记已修复，并通过 `host-agent` 本地 IPC 向手机推送可复测通知 |
| `capture_target_window()` | 主动截取当前目标窗口高清图并返回路径，供 AI 修复后自检 |

详细配置片段（Claude Code / Codex / OpenCode / Antigravity）及 Web 应用 `--remote-debugging-port=9222` 联动方式见 [docs/protocol.md](docs/protocol.md)。

---

## 常见问题（FAQ）

1. **电脑开启了 Clash / 系统代理，浏览器打不开 `https://<pc>.<tailnet>.ts.net`？**
   在代理软件的系统代理绕过列表（Bypass）中加入 `*.ts.net` 和 `100.*`，并重新开关一次 System Proxy。
2. **Android 手机打开 Tailscale 开关无反应？**
   检查手机「系统设置 → VPN」，关闭其他代理 App 的「始终开启的 VPN（Always-on VPN）」。
3. **Android 只能开一个 VPN，外出怎么兼顾 Tailscale 与海外 AI 服务？**
   - 最简单：测 App 报 Bug 时开 Tailscale，反馈落盘到电脑硬盘后切回代理使用手机端 Claude Code / Codex（MCP 跑在电脑本地，不依赖手机持续连着 Tailscale）。
   - Wi-Fi 下也可在电脑代理开启 `Allow LAN`，并在手机 Wi-Fi 设置手动指向电脑 Tailscale IP（绕过 `*.ts.net`）。
4. **外出时电脑自动休眠/锁屏怎么办？**
   `host-agent` 运行时默认调用 `SetThreadExecutionState` 阻止自动睡眠和息屏锁屏。出门前不要手动按 `Win+L`，直接关闭显示器物理电源键（或将笔记本接通电源合盖设为「不采取任何操作」）即可。

---

## 开发与测试

```powershell
# Rust 宿主单元测试
cd host-agent
cargo test

# Python FastMCP 单元测试
cd ai-bridge
uv run --with mcp --with httpx --with pytest pytest -v tests/test_bridge.py
```

## License

[MIT](LICENSE)
