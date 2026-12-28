const MAX_SCALE = 4.0;
const LONG_PRESS_MS = 450;
const MOVE_THRESHOLD_PX = 10;
const DOUBLE_TAP_MS = 280;

export class GestureController {
  constructor({ stageEl, transformEl, videoEl, onClick, onScroll, onZoomChange }) {
    this.stageEl = stageEl;
    this.transformEl = transformEl;
    this.videoEl = videoEl;
    this.onClick = onClick;
    this.onScroll = onScroll;
    this.onZoomChange = onZoomChange;

    this.scale = 1;
    this.tx = 0;
    this.ty = 0;

    this.mode = 'left'; // 'left' | 'right' | 'scroll'
    this.pointers = new Map();
    this.pinchStartDist = 0;
    this.pinchStartScale = 1;
    this.pinchStartMid = { x: 0, y: 0 };
    this.pinchStartTx = 0;
    this.pinchStartTy = 0;

    this.singleStart = null;
    this.singleLast = null;
    this.moved = false;
    this.longPressFired = false;
    this.longPressTimer = null;
    this.lastTapTime = 0;
    this.lastTapPos = { x: 0, y: 0 };

    this._bindEvents();
  }

  setMode(mode) {
    this.mode = mode;
  }

  resetZoom() {
    this.scale = 1;
    this.tx = 0;
    this.ty = 0;
    this._applyTransform();
  }

  /**
   * Maps viewport clientX/clientY to normalized video content coordinates (u, v) in [0, 1].
   * Uses video.getBoundingClientRect() (automatically reflects CSS scale/translate)
   * and accounts for object-fit: contain letterboxing.
   */
  clientToVideoUV(clientX, clientY) {
    const rect = this.videoEl.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return null;

    const vw = this.videoEl.videoWidth || rect.width;
    const vh = this.videoEl.videoHeight || rect.height;
    const elemRatio = rect.width / rect.height;
    const videoRatio = vw / vh;

    let contentLeft = rect.left;
    let contentTop = rect.top;
    let contentW = rect.width;
    let contentH = rect.height;

    if (videoRatio > elemRatio) {
      contentH = rect.width / videoRatio;
      contentTop = rect.top + (rect.height - contentH) / 2;
    } else if (videoRatio < elemRatio) {
      contentW = rect.height * videoRatio;
      contentLeft = rect.left + (rect.width - contentW) / 2;
    }

    const u = (clientX - contentLeft) / contentW;
    const v = (clientY - contentTop) / contentH;
    if (u < 0 || u > 1 || v < 0 || v > 1) return null;
    return { u, v };
  }

  _applyTransform() {
    const stageRect = this.stageEl.getBoundingClientRect();
    if (this.scale <= 1.001) {
      this.scale = 1;
      this.tx = 0;
      this.ty = 0;
    } else {
      const minTx = stageRect.width * (1 - this.scale);
      const minTy = stageRect.height * (1 - this.scale);
      this.tx = Math.min(0, Math.max(minTx, this.tx));
      this.ty = Math.min(0, Math.max(minTy, this.ty));
    }
    this.transformEl.style.transform = `translate3d(${this.tx}px, ${this.ty}px, 0) scale(${this.scale})`;
    this.onZoomChange?.(this.scale);
  }

  _spawnRipple(x, y, isRight = false) {
    const el = document.createElement('div');
    el.className = isRight ? 'tap-ripple right' : 'tap-ripple';
    el.style.left = `${x}px`;
    el.style.top = `${y}px`;
    document.body.appendChild(el);
    setTimeout(() => el.remove(), 380);
  }

