import { RtcClient } from './rtc.js';
import { GestureController } from './gesture.js';
import { BugAnnotator } from './annotate.js';

const params = new URLSearchParams(window.location.search);
let token = params.get('token') || localStorage.getItem('rtb_token') || '';
if (params.get('token')) {
  localStorage.setItem('rtb_token', token);
}

const videoEl = document.getElementById('remoteVideo');
const stageEl = document.getElementById('stage');
const transformEl = document.getElementById('videoTransform');
const emptyHint = document.getElementById('emptyHint');
const statusDot = document.getElementById('statusDot');
const statusText = document.getElementById('statusText');
const netStatsEl = document.getElementById('netStats');
const qualityBtn = document.getElementById('qualityBtn');
const zoomBtn = document.getElementById('zoomBtn');
const toastContainer = document.getElementById('toastContainer');

const windowListEl = document.getElementById('windowList');
const windowSheet = document.getElementById('windowSheet');
const inputSheet = document.getElementById('inputSheet');
const textInputEl = document.getElementById('textInput');
const screenshotSheet = document.getElementById('screenshotSheet');
const screenshotImg = document.getElementById('screenshotImg');

const QUALITY_PRESETS = [
  { key: 'smooth', label: '流畅', maxEdge: 960, fps: 12, bitrate: 700_000 },
  { key: 'balanced', label: '均衡', maxEdge: 1280, fps: 15, bitrate: 1_500_000 },
  { key: 'hd', label: '高清', maxEdge: 1920, fps: 20, bitrate: 3_500_000 },
];
let qualityIdx = Math.max(
  0,
  QUALITY_PRESETS.findIndex((p) => p.key === (localStorage.getItem('rtb_quality') || 'smooth'))
);
qualityBtn.textContent = QUALITY_PRESETS[qualityIdx].label;

const modeLeftBtn = document.getElementById('modeLeftBtn');
const modeRightBtn = document.getElementById('modeRightBtn');
const modeScrollBtn = document.getElementById('modeScrollBtn');

function showToast(message, variant = '') {
  const el = document.createElement('div');
  el.className = `toast ${variant}`;
  el.textContent = message;
  toastContainer.appendChild(el);
  setTimeout(() => el.remove(), variant === 'ai' ? 7000 : 3500);
}

let activeHwnd = null;

function renderWindowList(list, currentHwnd = activeHwnd) {
  if (!list || list.length === 0) {
    windowListEl.innerHTML = '<div class="window-empty">暂无可见的桌面窗口，请先在 Windows 打开目标应用后点刷新</div>';
    return;
  }
  windowListEl.innerHTML = list
    .map(
      (w) => `
        <button type="button" class="window-item ${w.hwnd === currentHwnd ? 'active' : ''}" data-hwnd="${w.hwnd}">
          <span class="window-item-title">${escapeHtml(w.title)}</span>
          <span class="window-item-meta">${w.width} × ${w.height}${w.hwnd === currentHwnd ? ' · 当前监控中' : ''}</span>
        </button>`
    )
    .join('');
  windowListEl.querySelectorAll('.window-item').forEach((btn) => {
    btn.onclick = () => {
      const hwnd = Number(btn.dataset.hwnd);
      if (rtc.selectWindow(hwnd)) {
        activeHwnd = hwnd;
        showToast('正在切换目标窗口...', '');
        windowSheet.classList.add('hidden');
      } else {
        showToast('控制通道未就绪，请点右上角重连', 'error');
      }
    };
  });
}

async function fetchWindowListHttp() {
  if (!token) return;
  try {
    const resp = await fetch(`/api/windows?token=${encodeURIComponent(token)}`, { cache: 'no-store' });
    if (!resp.ok) throw new Error(`HTTP ${resp.status}`);
    const list = await resp.json();
    renderWindowList(list, activeHwnd);
  } catch (err) {
    showToast(`获取窗口列表失败: ${err.message}`, 'error');
  }
}

