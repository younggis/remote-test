# RemoteTest Bridge — 轻量级远程测试与 AI 反馈闭环 MVP 技术方案（WebRTC + 零 VPS 版）

> **目标场景**：外出时仅携带 Android 手机，在手机上实时操作并测试运行在 Windows 开发机上的 C 端 / B 端产品（桌面应用与 Web 应用），发现问题后一键标注截图并连同上下文日志通过 **MCP** 交给 Claude Code / Codex 自动修复，形成「远程验收 → 标注反馈 → AI 修复 → 即时复测」的闭环。
>
> **核心定案**：
> 1. **零 VPS 成本**：使用 **Tailscale + `tailscale serve`** 实现 Windows 与 Android 加密直连与免费 HTTPS，无需购买公网服务器、无需自建 TURN。
> 2. **WebRTC 低延迟流**：画面走 **WebRTC H.264 视频轨**（支持高帧率动效与丝滑交互），控制指令走 **WebRTC DataChannel**。
> 3. **技术栈分工**：**Rust**（Windows 单窗采集、H.264 编码、WebRTC 服务、输入回注、内置信令与静态页托管）+ **Python**（FastMCP Server、日志/CDP 收集与 AI 反馈桥接）+ **Android Web/PWA**（零安装）。

---

## 1. 架构取舍与核心优势

| 维度 | 传统远程桌面 | 本方案（WebRTC + 零 VPS） |
| :--- | :--- | :--- |
| **网络穿透与部署** | 依赖商业中继或自建 VPS + TURN | **Tailscale 私人加密组网**（Windows + Android 免费安装），`tailscale serve` 自动提供合法 HTTPS 证书，零公网暴露面 |
| **采集范围** | 整个桌面（手机上字极小、暴露隐私） | **单应用窗口采集**（只传目标窗口；Web 产品用无边框浏览器窗口承载） |
| **流媒体传输** | 自定义协议或重型全桌面编码 | **WebRTC H.264（视频轨）+ DataChannel（控制轨）**，Android Chrome 原生硬件解码，延迟 50~150ms |
| **手机端形态** | 原生 Android App | **纯网页 / PWA**（Android Chrome 直接打开，可添加到桌面全屏运行，免打包） |
| **AI 闭环** | 无 | **Python FastMCP 深度集成**（手机暂停画面 → 画红框 + 语音转文字 → 自动打包高清标注图/点击轨迹/日志供 Claude Code / Codex 调用） |

---

## 2. 总体系统架构

由于采用 **Tailscale** 组网，**不再需要独立的公网中继服务器**。Windows 端的 Rust `host-agent` 直接托管 Mobile Web 静态页面与 WebRTC 信令接口，通过 `tailscale serve` 暴露为仅你本人 Tailnet 可访问的 HTTPS 地址。

```mermaid
flowchart LR
    subgraph Android["Android 手机端 (Chrome / PWA)"]
        VIDEO["WebRTC video 硬件解码\n+ CSS 双指缩放/平移"]
        CTRL["DataChannel 控制\n点击 / 右键 / 滚轮 / 输入"]
        BUG["冻结帧 + Canvas 红框标注\n+ 语音转文字"]
    end

    subgraph Mesh["Tailscale 私有加密网络 (零 VPS)"]
        TS["tailscale serve (自动 HTTPS)\nWireGuard 点对点 / 免费 DERP 穿透"]
    end

    subgraph Windows["Windows 开发机"]
        AGENT["Host Agent (Rust)\nWGC 单窗采集 + H.264 编码\nWebRTC + Axum 信令/静态页 + SendInput"]
        APP["被测目标应用\n(桌面端 EXE / Edge App 模式 Web)"]
        STORE["本地反馈目录\n(.remote-test/feedback)"]
        MCP["AI Bridge (Python FastMCP)\nMCP 工具 + 日志/CDP 采集"]
    end

    VIDEO <-->|"WebRTC H.264 视频轨"| TS
    CTRL <-->|"WebRTC DataChannel (JSON)"| TS
    BUG -->|"DataChannel 提交标注"| TS
    TS <-->|"HTTPS 信令 + WebRTC UDP"| AGENT
    AGENT -->|"WGC 窗口捕获"| APP
    AGENT -->|"SendInput 坐标回注"| APP
    AGENT -->|"保存高清红框图 + 点击轨迹"| STORE
    MCP -->|"读取反馈包 / 抓日志 / CDP"| STORE
    MCP -.->|"本地 HTTP IPC (127.0.0.1)"| AGENT
```