  _bindEvents() {
    const stage = this.stageEl;

    // Prevent Android Chrome's native context menu during 450ms long-press
    stage.addEventListener('contextmenu', (e) => e.preventDefault());

    stage.addEventListener('pointerdown', (e) => {
      stage.setPointerCapture(e.pointerId);
      this.pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });

      if (this.pointers.size === 1) {
        this.singleStart = { x: e.clientX, y: e.clientY };
        this.singleLast = { x: e.clientX, y: e.clientY };
        this.moved = false;
        this.longPressFired = false;

        clearTimeout(this.longPressTimer);
        if (this.mode !== 'scroll') {
          this.longPressTimer = setTimeout(() => {
            if (!this.moved && this.pointers.size === 1) {
              this.longPressFired = true;
              const uv = this.clientToVideoUV(e.clientX, e.clientY);
              if (uv) {
                navigator.vibrate?.(25);
                this._spawnRipple(e.clientX, e.clientY, true);
                this.onClick(uv.u, uv.v, 'right', false);
              }
            }
          }, LONG_PRESS_MS);
        }
      } else if (this.pointers.size === 2) {
        clearTimeout(this.longPressTimer);
        this.moved = true;
        const [p1, p2] = Array.from(this.pointers.values());
        this.pinchStartDist = Math.hypot(p2.x - p1.x, p2.y - p1.y) || 1;
        this.pinchStartScale = this.scale;
        this.pinchStartMid = { x: (p1.x + p2.x) / 2, y: (p1.y + p2.y) / 2 };
        this.pinchStartTx = this.tx;
        this.pinchStartTy = this.ty;
      }
    });

    stage.addEventListener('pointermove', (e) => {
      if (!this.pointers.has(e.pointerId)) return;
      this.pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });

      if (this.pointers.size === 2) {
        const [p1, p2] = Array.from(this.pointers.values());
        const dist = Math.hypot(p2.x - p1.x, p2.y - p1.y);
        const mid = { x: (p1.x + p2.x) / 2, y: (p1.y + p2.y) / 2 };
        const nextScale = Math.min(MAX_SCALE, Math.max(1, this.pinchStartScale * (dist / this.pinchStartDist)));
        const ratio = nextScale / this.pinchStartScale;
        this.scale = nextScale;
        this.tx = mid.x - (this.pinchStartMid.x - this.pinchStartTx) * ratio;
        this.ty = mid.y - (this.pinchStartMid.y - this.pinchStartTy) * ratio;
        this._applyTransform();
        return;
      }

      if (this.pointers.size === 1 && this.singleStart && this.singleLast) {
        const dxTotal = e.clientX - this.singleStart.x;
        const dyTotal = e.clientY - this.singleStart.y;
        const dx = e.clientX - this.singleLast.x;
        const dy = e.clientY - this.singleLast.y;
        this.singleLast = { x: e.clientX, y: e.clientY };

        if (Math.hypot(dxTotal, dyTotal) > MOVE_THRESHOLD_PX) {
          this.moved = true;
          clearTimeout(this.longPressTimer);
        }

        if (this.mode === 'scroll' && this.moved) {
          const uv = this.clientToVideoUV(e.clientX, e.clientY);
          if (uv && (Math.abs(dy) >= 2 || Math.abs(dx) >= 2)) {
            this.onScroll(uv.u, uv.v, dx * 3, dy * 4);
          }
        } else if (this.scale > 1.01 && this.moved) {
          this.tx += dx;
          this.ty += dy;
          this._applyTransform();
        }
      }
    });

    const endPointer = (e) => {
      clearTimeout(this.longPressTimer);
      const wasSingle = this.pointers.size === 1;
      this.pointers.delete(e.pointerId);

      if (wasSingle && !this.moved && !this.longPressFired && this.mode !== 'scroll') {
        const uv = this.clientToVideoUV(e.clientX, e.clientY);
        if (uv) {
          const now = Date.now();
          const isDouble =
            this.mode === 'left' &&
            now - this.lastTapTime < DOUBLE_TAP_MS &&
            Math.hypot(e.clientX - this.lastTapPos.x, e.clientY - this.lastTapPos.y) < 32;
          this.lastTapTime = isDouble ? 0 : now;
          this.lastTapPos = { x: e.clientX, y: e.clientY };

          const button = this.mode === 'right' ? 'right' : 'left';
          this._spawnRipple(e.clientX, e.clientY, button === 'right');
          this.onClick(uv.u, uv.v, button, isDouble);
        }
      }

      if (this.pointers.size === 0) {
        this.singleStart = null;
        this.singleLast = null;
      }
    };

    stage.addEventListener('pointerup', endPointer);
    stage.addEventListener('pointercancel', endPointer);

    // Desktop mouse wheel support for local testing
    stage.addEventListener(
      'wheel',
      (e) => {
        e.preventDefault();
        const uv = this.clientToVideoUV(e.clientX, e.clientY);
        if (uv) {
          const dy = e.deltaY > 0 ? -120 : 120;
          this.onScroll(uv.u, uv.v, 0, dy);
        }
      },
      { passive: false }
    );
  }
}
