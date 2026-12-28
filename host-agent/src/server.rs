use crate::capture::CaptureManager;
use crate::config::AppConfig;
use crate::feedback::save_capture_snapshot;
use crate::protocol::{
    AnswerResponse, HostMessage, LocalCaptureResponse, LocalNotifyRequest, OfferRequest, WindowInfo,
};
use crate::rtc::RtcManager;
use crate::window::{enumerate_windows, get_window_title};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use std::sync::Arc;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::ServeDir;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub capture: Arc<CaptureManager>,
    pub rtc: Arc<RtcManager>,
}

#[derive(Deserialize)]
pub struct TokenQuery {
    pub token: Option<String>,
}

pub fn build_router(state: AppState) -> Router {
    let static_service = ServeDir::new(&state.config.web_dir).append_index_html_on_directories(true);

    Router::new()
        .route("/api/offer", post(api_offer))
        .route("/api/windows", get(api_windows))
        .route("/api/health", get(api_health))
        .route("/local/status", get(local_status))
        .route("/local/capture", post(local_capture))
        .route("/local/notify", post(local_notify))
        .fallback_service(static_service)
        .layer(middleware::from_fn(no_cache_middleware))
        .layer(
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods(Any)
                .allow_headers(Any),
        )
        .with_state(state)
}

fn check_token(state: &AppState, query: &TokenQuery) -> Result<(), (StatusCode, String)> {
    match query.token.as_deref() {
        Some(t) if t == state.config.token => Ok(()),
        _ => Err((
            StatusCode::UNAUTHORIZED,
            "Invalid or missing session token".to_string(),
        )),
    }
}

/// Rejects requests proxied through Tailscale Serve so `/local/*` IPC is strictly local-only.
fn ensure_direct_local(headers: &HeaderMap) -> Result<(), (StatusCode, String)> {
    if headers.contains_key("x-forwarded-for") || headers.contains_key("tailscale-user-login") {
        return Err((
            StatusCode::FORBIDDEN,
            "Local IPC endpoints cannot be accessed via proxy".to_string(),
        ));
    }
    Ok(())
}

async fn no_cache_middleware(req: axum::extract::Request, next: Next) -> Response {
    let mut resp = next.run(req).await;
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, must-revalidate"),
    );
    resp
}

async fn api_health() -> impl IntoResponse {
    Json(serde_json::json!({ "status": "ok" }))
}

async fn api_windows(
    State(state): State<AppState>,
    Query(query): Query<TokenQuery>,
) -> Result<Json<Vec<WindowInfo>>, (StatusCode, String)> {
    check_token(&state, &query)?;
    Ok(Json(enumerate_windows()))
}

async fn api_offer(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
    Json(offer): Json<OfferRequest>,
) -> Result<Json<AnswerResponse>, (StatusCode, String)> {
    check_token(&state, &query)?;
    let via_tailscale =
        headers.contains_key("tailscale-user-login") || headers.contains_key("x-forwarded-for");
    let answer = state
        .rtc
        .handle_offer(offer, via_tailscale)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("WebRTC error: {e}")))?;
    Ok(Json(answer))
}

async fn local_status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, (StatusCode, String)> {
    ensure_direct_local(&headers)?;
    let active_hwnd = state.capture.active_hwnd();
    let window_title = active_hwnd.map(get_window_title);
    Ok(Json(serde_json::json!({
        "status": "ok",
        "active_hwnd": active_hwnd,
        "window_title": window_title,
        "feedback_dir": state.config.feedback_dir.to_string_lossy(),
    })))
}

async fn local_capture(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<LocalCaptureResponse>, (StatusCode, String)> {
    ensure_direct_local(&headers)?;
    let raw = state.capture.latest_raw_frame().ok_or_else(|| {
        (
            StatusCode::CONFLICT,
            "No active captured frame yet. Select a target window first.".to_string(),
        )
    })?;

    let feedback_dir = state.config.feedback_dir.clone();
    let saved_path = tokio::task::spawn_blocking(move || save_capture_snapshot(&feedback_dir, &raw))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("Join error: {e}")))?
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("Save error: {e}")))?;

    let latest = state.capture.latest_raw_frame();
    let (w, h, hwnd, title) = latest
        .map(|f| (f.width, f.height, Some(f.hwnd), Some(f.window_title)))
        .unwrap_or((0, 0, state.capture.active_hwnd(), None));

    Ok(Json(LocalCaptureResponse {
        path: saved_path.to_string_lossy().to_string(),
        width: w,
        height: h,
        hwnd,
        window_title: title,
    }))
}

async fn local_notify(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<LocalNotifyRequest>,
) -> Result<impl IntoResponse, (StatusCode, String)> {
    ensure_direct_local(&headers)?;
    state.rtc.broadcast_host_message(&HostMessage::AiNotice {
        message: req.message,
    });
    Ok(Json(serde_json::json!({ "ok": true })))
}
