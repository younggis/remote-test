# RemoteTest Bridge Protocol & MCP Setup Guide

## 1. HTTP Signalling & Local IPC (`127.0.0.1:8765`)

### External Endpoints (Exposed via `tailscale serve`, Token-Protected)
- `GET /` — Serves `mobile-web/` PWA static files (`Cache-Control: no-store, must-revalidate`).
- `GET /api/health` — Returns `{ "status": "ok" }`.
- `GET /api/windows?token=<token>` — Lists visible top-level Windows applications with DWM extended frame bounds, plus a Primary Monitor sentinel entry (`hwnd: -1`).
- `POST /api/offer?token=<token>` — Non-Trickle ICE WebRTC signalling.
  - Request: `{ "sdp": "<offer sdp>", "type": "offer" }`
  - Response: `{ "sdp": "<answer sdp>", "type": "answer" }`
  - When proxied via `tailscale serve` (`Tailscale-User-Login` or `X-Forwarded-For` header present), `host-agent` automatically locks ICE candidates to Tailscale CGNAT IPv4 (`100.64.0.0/10`) to prevent dual-path LAN/IPv6 split-brain.

### Local-Only IPC Endpoints (Rejects Proxied Requests with `403 Forbidden`)
Any request containing `X-Forwarded-For` or `Tailscale-User-Login` is rejected, ensuring `/local/*` is strictly reachable by local processes on the Windows host (such as Python `ai-bridge`):
- `GET /local/status` — Returns active `hwnd`, `window_title`, and `feedback_dir`.
- `POST /local/capture` — Saves the latest uncompressed high-res WGC frame to `.remote-test/captures/` and returns `{ "path", "width", "height", "hwnd", "window_title" }`.
- `POST /local/notify` — Accepts `{ "message": "..." }` and broadcasts `{ "type": "ai_notice", "message": "..." }` over all connected WebRTC DataChannels.

---

## 2. WebRTC DataChannel Protocol (`label = "control"`, ordered)

### Client → Host
```json
{ "type": "list_windows" }
{ "type": "select_window", "hwnd": 123456 }
{ "type": "mouse_click", "u": 0.42, "v": 0.68, "button": "left", "double": false }
{ "type": "mouse_scroll", "u": 0.5, "v": 0.5, "dx": 0, "dy": -120 }
{ "type": "input_text", "text": "测试账号123" }
{ "type": "key_combo", "keys": ["ctrl", "a"] }
{ "type": "request_keyframe" }
{ "type": "ping" }
{
  "type": "submit_feedback",
  "note": "点击保存按钮后列表没有刷新",
  "annotations": [{ "type": "rect", "u": 0.72, "v": 0.12, "w": 0.15, "h": 0.08 }]
}
```
> Note: `hwnd = -1` selects full Primary Monitor capture; any positive `hwnd` captures the monitor containing that window and crops live to its `DWMWA_EXTENDED_FRAME_BOUNDS` (preserving unowned popup/context menus such as WeChat).

### Host → Client
```json
{ "type": "window_list", "windows": [...], "active_hwnd": 123456 }
{ "type": "active_window_changed", "hwnd": 123456, "title": "MyApp", "width": 1280, "height": 800 }
{ "type": "feedback_saved", "id": "20261227_234012_a1b2", "annotated_path": "..." }
{ "type": "ai_notice", "message": "AI 已修复反馈 ..." }
{ "type": "pong" }
{ "type": "error", "message": "..." }
```

---

## 3. Tailscale Serve Zero-VPS Setup

1. Install **Tailscale** on both Windows and Android and sign in to the same Tailnet.
2. Enable **MagicDNS** and **HTTPS Certificates** in the Tailscale Admin Console.
3. On Windows PowerShell, expose `host-agent` via HTTPS:
   ```powershell
   tailscale serve --bg http://127.0.0.1:8765
   tailscale serve status
   ```
4. Launch `host-agent` via `start-host.bat` or manually:
   ```powershell
   $dns = ((tailscale status --json | ConvertFrom-Json).Self.DNSName).TrimEnd('.')
   cd host-agent
   cargo run --release -- --public-url "https://$dns"
   ```

---

## 4. Testing Web Apps with Optional CDP Diagnostics

Launch your target Web app in a clean single-window Edge/Chrome App window with CDP enabled:
```powershell
msedge --app=http://localhost:3000 --window-size=1280,800 --remote-debugging-port=9222
```

---

## 5. MCP Server Configuration

Replace `<path-to-repo>` with your local checkout path (e.g. `D:/projects/remote-test`). Optional environment variables:
- `RTB_LOG_FILE`: path to your target app's dev log file (last 80 lines attached automatically).
- `RTB_CDP_URL`: e.g. `http://127.0.0.1:9222` for optional Edge/Chrome CDP target diagnostics.

### Claude Code (`~/.claude.json` or `.mcp.json`) / Antigravity (`~/.gemini/config/mcp_config.json`)
```json
{
  "mcpServers": {
    "remote-test-bridge": {
      "command": "uv",
      "args": [
        "--directory",
        "<path-to-repo>/ai-bridge",
        "run",
        "python",
        "server.py"
      ],
      "env": {
        "RTB_FEEDBACK_DIR": "<path-to-repo>/.remote-test/feedback",
        "RTB_HOST_URL": "http://127.0.0.1:8765"
      }
    }
  }
}
```

### Codex (`~/.codex/config.toml`)
```toml
[mcp_servers.remote-test-bridge]
command = "uv"
args = ["--directory", "<path-to-repo>/ai-bridge", "run", "python", "server.py"]
enabled = true

[mcp_servers.remote-test-bridge.env]
RTB_FEEDBACK_DIR = "<path-to-repo>/.remote-test/feedback"
RTB_HOST_URL = "http://127.0.0.1:8765"
```

### OpenCode (`~/.config/opencode/opencode.json`)
```json
{
  "mcp": {
    "servers": {
      "remote-test-bridge": {
        "type": "local",
        "command": [
          "uv",
          "--directory",
          "<path-to-repo>/ai-bridge",
          "run",
          "python",
          "server.py"
        ],
        "environment": {
          "RTB_FEEDBACK_DIR": "<path-to-repo>/.remote-test/feedback",
          "RTB_HOST_URL": "http://127.0.0.1:8765"
        }
      }
    }
  }
}
```