### 模块职责分工

1. **`host-agent`（Rust，运行在 Windows）**：
   - 枚举窗口、GPU 硬件加速单窗口捕获（WGC）、BGRA→I420 色彩转换与 H.264 编码。
   - 内置 `axum` HTTP 服务（仅监听 `127.0.0.1:8765`）：托管 `mobile-web` 静态文件、处理 WebRTC SDP 信令交换，并为本地 `ai-bridge` 提供查询/主动截屏 IPC 接口。
   - 通过 `webrtc-rs` 推流 H.264 视频轨，通过 DataChannel 接收手机端操作并调用 `SendInput` 精准回注。
2. **`mobile-web`（原生 HTML/JS/CSS PWA，由 `host-agent` 静态托管）**：
   - 使用 `<video autoplay playsinline muted>` 硬件解码 WebRTC 流，外层叠加透明交互层实现双指缩放/平移与坐标逆映射。
   - 提供单手操作工具条（左键/右键、长按右键、滚轮模式、文本输入、窗口切换、报 Bug 标注面板）。
3. **`ai-bridge`（Python FastMCP，运行在 Windows）**：
   - 作为标准 MCP Server 接入 Claude Code / Codex。
   - 读取 `.remote-test/feedback/` 下的最新反馈包，补充读取被测项目的开发日志尾部（及 Web 端可选的 Chrome DevTools Protocol 报错），并可调用 `host-agent` 本地 IPC 主动截屏验证修复效果。

---

## 3. 核心交互时序

### 3.1 零 VPS WebRTC 建连与实时控制时序

```mermaid
sequenceDiagram
    participant Phone as Android 手机 (Tailscale)
    participant Host as Rust Host Agent (tailscale serve)
    participant App as 被测应用窗口

    Phone->>Host: HTTPS GET / (加载 PWA 静态页 + 校验 Token)
    Phone->>Phone: 创建 RTCPeerConnection + DataChannel("control")
    Phone->>Host: POST /api/offer (携带 SDP Offer + ICE Candidates)
    Host->>Host: 创建 RTCPeerConnection + 挂载 H.264 视频轨
    Host-->>Phone: 返回 SDP Answer + Host ICE Candidates
    Note over Phone,Host: WebRTC P2P 直连建立 (经 Tailscale 网卡，无需自建 TURN)

    Host->>Phone: DataChannel 发送 window_list
    Phone->>Host: DataChannel 发送 select_window (hwnd)

    loop WGC 实时编码推流 (最高 30fps)
        Host->>App: WGC 捕获目标窗口 BGRA 帧
        Host->>Host: 缩放(按需) → I420 → OpenH264 编码
        Host->>Phone: WebRTC VideoTrack 推送 H.264 Sample
    end

    Phone->>Host: DataChannel: mouse_click (u=0.42, v=0.68, button="right")
    Host->>App: 坐标映射 + 置顶窗口 + SendInput 右键点击
    App-->>Host: 弹出右键菜单 (下一帧立即通过 WebRTC 呈现)
```

### 3.2 MCP 一键反馈给 AI 闭环时序

```mermaid
sequenceDiagram
    participant Phone as Android 手机端
    participant Host as Rust Host Agent
    participant MCP as Python FastMCP Server
    participant AI as Claude Code / Codex

    Phone->>Phone: 点击「报 Bug」→ 将当前 video 帧绘制到 Canvas 冻结
    Phone->>Phone: 手指画红框 + Android 语音转文字描述问题
    Phone->>Host: DataChannel: submit_feedback (annotations + note)
    Host->>Host: 在最近一帧未压缩高清图上画红框 → annotated.png
    Host->>Host: 写入 report.json (问题描述 + 最近 20 条点击轨迹)
    Host-->>Phone: DataChannel: feedback_saved (id)
    Note over Phone,AI: 你在手机 Claude Code / Codex App 发一句："修一下刚提交的远程测试反馈"
    AI->>MCP: 调用 get_latest_mobile_feedback()
    MCP->>MCP: 读取 report.json + 截取项目日志末尾 80 行 (+ 可选 Web CDP 报错)
    MCP-->>AI: 返回 annotated.png 路径 + 描述 + 点击轨迹 + 日志上下文
    AI->>AI: 读图定位红框位置、修改代码并触发热重载
    AI->>MCP: (可选) 调用 capture_target_window() 自检修复结果
```

