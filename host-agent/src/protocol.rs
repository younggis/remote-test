use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub title: String,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfferRequest {
    pub sdp: String,
    #[serde(rename = "type")]
    pub sdp_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnswerResponse {
    pub sdp: String,
    #[serde(rename = "type")]
    pub sdp_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnnotationRect {
    #[serde(rename = "type", default = "default_rect_type")]
    pub kind: String,
    pub u: f64,
    pub v: f64,
    pub w: f64,
    pub h: f64,
}

fn default_rect_type() -> String {
    "rect".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    ListWindows,
    SelectWindow {
        hwnd: isize,
    },
    MouseClick {
        u: f64,
        v: f64,
        #[serde(default = "default_left_button")]
        button: String,
        #[serde(default)]
        double: bool,
    },
    MouseScroll {
        u: f64,
        v: f64,
        #[serde(default)]
        dx: i32,
        #[serde(default)]
        dy: i32,
    },
    InputText {
        text: String,
    },
    KeyCombo {
        keys: Vec<String>,
    },
    RequestKeyframe,
    SetQuality {
        max_edge: u32,
        fps: u32,
        bitrate: u32,
    },
    Ping,
    SubmitFeedback {
        note: String,
        #[serde(default)]
        annotations: Vec<AnnotationRect>,
    },
}

fn default_left_button() -> String {
    "left".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostMessage {
    WindowList {
        windows: Vec<WindowInfo>,
        active_hwnd: Option<isize>,
    },
    ActiveWindowChanged {
        hwnd: isize,
        title: String,
        width: i32,
        height: i32,
    },
    QualityChanged {
        max_edge: u32,
        fps: u32,
        bitrate: u32,
    },
    FeedbackSaved {
        id: String,
        annotated_path: String,
    },
    AiNotice {
        message: String,
    },
    Pong,
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalNotifyRequest {
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalCaptureResponse {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub hwnd: Option<isize>,
    pub window_title: Option<String>,
}
