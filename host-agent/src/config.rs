use clap::Parser;
use rand::distributions::Alphanumeric;
use rand::Rng;
use std::path::PathBuf;

#[derive(Parser, Debug, Clone)]
#[command(name = "host-agent", about = "RemoteTest Bridge Windows Host Agent")]
pub struct CliArgs {
    /// Local HTTP bind address (fronted by `tailscale serve --bg http://127.0.0.1:8765`)
    #[arg(long, default_value = "127.0.0.1:8765", env = "RTB_BIND")]
    pub bind: String,

    /// Path to mobile-web static files directory
    #[arg(long, default_value = "../mobile-web", env = "RTB_WEB_DIR")]
    pub web_dir: PathBuf,

    /// Base directory for saving feedback packages (.remote-test/feedback)
    #[arg(long, default_value = "../.remote-test/feedback", env = "RTB_FEEDBACK_DIR")]
    pub feedback_dir: PathBuf,

    /// Optional public HTTPS base URL (e.g. https://my-pc.tailnet.ts.net) for QR code
    #[arg(long, env = "RTB_PUBLIC_URL")]
    pub public_url: Option<String>,

    /// Optional fixed session token (if omitted, a high-entropy 32-char random token is generated)
    #[arg(long, env = "RTB_TOKEN")]
    pub token: Option<String>,

    /// Max long-edge resolution for H.264 streaming (guaranteed even; default 960 for smooth mobile/4G)
    #[arg(long, default_value_t = 960, env = "RTB_MAX_EDGE")]
    pub max_edge: u32,

    /// Target capture/encode FPS
    #[arg(long, default_value_t = 12, env = "RTB_FPS")]
    pub fps: u32,

    /// Target H.264 bitrate in bps (default 700 kbps for smooth mobile/DERP; switchable live in UI)
    #[arg(long, default_value_t = 700_000, env = "RTB_BITRATE")]
    pub bitrate: u32,

    /// Allow Windows to auto-sleep/auto-lock normally (by default host-agent keeps the PC awake)
    #[arg(long, default_value_t = false, env = "RTB_ALLOW_SLEEP")]
    pub allow_sleep: bool,
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub bind: String,
    pub web_dir: PathBuf,
    pub feedback_dir: PathBuf,
    pub public_url: Option<String>,
    pub token: String,
    pub max_edge: u32,
    pub fps: u32,
    pub bitrate: u32,
    pub allow_sleep: bool,
}

impl AppConfig {
    pub fn from_cli(args: CliArgs) -> Self {
        let token = args
            .token
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(generate_session_token);

        Self {
            bind: args.bind,
            web_dir: resolve_existing_or_default(args.web_dir, "mobile-web"),
            feedback_dir: args.feedback_dir,
            public_url: args.public_url,
            token,
            max_edge: args.max_edge.max(320),
            fps: args.fps.clamp(5, 60),
            bitrate: args.bitrate.clamp(200_000, 16_000_000),
            allow_sleep: args.allow_sleep,
        }
    }

    pub fn pairing_url(&self) -> String {
        let base = match &self.public_url {
            Some(url) => url.trim_end_matches('/').to_string(),
            None => format!("http://{}", self.bind),
        };
        format!("{}/?token={}", base, self.token)
    }
}

pub fn generate_session_token() -> String {
    rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(32)
        .map(char::from)
        .collect()
}

fn resolve_existing_or_default(preferred: PathBuf, fallback_rel: &str) -> PathBuf {
    if preferred.exists() {
        return preferred;
    }
    let alt = PathBuf::from(fallback_rel);
    if alt.exists() {
        return alt;
    }
    preferred
}