---

## 4. 关键技术选型与避坑指南

### 4.1 零 VPS 网络层：Tailscale + `tailscale serve`

为什么必须配 `tailscale serve` 而非直接访问 `http://100.x.y.z:8765`？

> [!IMPORTANT]
> Android Chrome 对非 `localhost` 的纯 HTTP 页面会禁用多项关键 Web API（包括部分 WebRTC 能力、PWA 安装、`navigator.vibrate` 震动反馈、剪贴板等）。

使用 Tailscale 内置的 HTTPS 反向代理（个人免费版自带），在 Windows 上执行一条命令即可：

```powershell
# 在 Tailscale 控制台开启 MagicDNS 与 HTTPS Certificates 后执行：
tailscale serve --bg http://127.0.0.1:8765
```

效果：
- 自动获得带合法 Let's Encrypt 证书的私有域名：`https://<你的电脑名>.<tailnet名>.ts.net`。
- 手机装好 Tailscale 后，无论连 4G/5G 还是咖啡馆 Wi-Fi，打开该地址即可直接建立 WebRTC 连接。
- **WebRTC ICE 穿透说明**：`webrtc-rs` 在收集本地主机候选地址（Host Candidates）时，会自动包含 Tailscale 虚拟网卡的 `100.x.y.z` IP；手机端通过 Tailscale 隧道直达该 IP，**彻底绕开运营商对称 NAT 问题，无需购买任何公网 TURN 服务器**。
- **双层安全防护**：除 Tailscale 账号级隔离外，`host-agent` 仍生成会话随机 `token`（启动时在终端打印带 Token 的二维码），并保留本地紧急断连热键（`Ctrl+Alt+Shift+Q`）。

---

### 4.2 Windows 宿主 Agent（Rust + WebRTC）

#### 推荐 Crate 组合

| 功能 | 推荐 Crate | 说明 |
| :--- | :--- | :--- |
| 异步运行时 | `tokio` | 管理 WebRTC 异步任务、HTTP 信令与本地 IPC |
| WebRTC 协议栈 | `webrtc`（`webrtc-rs`） | Rust 生态最成熟的纯 Rust WebRTC 栈，完整支持 H.264 `TrackLocalStaticSample` 与 `RTCDataChannel` |
| H.264 编码器 | `openh264` | **MVP 最优解**：纯 `cargo build` 可编（无需手动装 FFmpeg/x264），输出 H.264 Constrained Baseline，Android Chrome 100% 硬件解码 |
| 色彩空间转换 | `yuvutils-rs` | 高性能 SIMD 实现 `BGRA → YUV420p (I420)`，满足 OpenH264 输入格式 |
| 图像缩放 | `fast_image_resize` | 针对 4K 屏幕窗口自动等比缩放到 1080p/720p（长边偶数对齐，满足 H.264 要求） |
| 单窗口采集 | `windows-capture` | 封装 `Windows.Graphics.Capture`（DXGI），支持所有 GPU 加速窗口 |
| Windows API | `windows`（`windows-rs`） | DPI 感知、窗口枚举、DWM 边界、`SendInput` |
| 信令 & 静态页 & IPC | `axum` | 监听 `127.0.0.1:8765`（给 Tailscale 转发）与本地 MCP 查询接口 |
| 红框绘制（反馈图） | `image` + `imageproc` | 在未压缩原图上绘制高清红框，供 AI 精准读图 |

#### 编码与带宽策略（兼顾流畅度与手机流量）
- **分辨率对齐**：H.264 编码要求宽高均为偶数；对于 2K/4K 高分屏窗口，按需缩放至长边不超过 `1280px`（B 端文字清晰度可切至 `1600px`）。
- **帧率与码率**：
  - 默认目标帧率 `20fps`（可按需调至 `30fps`），目标码率 `1.5 Mbps`（5G/Wi-Fi 均无压力，每分钟约 11MB 流量）。
  - **静止降频**：WGC 本身是事件驱动出帧的（窗口画面不变时不会高频触发回调），只在画面变化或需要保活关键帧时喂给编码器，静止看文档/表格时几乎零流量。
  - **关键帧（IDR）响应**：监听 WebRTC RTCP PLI / FIR 丢包反馈，以及手机端首次连入或切换窗口时，立即调用 OpenH264 `force_intra_frame()` 输出关键帧，确保秒开画面不花屏。