const rtc = new RtcClient({
  videoEl,
  token,
  onStatus(state, text) {
    statusDot.className = `status-dot ${state}`;
    statusText.textContent = text;
    if (state === 'connected') {
      fetchWindowListHttp();
      const preset = QUALITY_PRESETS[qualityIdx];
      rtc.setQuality(preset.maxEdge, preset.fps, preset.bitrate);
    } else if (state !== 'connecting') {
      netStatsEl.classList.add('hidden');
    }
  },
  onStats({ rttMs, fps, kbps }) {
    const parts = [];
    if (typeof rttMs === 'number') parts.push(`${rttMs}ms`);
    if (typeof fps === 'number') parts.push(`${fps}fps`);
    if (typeof kbps === 'number' && kbps > 0) {
      parts.push(kbps >= 1000 ? `${(kbps / 1000).toFixed(1)}M` : `${kbps}k`);
    }
    if (parts.length > 0) {
      netStatsEl.textContent = parts.join('·');
      netStatsEl.classList.remove('hidden', 'warn', 'bad');
      if (typeof rttMs === 'number' && rttMs >= 200) {
        netStatsEl.classList.add('bad');
      } else if (typeof rttMs === 'number' && rttMs >= 90) {
        netStatsEl.classList.add('warn');
      }
    }
  },
  onMessage(msg) {
    switch (msg.type) {
      case 'window_list': {
        activeHwnd = msg.active_hwnd ?? activeHwnd;
        renderWindowList(msg.windows || [], activeHwnd);
        if (activeHwnd) {
          emptyHint.classList.add('hidden');
        }
        break;
      }
      case 'active_window_changed':
        activeHwnd = msg.hwnd;
        emptyHint.classList.add('hidden');
        statusText.textContent = msg.title || '已选择窗口';
        showToast(`已切换窗口：${msg.title}`, 'success');
        break;
      case 'quality_changed':
        showToast(
          `画质已切换：${QUALITY_PRESETS[qualityIdx].label} (${msg.max_edge}px · ${msg.fps}fps · ${(msg.bitrate / 1e6).toFixed(1)}M)`,
          'success'
        );
        break;
      case 'feedback_saved':
        showToast(`反馈已保存 (${msg.id})，可让 AI 读取修复`, 'success');
        break;
      case 'ai_notice':
        navigator.vibrate?.([40, 60, 40]);
        showToast(`🤖 ${msg.message}`, 'ai');
        break;
      case 'error':
        showToast(`⚠️ ${msg.message}`, 'error');
        break;
    }
  },
});

const gesture = new GestureController({
  stageEl,
  transformEl,
  videoEl,
  onClick: (u, v, button, isDouble) => rtc.mouseClick(u, v, button, isDouble),
  onScroll: (u, v, dx, dy) => rtc.mouseScroll(u, v, dx, dy),
  onZoomChange: (scale) => {
    zoomBtn.textContent = `${scale.toFixed(1)}x`;
  },
});

const annotator = new BugAnnotator({
  overlayEl: document.getElementById('annotateOverlay'),
  canvasEl: document.getElementById('annotateCanvas'),
  videoEl,
  noteEl: document.getElementById('bugNoteInput'),
  onSubmit: (note, annotations) => {
    if (rtc.submitFeedback(note, annotations)) {
      showToast('正在上传高清红框反馈...', '');
    } else {
      showToast('控制通道未连接，无法提交反馈', 'error');
    }
  },
});

function setControlMode(mode) {
  gesture.setMode(mode);
  modeLeftBtn.classList.toggle('active', mode === 'left');
  modeRightBtn.classList.toggle('active', mode === 'right');
  modeScrollBtn.classList.toggle('active', mode === 'scroll');
}

modeLeftBtn.onclick = () => setControlMode('left');
modeRightBtn.onclick = () => setControlMode('right');
modeScrollBtn.onclick = () => setControlMode('scroll');

qualityBtn.onclick = () => {
  qualityIdx = (qualityIdx + 1) % QUALITY_PRESETS.length;
  const preset = QUALITY_PRESETS[qualityIdx];
  qualityBtn.textContent = preset.label;
  localStorage.setItem('rtb_quality', preset.key);
  if (!rtc.setQuality(preset.maxEdge, preset.fps, preset.bitrate)) {
    showToast(`已预设为「${preset.label}」，连接后生效`, '');
  }
};

zoomBtn.onclick = () => gesture.resetZoom();

