"""Log tailing and optional Chrome/Edge CDP diagnostics collectors."""

from __future__ import annotations

import os
from collections import deque
from pathlib import Path
from typing import Any

import httpx


def tail_log_file(log_path: str | Path | None, max_lines: int = 80) -> dict[str, Any]:
    """Read the last `max_lines` lines of a configured project log file."""
    if not log_path:
        return {"configured": False, "path": None, "lines": [], "note": "RTB_LOG_FILE not set"}

    p = Path(log_path).expanduser()
    if not p.exists() or not p.is_file():
        return {
            "configured": True,
            "path": str(p.resolve()),
            "lines": [],
            "note": f"Log file does not exist: {p}",
        }

    tail: deque[str] = deque(maxlen=max_lines)
    with p.open("r", encoding="utf-8", errors="replace") as fh:
        for line in fh:
            tail.append(line.rstrip("\r\n"))

    return {
        "configured": True,
        "path": str(p.resolve()),
        "line_count": len(tail),
        "lines": list(tail),
    }


def collect_cdp_diagnostics(cdp_url: str | None = None, timeout: float = 1.5) -> dict[str, Any]:
    """Optionally inspect Edge/Chrome `--remote-debugging-port` targets (non-blocking)."""
    url = (cdp_url or os.environ.get("RTB_CDP_URL", "")).strip().rstrip("/")
    if not url:
        return {"enabled": False, "targets": []}

    try:
        resp = httpx.get(f"{url}/json/list", timeout=timeout)
        resp.raise_for_status()
        raw_targets = resp.json()
        pages = [
            {
                "id": t.get("id"),
                "title": t.get("title"),
                "url": t.get("url"),
                "type": t.get("type"),
            }
            for t in raw_targets
            if isinstance(t, dict) and t.get("type") == "page"
        ]
        return {
            "enabled": True,
            "cdp_url": url,
            "targets": pages,
        }
    except Exception as exc:
        return {
            "enabled": True,
            "cdp_url": url,
            "targets": [],
            "error": str(exc),
        }
