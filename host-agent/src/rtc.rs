use crate::capture::CaptureManager;
use crate::protocol::{AnswerResponse, ClientMessage, HostMessage, OfferRequest};
use crate::window::{enumerate_windows, get_window_extended_bounds, get_window_title};
use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::broadcast;
use webrtc::api::interceptor_registry::register_default_interceptors;
use webrtc::api::media_engine::{MediaEngine, MIME_TYPE_H264};
use webrtc::api::setting_engine::SettingEngine;
use webrtc::api::APIBuilder;
use webrtc::data_channel::data_channel_message::DataChannelMessage;
use webrtc::data_channel::data_channel_state::RTCDataChannelState;
use webrtc::data_channel::RTCDataChannel;
use webrtc::ice::mdns::MulticastDnsMode;
use webrtc::ice::network_type::NetworkType;
use webrtc::ice_transport::ice_connection_state::RTCIceConnectionState;
use webrtc::interceptor::registry::Registry;
use webrtc::media::Sample;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;
use webrtc::peer_connection::RTCPeerConnection;
use webrtc::rtcp::payload_feedbacks::full_intra_request::FullIntraRequest;
use webrtc::rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication;
use webrtc::rtp_transceiver::rtp_codec::{
    RTCRtpCodecCapability, RTCRtpCodecParameters, RTPCodecType,
};
use webrtc::track::track_local::track_local_static_sample::TrackLocalStaticSample;
use webrtc::track::track_local::TrackLocal;

pub type CommandHandler = Arc<dyn Fn(ClientMessage, Arc<RTCDataChannel>) + Send + Sync>;

pub struct RtcManager {
    capture: Arc<CaptureManager>,
    notice_tx: broadcast::Sender<String>,
    command_handler: Mutex<Option<CommandHandler>>,
    peers: Mutex<HashMap<u64, Arc<RTCPeerConnection>>>,
    next_peer_id: AtomicU64,
}

impl RtcManager {
    pub fn new(capture: Arc<CaptureManager>) -> Arc<Self> {
        let (notice_tx, _) = broadcast::channel(32);
        Arc::new(Self {
            capture,
            notice_tx,
            command_handler: Mutex::new(None),
            peers: Mutex::new(HashMap::new()),
            next_peer_id: AtomicU64::new(1),
        })
    }

    pub fn set_command_handler(&self, handler: CommandHandler) {
        *self.command_handler.lock() = Some(handler);
    }

    pub fn broadcast_host_message(&self, msg: &HostMessage) {
        if let Ok(json) = serde_json::to_string(msg) {
            let _ = self.notice_tx.send(json);
        }
    }

