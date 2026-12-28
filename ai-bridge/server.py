"""RemoteTest Bridge - Python FastMCP Server for Claude Code / Codex."""

from __future__ import annotations

import json
import os
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

import httpx
try:
    from mcp.server.fastmcp import FastMCP
except ImportError:
    # Compatibility with mcp >= 2.0 where FastMCP was renamed to MCPServer
    from mcp.server.mcpserver import MCPServer as FastMCP

from collectors import collect_cdp_diagnostics, tail_log_file

DEFAULT_FEEDBACK_DIR = Path(__file__).resolve().parent.parent / ".remote-test" / "feedback"
DEFAULT_HOST_URL = "http://127.0.0.1:8765"

mcp = FastMCP("RemoteTest Bridge")


def get_feedback_dir() -> Path:
    env_dir = os.environ.get("RTB_FEEDBACK_DIR", "").strip()
    if env_dir:
        return Path(env_dir).expanduser().resolve()
    return DEFAULT_FEEDBACK_DIR.resolve()


def get_host_url() -> str:
    return os.environ.get("RTB_HOST_URL", DEFAULT_HOST_URL).strip().rstrip("/")


def _iter_feedback_reports(feedback_dir: Path) -> list[tuple[Path, dict[str, Any]]]:
    if not feedback_dir.exists():
        return []
    entries: list[tuple[Path, dict[str, Any]]] = []
    for child in sorted(feedback_dir.iterdir(), key=lambda p: p.name, reverse=True):
        if not child.is_dir():
            continue
        report_file = child / "report.json"
        if not report_file.exists():
            continue
        try:
            data = json.loads(report_file.read_text(encoding="utf-8"))
            entries.append((child, data))
        except Exception:
            continue
    return entries


def _write_context_file(pkg_dir: Path, log_info: dict[str, Any], cdp_info: dict[str, Any]) -> Path:
    lines: list[str] = []
    lines.append("=== LOG TAIL ===")
    if log_info.get("lines"):
        lines.extend(log_info["lines"])
    else:
        lines.append(log_info.get("note", "(no logs)"))

    if cdp_info.get("enabled"):
        lines.append("\n=== CDP DIAGNOSTICS ===")
        lines.append(json.dumps(cdp_info, ensure_ascii=False, indent=2))

    ctx_path = pkg_dir / "context.txt"
    ctx_path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return ctx_path


@mcp.tool()
def get_latest_mobile_feedback() -> dict[str, Any]:
    """Return the latest unresolved mobile bug feedback with annotated screenshot path,
    recent 20 click/input actions, trailing 80 lines of configured project log, and optional CDP info.
    """
    feedback_dir = get_feedback_dir()
    reports = _iter_feedback_reports(feedback_dir)

    target: tuple[Path, dict[str, Any]] | None = None
    for pkg_dir, report in reports:
        if report.get("status", "open") != "resolved":
            target = (pkg_dir, report)
            break

    if target is None:
        return {
            "found": False,
            "message": f"No unresolved mobile feedback found in {feedback_dir}",
        }

    pkg_dir, report = target
    annotated_path = str((pkg_dir / "annotated.png").resolve())
    raw_path = str((pkg_dir / "raw.png").resolve())

    log_info = tail_log_file(os.environ.get("RTB_LOG_FILE"), max_lines=80)
    cdp_info = collect_cdp_diagnostics(os.environ.get("RTB_CDP_URL"))
    context_path = _write_context_file(pkg_dir, log_info, cdp_info)

    return {
        "found": True,
        "id": report.get("id", pkg_dir.name),
        "created_at": report.get("created_at"),
        "status": report.get("status", "open"),
        "note": report.get("note", ""),
        "window_title": report.get("window_title"),
        "resolution": {"width": report.get("width"), "height": report.get("height")},
        "annotated_image_path": annotated_path,
        "raw_image_path": raw_path,
        "context_file_path": str(context_path.resolve()),
        "annotations": report.get("annotations", []),
        "recent_actions": report.get("recent_actions", []),
        "log_tail": log_info,
        "cdp_diagnostics": cdp_info,
    }


@mcp.tool()
def list_mobile_feedback(limit: int = 5) -> list[dict[str, Any]]:
    """List recent mobile feedback items (newest first)."""
    feedback_dir = get_feedback_dir()
    reports = _iter_feedback_reports(feedback_dir)
    limit = max(1, min(limit, 50))

    items: list[dict[str, Any]] = []
    for pkg_dir, report in reports[:limit]:
        items.append(
            {
                "id": report.get("id", pkg_dir.name),
                "created_at": report.get("created_at"),
                "status": report.get("status", "open"),
                "note": report.get("note", ""),
                "window_title": report.get("window_title"),
                "annotated_image_path": str((pkg_dir / "annotated.png").resolve()),
                "resolution_summary": report.get("resolution_summary"),
            }
        )
    return items


@mcp.tool()
def mark_feedback_resolved(id: str, summary: str) -> dict[str, Any]:
    """Mark a mobile feedback item as resolved and notify the mobile client via host-agent local IPC."""
    feedback_dir = get_feedback_dir()
    pkg_dir = feedback_dir / id
    report_file = pkg_dir / "report.json"

    if not report_file.exists():
        return {"ok": False, "error": f"Feedback '{id}' not found at {report_file}"}

    report = json.loads(report_file.read_text(encoding="utf-8"))
    report["status"] = "resolved"
    report["resolution_summary"] = summary
    report["resolved_at"] = datetime.now(timezone.utc).isoformat()
    report_file.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")

    # Best-effort push notification to mobile PWA via host-agent local IPC
    notified = False
    notify_error: str | None = None
    notice_text = f"AI 已修复反馈 {id}：{summary}"
    try:
        resp = httpx.post(
            f"{get_host_url()}/local/notify",
            json={"message": notice_text},
            timeout=2.0,
        )
        resp.raise_for_status()
        notified = True
    except Exception as exc:
        notify_error = str(exc)

    return {
        "ok": True,
        "id": id,
        "status": "resolved",
        "summary": summary,
        "mobile_notified": notified,
        "notify_error": notify_error,
    }


@mcp.tool()
def capture_target_window() -> dict[str, Any]:
    """Trigger host-agent to capture a fresh high-res PNG of the currently active target window
    and return its absolute file path for AI visual verification after fixing a bug.
    """
    try:
        resp = httpx.post(f"{get_host_url()}/local/capture", timeout=5.0)
        resp.raise_for_status()
        data = resp.json()
        return {
            "ok": True,
            "image_path": data.get("path"),
            "width": data.get("width"),
            "height": data.get("height"),
            "hwnd": data.get("hwnd"),
            "window_title": data.get("window_title"),
        }
    except Exception as exc:
        return {
            "ok": False,
            "error": f"Failed to capture target window via host-agent: {exc}",
        }


def main() -> None:
    mcp.run()


if __name__ == "__main__":
    main()
