use crate::event::Event;

/// 客户区几何：录制时的物理像素尺寸与 DPI。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ClientGeom {
    pub width_px: u32,
    pub height_px: u32,
    pub dpi: u32,
}

impl Default for ClientGeom {
    fn default() -> Self {
        Self {
            width_px: 800,
            height_px: 600,
            dpi: 96,
        }
    }
}

/// 录制时的虚拟桌面边界。副屏在左侧时 `x` 或 `y` 可能为负。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DesktopGeom {
    pub x: i32,
    pub y: i32,
    pub width_px: u32,
    pub height_px: u32,
}

impl Default for DesktopGeom {
    fn default() -> Self {
        Self {
            x: 0,
            y: 0,
            width_px: 1920,
            height_px: 1080,
        }
    }
}

/// 屏幕物理像素点。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenPoint {
    pub x: i32,
    pub y: i32,
}

/// 一份录制文档。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MacroDoc {
    pub version: u32,
    pub name: String,
    pub duration_us: u64,
    pub client: ClientGeom,
    pub desktop: DesktopGeom,
    pub events: Vec<Event>,
}

impl MacroDoc {
    pub fn empty() -> Self {
        Self {
            version: crate::FORMAT_VERSION,
            name: String::new(),
            duration_us: 0,
            client: ClientGeom::default(),
            desktop: DesktopGeom::default(),
            events: Vec::new(),
        }
    }

    pub fn event_count(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// 供界面显示的摘要：事件数 + 原始时长。
    pub fn summary_text(&self) -> String {
        format!(
            "{} 个事件 · 原始时长 {:.3} 秒 · 客户区 {}×{} @ {} DPI",
            self.events.len(),
            self.duration_us as f64 / 1_000_000.0,
            self.client.width_px,
            self.client.height_px,
            self.client.dpi
        )
    }

    /// 客户区坐标 → 屏幕绝对坐标。
    pub fn screen_point(&self, origin: ScreenPoint, x: i32, y: i32) -> ScreenPoint {
        ScreenPoint {
            x: origin.x.saturating_add(x),
            y: origin.y.saturating_add(y),
        }
    }
}

impl Default for MacroDoc {
    fn default() -> Self {
        Self::empty()
    }
}