// Fullscreen toggle (hides Android Chrome address bar & system bars)
const fullscreenBtn = document.getElementById('fullscreenBtn');
function updateFullscreenLabel() {
  const isFs = !!(document.fullscreenElement || document.webkitFullscreenElement);
  fullscreenBtn.textContent = isFs ? '退出' : '全屏';
}
fullscreenBtn.onclick = async () => {
  try {
    const isFs = !!(document.fullscreenElement || document.webkitFullscreenElement);
    if (!isFs) {
      const el = document.documentElement;
      if (el.requestFullscreen) {
        await el.requestFullscreen({ navigationUI: 'hide' });
      } else if (el.webkitRequestFullscreen) {
        el.webkitRequestFullscreen();
      } else {
        showToast('当前浏览器不支持网页全屏，请用「添加到主屏幕」', 'error');
      }
    } else {
      if (document.exitFullscreen) {
        await document.exitFullscreen();
      } else if (document.webkitExitFullscreen) {
        document.webkitExitFullscreen();
      }
    }
  } catch (err) {
    showToast(`切换全屏失败: ${err.message}`, 'error');
  }
};
document.addEventListener('fullscreenchange', updateFullscreenLabel);
document.addEventListener('webkitfullscreenchange', updateFullscreenLabel);

document.getElementById('keyframeBtn').onclick = () => {
  rtc.requestKeyframe();
  showToast('已请求刷新关键帧', '');
};
document.getElementById('reconnectBtn').onclick = () => rtc.reconnect();

// Window selector sheet (fetched reliably via HTTPS /api/windows)
document.getElementById('windowBtn').onclick = () => {
  fetchWindowListHttp();
  windowSheet.classList.remove('hidden');
};
document.getElementById('closeWindowSheet').onclick = () => windowSheet.classList.add('hidden');
document.getElementById('refreshWindowsBtn').onclick = () => fetchWindowListHttp();

// Text & shortcuts sheet
document.getElementById('inputBtn').onclick = () => {
  inputSheet.classList.remove('hidden');
  setTimeout(() => textInputEl.focus(), 60);
};
document.getElementById('closeInputSheet').onclick = () => inputSheet.classList.add('hidden');
document.getElementById('sendTextBtn').onclick = () => {
  const val = textInputEl.value;
  if (!val) return;
  rtc.inputText(val);
  textInputEl.value = '';
  inputSheet.classList.add('hidden');
};

document.querySelectorAll('.shortcut-pill').forEach((btn) => {
  btn.onclick = () => {
    const keys = btn.dataset.keys.split(',');
    rtc.keyCombo(keys);
    showToast(`已发送快捷键: ${btn.textContent}`, '');
  };
});

// Bug annotation overlay
document.getElementById('bugBtn').onclick = () => {
  if (!annotator.open()) {
    showToast('当前尚无视频画面，请先选择窗口', 'error');
  }
};
document.getElementById('annotateCancelBtn').onclick = () => annotator.close();
document.getElementById('annotateUndoBtn').onclick = () => annotator.undo();
document.getElementById('annotateClearBtn').onclick = () => annotator.clear();
document.getElementById('annotateSubmitBtn').onclick = () => {
  if (!annotator.submit()) {
    showToast('请至少画一个红框或输入问题描述', 'error');
  }
};

// Quick screenshot: instant 0ms capture from live decoded <video> frame,
// with optional server-side full-res original fetch ("拉取原画")
const screenshotTitleEl = document.getElementById('screenshotTitle');
const screenshotLoadingEl = document.getElementById('screenshotLoading');
const saveScreenshotBtn = document.getElementById('saveScreenshotBtn');
const shareScreenshotBtn = document.getElementById('shareScreenshotBtn');
const hdScreenshotBtn = document.getElementById('hdScreenshotBtn');
let lastScreenshotBlob = null;
let lastScreenshotUrl = null;
let lastScreenshotName = 'screenshot.jpg';

function showScreenshotBlob(blob, ext, labelPrefix) {
  if (lastScreenshotUrl) URL.revokeObjectURL(lastScreenshotUrl);
  lastScreenshotBlob = blob;
  lastScreenshotUrl = URL.createObjectURL(blob);
  const ts = new Date().toISOString().replace(/[-:T]/g, '').slice(0, 14);
  lastScreenshotName = `remotetest_${ts}.${ext}`;
  screenshotImg.onload = () => {
    const kb = Math.max(1, Math.round(blob.size / 1024));
    screenshotTitleEl.textContent = `${labelPrefix} (${screenshotImg.naturalWidth}×${screenshotImg.naturalHeight} · ${kb} KB)`;
    screenshotLoadingEl.style.display = 'none';
    screenshotImg.style.display = 'block';
    saveScreenshotBtn.disabled = false;
    shareScreenshotBtn.disabled = false;
  };
  screenshotImg.src = lastScreenshotUrl;
}