#### Windows 平台 4 个必踩大坑（提前规避）

> [!WARNING]
> 以下 4 个问题是 Windows 远程控制最常见的翻车点，MVP 第一阶段必须全部处理：

1. **禁止用 GDI `BitBlt` 抓屏**：Chrome、Edge、Electron、Tauri、WPF、egui 等 GPU 加速窗口会抓出纯黑画面，必须用 **Windows.Graphics.Capture (WGC)**。
2. **必须开启 Per-Monitor V2 DPI 感知**：启动时第一时间调用 `SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)`，避免 Windows 125%/150%/200% 缩放导致点击偏移。
3. **剔除 Win10/11 隐形阴影边框**：使用 `DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, ...)` 获取真实可见边界，而非 `GetWindowRect`。
4. **权限隔离（UIPI）与最小化恢复**：
   - 被测应用若以管理员运行，`host-agent` 也需同级权限，否则 `SendInput` 会被系统静默丢弃。
   - 窗口最小化时（`IsIconic(hwnd)`）WGC 会暂停出帧，切换窗口或收到点击时自动 `ShowWindow(SW_RESTORE)` + `SetForegroundWindow`。

#### 虚拟桌面坐标映射公式（支持多显示器）

$$\text{px} = \text{rect.left} + u \times (\text{rect.right} - \text{rect.left})$$

$$\text{py} = \text{rect.top} + v \times (\text{rect.bottom} - \text{rect.top})$$

$$\text{abs\_x} = \frac{(\text{px} - \text{vdesk\_left}) \times 65535}{\text{vdesk\_width}}, \quad \text{abs\_y} = \frac{(\text{py} - \text{vdesk\_top}) \times 65535}{\text{vdesk\_height}}$$

---

### 4.3 Android 手机端（Mobile Web / PWA）

- **硬件解码播放**：WebRTC 视频轨直接绑定到 `<video autoplay playsinline muted>`，流畅度与功耗远优于 JS 解码。
- **局部放大与精准点击（核心痛点解法）**：
  - 用一个容器包裹 `<video>`，通过双指手势动态修改 CSS `transform: translate(tx, ty) scale(s)`（支持最高 4 倍放大查看 B 端密集按钮）。
  - 单指轻点时，通过 `video.getBoundingClientRect()` 获取视频画面在屏幕上的实际渲染矩形，直接换算出归一化坐标：
    `u = (clientX - rect.left) / rect.width`，`v = (clientY - rect.top) / rect.height`
    （`getBoundingClientRect()` 会自动计入 CSS `scale/translate` 变换，计算极其简洁精准！）。
- **单手悬浮工具条**：
  - `[左键 / 右键]` 模式切换 + **单指长按 450ms 自动触发右键**（配 `navigator.vibrate(25)` 震动提示）
  - `[滚轮模式]` 切换后单指上下滑动发送 `mouse_scroll`
  - `[输入文字]` 唤起 Android 输入法（原生支持语音转文字），发送后以 Unicode 注入目标窗口
  - `[切换窗口]` 动态切换目标桌面应用或 Web 测试窗口
  - `[🐛 报 Bug]` 将当前 `<video>` 帧绘制到全屏 `<canvas>` 冻结 → 手指画红框 + 语音/文字描述 → 通过 DataChannel 提交

---

### 4.4 Web 产品与桌面产品的统一测试方式

- **桌面端产品**（Rust / Electron / Tauri / WPF / Qt / Python GUI）：直接选择其主窗口。
- **Web 端产品**：在 Windows 上用 Edge/Chrome 无边框 App 模式启动，自动成为一个干净的单窗口：
  ```powershell
  msedge --app=http://localhost:3000 --window-size=1280,800 --remote-debugging-port=9222
  ```
  - 复用同一套 WGC 采集与 WebRTC 推流。
  - **额外红利**：开启 `--remote-debugging-port=9222` 后，Python `ai-bridge` 在整理 Bug 报告时，可通过 CDP 自动附带浏览器 `Console Error` 与失败的 `Network` 请求。