    /// Handles a Non-Trickle ICE SDP offer and returns an SDP answer with gathered Host candidates.
    /// When `via_tailscale` is true (proxied by `tailscale serve`), ICE is locked strictly to
    /// Tailscale CGNAT IPv4 (`100.64.0.0/10`) to prevent LAN/IPv6 vs Tailscale split-brain.
    pub async fn handle_offer(
        self: &Arc<Self>,
        offer: OfferRequest,
        via_tailscale: bool,
    ) -> Result<AnswerResponse> {
        let mut media_engine = MediaEngine::default();
        media_engine.register_codec(
            RTCRtpCodecParameters {
                capability: RTCRtpCodecCapability {
                    mime_type: MIME_TYPE_H264.to_owned(),
                    clock_rate: 90000,
                    channels: 0,
                    sdp_fmtp_line:
                        "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f"
                            .to_owned(),
                    rtcp_feedback: vec![],
                },
                payload_type: 102,
                ..Default::default()
            },
            RTPCodecType::Video,
        )?;

        let mut registry = Registry::new();
        registry = register_default_interceptors(registry, &mut media_engine)?;

        let mut setting_engine = SettingEngine::default();
        // Disable mDNS listener spam (0.0.0.0:5353)
        setting_engine.set_ice_multicast_dns_mode(MulticastDnsMode::Disabled);
        // Use IPv4 UDP only (avoids webrtc-ice 0.12 Windows IPv6 endianness bug)
        setting_engine.set_network_types(vec![NetworkType::Udp4]);
        setting_engine.set_ice_timeouts(
            Some(std::time::Duration::from_secs(60)),
            Some(std::time::Duration::from_secs(120)),
            Some(std::time::Duration::from_secs(2)),
        );
        if via_tailscale {
            // Strictly bind Tailscale CGNAT (100.64.0.0/10) so LAN/WLAN/Clash never split-brain ICE
            setting_engine.set_ip_filter(Box::new(|ip: IpAddr| match ip {
                IpAddr::V4(v4) => is_tailscale_ipv4(v4),
                IpAddr::V6(_) => false,
            }));
        } else {
            setting_engine.set_include_loopback_candidate(true);
            setting_engine.set_interface_filter(Box::new(|name: &str| {
                let lower = name.to_ascii_lowercase();
                !(lower.contains("clash")
                    || lower.contains("virtualbox")
                    || lower.contains("wsl")
                    || lower.contains("vethernet")
                    || lower.contains("vmware"))
            }));
            setting_engine.set_ip_filter(Box::new(|ip: IpAddr| match ip {
                IpAddr::V4(v4) => !v4.is_link_local() && !v4.is_unspecified(),
                IpAddr::V6(_) => false,
            }));
        }

        let api = APIBuilder::new()
            .with_media_engine(media_engine)
            .with_interceptor_registry(registry)
            .with_setting_engine(setting_engine)
            .build();

        // Zero-VPS Tailscale mesh: no external STUN/TURN needed; Host candidates include 100.x.y.z
        let config = RTCConfiguration {
            ice_servers: vec![],
            ..Default::default()
        };

        let peer_connection = Arc::new(api.new_peer_connection(config).await?);

        // Attach H.264 video track
        let video_track = Arc::new(TrackLocalStaticSample::new(
            RTCRtpCodecCapability {
                mime_type: MIME_TYPE_H264.to_owned(),
                clock_rate: 90000,
                sdp_fmtp_line:
                    "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f"
                        .to_owned(),
                ..Default::default()
            },
            "video".to_owned(),
            "remote-test-bridge".to_owned(),
        ));

        let rtp_sender = peer_connection
            .add_track(Arc::clone(&video_track) as Arc<dyn TrackLocal + Send + Sync>)
            .await?;

        // Read RTCP packets (PLI / FIR) and force OpenH264 IDR keyframe
        let capture_for_rtcp = self.capture.clone();
        tokio::spawn(async move {
            loop {
                match rtp_sender.read_rtcp().await {
                    Ok((packets, _)) => {
                        for pkt in packets {
                            if pkt.as_any().downcast_ref::<PictureLossIndication>().is_some()
                                || pkt.as_any().downcast_ref::<FullIntraRequest>().is_some()
                            {
                                tracing::debug!("Received RTCP PLI/FIR -> requesting IDR keyframe");
                                capture_for_rtcp.request_keyframe();
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
        });

        // Forward encoded H.264 frames to this peer's video track
        let mut frame_rx = self.capture.subscribe();
        let pc_for_video = Arc::downgrade(&peer_connection);
        tokio::spawn(async move {
            loop {
                match frame_rx.recv().await {
                    Ok(frame) => {
                        if pc_for_video.upgrade().is_none() {
                            break;
                        }
                        let sample = Sample {
                            data: frame.data,
                            duration: frame.duration,
                            ..Default::default()
                        };
                        if let Err(err) = video_track.write_sample(&sample).await {
                            tracing::debug!("video_track write_sample ended: {err}");
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::debug!("WebRTC viewer lagged by {n} frames");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        // Handle incoming DataChannel ("control") created by mobile client
        let this = Arc::clone(self);
        peer_connection.on_data_channel(Box::new(move |dc: Arc<RTCDataChannel>| {
            let label = dc.label().to_string();
            tracing::info!(
                "DataChannel received from client: label={label}, state={:?}",
                dc.ready_state()
            );
            let this_inner = Arc::clone(&this);

            // Register on_message FIRST so early client messages are never missed
            let dc_for_msg = Arc::clone(&dc);
            let this_msg = Arc::clone(&this_inner);
            dc.on_message(Box::new(move |msg: DataChannelMessage| {
                let dc_reply = Arc::clone(&dc_for_msg);
                let this_handle = Arc::clone(&this_msg);
                Box::pin(async move {
                    let Ok(text) = std::str::from_utf8(&msg.data) else {
                        return;
                    };
                    match serde_json::from_str::<ClientMessage>(text) {
                        Ok(ClientMessage::Ping) => {
                            if let Ok(s) = serde_json::to_string(&HostMessage::Pong) {
                                let _ = dc_reply.send_text(s).await;
                            }
                        }
                        Ok(cmd) => {
                            tracing::info!("DataChannel cmd: {cmd:?}");
                            let handler = this_handle.command_handler.lock().clone();
                            if let Some(h) = handler {
                                h(cmd, dc_reply);
                            } else {
                                this_handle.handle_default_command(cmd, dc_reply);
                            }
                        }
                        Err(err) => {
                            tracing::warn!("Invalid DataChannel JSON: {err} | raw={text}");
                            let err_msg = HostMessage::Error {
                                message: format!("Invalid command JSON: {err}"),
                            };
                            if let Ok(s) = serde_json::to_string(&err_msg) {
                                let _ = dc_reply.send_text(s).await;
                            }
                        }
                    }
                })
            }));

            let started = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let start_dc_session = {
                let started = Arc::clone(&started);
                let dc_send = Arc::clone(&dc);
                let capture_for_open = this_inner.capture.clone();
                let notice_tx = this_inner.notice_tx.clone();
                move || {
                    if started.swap(true, Ordering::AcqRel) {
                        return;
                    }
                    tracing::info!("DataChannel '{label}' ready");
                    capture_for_open.request_keyframe();
                    let dc_send = Arc::clone(&dc_send);
                    let mut notice_rx = notice_tx.subscribe();
                    tokio::spawn(async move {
                        // Send tiny handshake (< 32 bytes) to avoid >1280B Tailscale MTU blackhole on SCTP;
                        // full window list is fetched reliably via HTTPS GET /api/windows.
                        if let Ok(text) = serde_json::to_string(&HostMessage::Pong) {
                            let _ = dc_send.send_text(text).await;
                        }

                        loop {
                            match notice_rx.recv().await {
                                Ok(text) => {
                                    if dc_send.send_text(text).await.is_err() {
                                        break;
                                    }
                                }
                                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                                Err(broadcast::error::RecvError::Closed) => break,
                            }
                        }
                    });
                }
            };

            if dc.ready_state() == RTCDataChannelState::Open {
                start_dc_session();
            } else {
                let start_cb = start_dc_session;
                dc.on_open(Box::new(move || {
                    start_cb();
                    Box::pin(async {})
                }));
            }

            Box::pin(async {})
        }));

        // Keep PeerConnection strongly referenced in RtcManager until Failed/Closed
        let peer_id = self.next_peer_id.fetch_add(1, Ordering::Relaxed);
        self.peers.lock().insert(peer_id, Arc::clone(&peer_connection));

        // ICE connection state logging, cleanup & keyframe trigger on connected
        let capture_for_ice = self.capture.clone();
        let this_for_ice = Arc::clone(self);
        let pc_for_ice_log = Arc::downgrade(&peer_connection);
        peer_connection.on_ice_connection_state_change(Box::new(
            move |state: RTCIceConnectionState| {
                tracing::info!("Peer #{peer_id} ICE Connection State changed: {state}");
                if state == RTCIceConnectionState::Connected {
                    capture_for_ice.request_keyframe();
                    if let Some(pc) = pc_for_ice_log.upgrade() {
                        tokio::spawn(async move {
                            if let Some(pair) = pc
                                .sctp()
                                .transport()
                                .ice_transport()
                                .get_selected_candidate_pair()
                                .await
                            {
                                tracing::info!("Peer #{peer_id} selected ICE pair: {pair}");
                            }
                        });
                    }
                }
                if matches!(
                    state,
                    RTCIceConnectionState::Failed | RTCIceConnectionState::Closed
                ) {
                    if let Some(pc) = this_for_ice.peers.lock().remove(&peer_id) {
                        tokio::spawn(async move {
                            let _ = pc.close().await;
                        });
                    }
                }
                Box::pin(async {})
            },
        ));

        let offer_sdp = if via_tailscale {
            tracing::info!("Offer arrived via Tailscale Serve -> locking ICE to 100.64.0.0/10");
            filter_sdp_for_tailscale(&offer.sdp)
        } else {
            offer.sdp
        };
        let remote_desc = RTCSessionDescription::offer(offer_sdp)?;
        peer_connection.set_remote_description(remote_desc).await?;

        let answer = peer_connection.create_answer(None).await?;
        let mut gather_complete = peer_connection.gathering_complete_promise().await;
        peer_connection.set_local_description(answer).await?;

        // Wait for Non-Trickle ICE gathering to complete (with safety timeout)
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            gather_complete.recv(),
        )
        .await;

        let local_desc = peer_connection
            .local_description()
            .await
            .ok_or_else(|| anyhow!("Missing local SDP after ICE gathering"))?;

        // Request an IDR keyframe right after signaling completes
        self.capture.request_keyframe();

        Ok(AnswerResponse {
            sdp: local_desc.sdp,
            sdp_type: "answer".to_string(),
        })
    }

    fn handle_default_command(&self, cmd: ClientMessage, dc: Arc<RTCDataChannel>) {
        match cmd {
            ClientMessage::ListWindows => {
                let windows = enumerate_windows();
                let active_hwnd = self.capture.active_hwnd();
                let resp = HostMessage::WindowList {
                    windows,
                    active_hwnd,
                };
                send_dc_message(dc, &resp);
            }
            ClientMessage::SelectWindow { hwnd } => match self.capture.select_window(hwnd) {
                Ok(()) => {
                    let rect = get_window_extended_bounds(hwnd).ok();
                    let (w, h) = rect
                        .map(|r| (r.right - r.left, r.bottom - r.top))
                        .unwrap_or((0, 0));
                    let resp = HostMessage::ActiveWindowChanged {
                        hwnd,
                        title: get_window_title(hwnd),
                        width: w,
                        height: h,
                    };
                    send_dc_message(dc, &resp);
                }
                Err(err) => {
                    send_dc_message(
                        dc,
                        &HostMessage::Error {
                            message: format!("Failed to select window {hwnd}: {err}"),
                        },
                    );
                }
            },
            ClientMessage::RequestKeyframe => {
                self.capture.request_keyframe();
            }
            _ => {
                tracing::debug!("Unhandled command in Phase 1 default handler");
            }
        }
    }
}

pub fn send_dc_message(dc: Arc<RTCDataChannel>, msg: &HostMessage) {
    if let Ok(json) = serde_json::to_string(msg) {
        tokio::spawn(async move {
            let _ = dc.send_text(json).await;
        });
    }
}

fn is_tailscale_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let octets = ip.octets();
    octets[0] == 100 && (octets[1] & 0xC0) == 64
}

/// Removes non-Tailscale remote host candidates (e.g. phone LAN 192.168.x.x or ULA IPv6 fd00:...)
/// when signaling arrived over Tailscale Serve, preventing dual-path ICE split-brain.
fn filter_sdp_for_tailscale(sdp: &str) -> String {
    let mut out = String::with_capacity(sdp.len());
    for line in sdp.split("\r\n") {
        if line.starts_with("a=candidate:") {
            let parts: Vec<&str> = line.split_whitespace().collect();
            // Standard ICE candidate format: a=candidate:<foundation> <comp> <proto> <prio> <ip> <port> ...
            if parts.len() >= 6 {
                if let Ok(ip) = parts[4].parse::<IpAddr>() {
                    let keep = matches!(ip, IpAddr::V4(v4) if is_tailscale_ipv4(v4));
                    if !keep {
                        continue;
                    }
                } else {
                    // Drop .local mDNS candidates when over Tailscale (prflx handles it cleanly)
                    continue;
                }
            }
        }
        out.push_str(line);
        out.push_str("\r\n");
    }
    out
}