async function fetchServerOriginalScreenshot() {
  if (!token) {
    showToast('缺少访问 Token', 'error');
    return;
  }
  screenshotTitleEl.textContent = '正在拉取电脑原画...';
  screenshotLoadingEl.textContent = '正在从电脑下载全分辨率原图，请稍候...';
  screenshotLoadingEl.style.display = 'block';
  screenshotImg.style.display = 'none';
  saveScreenshotBtn.disabled = true;
  shareScreenshotBtn.disabled = true;

  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 30000);
  try {
    const resp = await fetch(`/api/screenshot?token=${encodeURIComponent(token)}`, {
      cache: 'no-store',
      signal: controller.signal,
    });
    if (!resp.ok) {
      const errText = await resp.text();
      throw new Error(errText || `HTTP ${resp.status}`);
    }
    const contentType = resp.headers.get('content-type') || 'image/jpeg';
    const ext = contentType.includes('png') ? 'png' : 'jpg';
    const blob = await resp.blob();
    showScreenshotBlob(blob, ext, '电脑原画');
  } catch (err) {
    const msg = err.name === 'AbortError' ? '下载超时（30s），弱网建议直接点截图秒截' : err.message;
    screenshotTitleEl.textContent = '原画拉取失败';
    screenshotLoadingEl.textContent = `❌ ${msg}`;
    showToast(`截图失败: ${msg}`, 'error');
  } finally {
    clearTimeout(timer);
  }
}

document.getElementById('screenshotBtn').onclick = () => {
  screenshotSheet.classList.remove('hidden');
  const vw = videoEl.videoWidth;
  const vh = videoEl.videoHeight;
  if (vw > 0 && vh > 0) {
    // Instant local frame capture (< 50ms, zero network wait even on slow 4G/DERP)
    const canvas = document.createElement('canvas');
    canvas.width = vw;
    canvas.height = vh;
    canvas.getContext('2d').drawImage(videoEl, 0, 0, vw, vh);
    canvas.toBlob(
      (blob) => {
        if (blob) {
          showScreenshotBlob(blob, 'jpg', '实时截图');
        } else {
          fetchServerOriginalScreenshot();
        }
      },
      'image/jpeg',
      0.92
    );
  } else {
    fetchServerOriginalScreenshot();
  }
};

hdScreenshotBtn.onclick = () => fetchServerOriginalScreenshot();

document.getElementById('closeScreenshotSheet').onclick = () => {
  screenshotSheet.classList.add('hidden');
};

saveScreenshotBtn.onclick = () => {
  if (!lastScreenshotUrl) return;
  const a = document.createElement('a');
  a.href = lastScreenshotUrl;
  a.download = lastScreenshotName;
  document.body.appendChild(a);
  a.click();
  a.remove();
  showToast(`已保存 ${lastScreenshotName} 到手机「下载 / 相册」`, 'success');
};

shareScreenshotBtn.onclick = async () => {
  if (!lastScreenshotBlob) return;
  try {
    const mime = lastScreenshotBlob.type || 'image/jpeg';
    const file = new File([lastScreenshotBlob], lastScreenshotName, { type: mime });
    if (navigator.canShare && navigator.canShare({ files: [file] })) {
      await navigator.share({ files: [file], title: 'RemoteTest 电脑截图' });
    } else {
      showToast('当前浏览器不支持系统分享，请点左侧「保存到手机」', 'error');
    }
  } catch (err) {
    if (err.name !== 'AbortError') {
      showToast(`分享失败: ${err.message}`, 'error');
    }
  }
};

// Close sheets when tapping backdrop
[windowSheet, inputSheet, screenshotSheet].forEach((sheet) => {
  sheet.addEventListener('click', (e) => {
    if (e.target === sheet) sheet.classList.add('hidden');
  });
});

function escapeHtml(str) {
  return String(str)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

if (!token) {
  statusDot.className = 'status-dot error';
  statusText.textContent = '缺少 Token（请扫码）';
  showToast('缺少访问 Token，请扫描终端二维码或加上 ?token=...', 'error');
} else {
  rtc.connect();
}

window.addEventListener('error', (e) => {
  showToast(`页面脚本错误: ${e.message}`, 'error');
});