---

### 4.5 AI 反馈闭环（Python FastMCP）

在 Windows 开发机运行 Python MCP Server（使用官方 `mcp` SDK 的 `FastMCP`），直接配置到 Claude Code 或 Codex 的 MCP 列表中。

#### 本地反馈包结构（`.remote-test/feedback/<id>/`）
```text
.remote-test/
└── feedback/
    └── 20261227_234012_a1b2/
        ├── annotated.png   # 高清原图 + 手机端画的红框标注
        ├── raw.png         # 原始无标注截图
        ├── report.json     # 问题描述、目标窗口名、分辨率、最近 20 条点击/输入轨迹
        └── context.txt     # 自动截取的配置日志末尾 80 行 (+ Web 端可选 CDP 报错)
```

#### MCP 暴露的核心工具

| 工具名 | 作用 | 返回内容 |
| :--- | :--- | :--- |
| `get_latest_mobile_feedback()` | 获取最新一条未处理的手机端测试反馈 | 问题描述、红框坐标、`annotated.png` 绝对路径、最近 20 步点击轨迹、日志末尾与 CDP 报错 |
| `list_mobile_feedback(limit=5)` | 查看最近的测试反馈列表 | 反馈 ID、时间、状态、简短描述 |
| `mark_feedback_resolved(id, summary)` | AI 修复后标记该反馈已处理 | 更新状态，并可选通过 `host-agent` IPC 推送一条提示到手机端「AI 已修复，可复测」 |
| `capture_target_window()` | AI 修复并热重载后主动截屏自检 | 触发 `host-agent` 保存当前窗口截图并返回路径 |

---

## 5. 通信协议定义（信令 + DataChannel）

### 5.1 信令接口（HTTPS over Tailscale）

- `POST /api/offer?token=<session_token>`
  - 请求体：`{ "sdp": "...", "type": "offer" }`（MVP 使用 Non-Trickle ICE，等待前端 `iceGatheringState === 'complete'` 后一次性 POST，信令最简单、单次往返即可建连！）
  - 响应体：`{ "sdp": "...", "type": "answer" }`

### 5.2 DataChannel（标签名：`control`，有序可靠传输）

**Host → Client：**
```json
{ "type": "window_list", "windows": [{ "hwnd": 123456, "title": "MyApp - Dev", "width": 1280, "height": 800 }] }
{ "type": "feedback_saved", "id": "20261227_234012_a1b2" }
{ "type": "ai_notice", "message": "AI 已修复反馈 a1b2，页面已热重载，请复测" }
```

**Client → Host：**
```json
{ "type": "select_window", "hwnd": 123456 }
{ "type": "mouse_click", "u": 0.42, "v": 0.68, "button": "left", "double": false }
{ "type": "mouse_scroll", "u": 0.5, "v": 0.5, "dx": 0, "dy": -120 }
{ "type": "input_text", "text": "测试账号123" }
{ "type": "key_combo", "keys": ["ctrl", "a"] }
{ "type": "request_keyframe" }
{
  "type": "submit_feedback",
  "note": "点击保存按钮后列表没有刷新",
  "annotations": [{ "type": "rect", "u": 0.72, "v": 0.12, "w": 0.15, "h": 0.08 }]
}
```

---

## 6. 建议仓库目录结构

