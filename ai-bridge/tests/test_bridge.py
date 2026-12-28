from __future__ import annotations

import json
import sys
from pathlib import Path
from unittest.mock import MagicMock, patch

# Allow importing server & collectors directly
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import collectors  # noqa: E402
import server  # noqa: E402


def _make_feedback_pkg(root: Path, fid: str, note: str, status: str = "open") -> Path:
    pkg = root / fid
    pkg.mkdir(parents=True, exist_ok=True)
    (pkg / "raw.png").write_bytes(b"\x89PNG\r\n\x1a\n")
    (pkg / "annotated.png").write_bytes(b"\x89PNG\r\n\x1a\n")
    report = {
        "id": fid,
        "created_at": "2026-12-27T23:45:00+08:00",
        "status": status,
        "note": note,
        "hwnd": 1001,
        "window_title": "Demo App",
        "width": 1280,
        "height": 720,
        "annotations": [{"type": "rect", "u": 0.1, "v": 0.2, "w": 0.3, "h": 0.2}],
        "recent_actions": [{"action": "mouse_click", "detail": {"u": 0.5, "v": 0.5}}],
    }
    (pkg / "report.json").write_text(json.dumps(report, ensure_ascii=False), encoding="utf-8")
    return pkg


def test_tail_log_file_reads_last_80_lines(tmp_path: Path):
    log_file = tmp_path / "dev.log"
    log_file.write_text("\n".join(f"line-{i}" for i in range(120)), encoding="utf-8")

    result = collectors.tail_log_file(log_file, max_lines=80)
    assert result["configured"] is True
    assert result["line_count"] == 80
    assert result["lines"][0] == "line-40"
    assert result["lines"][-1] == "line-119"


def test_get_latest_and_list_and_resolve(tmp_path: Path, monkeypatch):
    _make_feedback_pkg(tmp_path, "20261227_100000_aaaa", "older open bug", status="open")
    _make_feedback_pkg(tmp_path, "20261227_100500_bbbb", "newest open bug", status="open")
    _make_feedback_pkg(tmp_path, "20261227_101000_cccc", "already fixed", status="resolved")

    log_file = tmp_path / "app.log"
    log_file.write_text("INFO started\nERROR failed to save\n", encoding="utf-8")

    monkeypatch.setenv("RTB_FEEDBACK_DIR", str(tmp_path))
    monkeypatch.setenv("RTB_LOG_FILE", str(log_file))

    latest = server.get_latest_mobile_feedback()
    assert latest["found"] is True
    assert latest["id"] == "20261227_100500_bbbb"
    assert latest["note"] == "newest open bug"
    assert latest["annotated_image_path"].endswith("annotated.png")
    assert latest["log_tail"]["lines"][-1] == "ERROR failed to save"
    assert (tmp_path / "20261227_100500_bbbb" / "context.txt").exists()

    listed = server.list_mobile_feedback(limit=2)
    assert len(listed) == 2
    assert listed[0]["id"] == "20261227_101000_cccc"

    mock_resp = MagicMock()
    mock_resp.raise_for_status.return_value = None
    with patch("server.httpx.post", return_value=mock_resp) as mock_post:
        res = server.mark_feedback_resolved("20261227_100500_bbbb", "Fixed save handler")
        assert res["ok"] is True
        assert res["mobile_notified"] is True
        mock_post.assert_called_once()

    # After resolving bbbb, latest unresolved should now be aaaa
    next_latest = server.get_latest_mobile_feedback()
    assert next_latest["id"] == "20261227_100000_aaaa"


def test_capture_target_window_calls_local_ipc(monkeypatch):
    mock_resp = MagicMock()
    mock_resp.raise_for_status.return_value = None
    mock_resp.json.return_value = {
        "path": "/tmp/remote-test/.remote-test/captures/capture_1.png",
        "width": 1280,
        "height": 720,
        "hwnd": 42,
        "window_title": "Demo App",
    }
    with patch("server.httpx.post", return_value=mock_resp):
        res = server.capture_target_window()
        assert res["ok"] is True
        assert res["width"] == 1280
        assert res["image_path"].endswith("capture_1.png")