```text
remote-test-bridge/
├── host-agent/              # Rust (Windows 宿主机核心)
│   ├── Cargo.toml
│   └── src/
│       ├── main.rs          # CLI 启动、DPI 感知、二维码打印、紧急热键
│       ├── window.rs        # 窗口枚举、DWM 真实边界、窗口激活恢复
│       ├── capture.rs       # WGC 抓帧 + 缩放 + BGRA→I420 + OpenH264 编码
│       ├── rtc.rs           # webrtc-rs 建连、VideoTrack 推流、DataChannel 路由
│       ├── input.rs         # 虚拟桌面坐标映射 + SendInput 回注
│       ├── feedback.rs      # 高清原图画红框、点击轨迹环形缓冲、落盘
│       └── server.rs        # Axum: 托管 mobile-web + /api/offer 信令 + 本地 IPC
├── mobile-web/              # 纯前端 PWA (嵌入或由 host-agent 静态托管)
│   ├── index.html
│   ├── manifest.json
│   ├── rtc.js               # RTCPeerConnection + DataChannel 封装与重连
│   ├── gesture.js           # 双指缩放/平移、getBoundingClientRect 坐标换算、长按右键
│   └── annotate.js          # 冻结 video 帧 + 红框标注 + 反馈提交
├── ai-bridge/               # Python (FastMCP Server)
│   ├── pyproject.toml
│   ├── server.py            # FastMCP 工具定义 (get_latest_mobile_feedback 等)
│   └── collectors.py        # 本地开发日志尾部截取 + 可选 Edge/Chrome CDP 报错收集
└── docs/
    └── protocol.md
```

---

## 7. MVP 分阶段实施计划（5 天跑通）

### Phase 1（Day 1~2）：Windows 单窗采集 + H.264 编码 + WebRTC 推流
- [ ] 初始化 Rust `host-agent`，完成 Per-Monitor V2 DPI 感知、窗口枚举与 DWM 边界获取。
- [ ] 打通 `windows-capture` → `fast_image_resize`（偶数对齐）→ `yuvutils-rs`（I420）→ `openh264` 编码流水线。
- [ ] 集成 `webrtc-rs` 与 `axum` `/api/offer` 信令接口，推送 H.264 `TrackLocalStaticSample`。
- **验收标准**：本机浏览器打开测试页，能以 < 150ms 延迟流畅看到目标窗口的 WebRTC 视频流。

### Phase 2（Day 3）：Tailscale 零 VPS 穿透 + DataChannel 精准回注
- [ ] 配置 Windows + Android Tailscale 与 `tailscale serve --bg http://127.0.0.1:8765`。
- [ ] 在 `host-agent` 实现 DataChannel 指令处理与 `SendInput`（左键、右键、双击、滚轮、Unicode 文本输入）。
- [ ] 启动终端打印带随机 Token 的配对二维码。
- **验收标准**：Android 切到 **5G 移动网络**，扫码打开页面，能丝滑观看画面并精准操作 Windows 桌面应用及 Edge App 模式网页。

### Phase 3（Day 4）：Android 触控交互体验打磨
- [ ] 完成 `mobile-web` PWA 配置、双指缩放/平移与点击坐标精准映射。
- [ ] 完成单手悬浮工具条（左/右键切换、长按 450ms 震动右键、滚轮模式、输入法文本注入、窗口切换）。
- [ ] 加入关键帧请求（PLI）与断线一键重连。
- **验收标准**：单手在手机上测试 B 端密集后台表单和 C 端应用无误触，缩放流畅。

### Phase 4（Day 5）：Python FastMCP 接入与 AI 闭环
- [ ] 完成手机端「报 Bug」冻结画面 + 红框标注 + 语音/文字提交。
- [ ] `host-agent` 实现点击轨迹缓冲与高清原图画红框保存（`.remote-test/feedback/`）。
- [ ] 编写 Python `FastMCP`（`ai-bridge`），接入 Claude Code / Codex，支持读取反馈、截取日志、标记已修复并推送通知到手机端。
- **验收标准**：手机端测出 Bug → 圈红框提交 → 在手机 AI App 让 Claude Code/Codex 调用 MCP 获取反馈并修复 → 手机端收到可复测提示并直接验证通过。

---

## 8. 后续演进方向（MVP 之后再优化）

1. **硬件编码加速（v1.5）**：将 OpenH264 软编升级为 Windows Media Foundation 硬件编码（NVENC / QuickSync / AMF），进一步降低开发机 CPU 占用。
2. **Web CDP 自动抓错**：当检测到目标窗口为带 `--remote-debugging-port` 的 Edge/Chrome 时，自动在反馈包里附带 Console Error 与 HTTP 5xx 请求。
3. **跨平台宿主**：增加 macOS 宿主支持（`ScreenCaptureKit` + VideoToolbox + `CGEventPost`）。
4. **公网可选中继**：如果未来要做成对外分享给别人用的开源产品，再按需补充轻量信令与 TURN 支持。
