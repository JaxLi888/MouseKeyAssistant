use serde::{Deserialize, Serialize};
use std::fmt;

/// 鼠标按键。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

impl MouseButton {
    pub const ALL: [MouseButton; 3] = [MouseButton::Left, MouseButton::Middle, MouseButton::Right];

    pub const fn key(self) -> &'static str {
        match self {
            MouseButton::Left => "left",
            MouseButton::Middle => "middle",
            MouseButton::Right => "right",
        }
    }

    pub const fn chinese(self) -> &'static str {
        match self {
            MouseButton::Left => "左键",
            MouseButton::Middle => "中键",
            MouseButton::Right => "右键",
        }
    }
}

impl fmt::Display for MouseButton {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key())
    }
}

/// 滚轮轴向。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WheelAxis {
    Vertical,
    Horizontal,
}

impl WheelAxis {
    pub const fn chinese(self) -> &'static str {
        match self {
            WheelAxis::Vertical => "垂直滚轮",
            WheelAxis::Horizontal => "水平滚轮",
        }
    }
}

/// 事件载荷。`kind` 字段由 `#[serde(tag)]` 提供。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EventKind {
    Move {
        x: i32,
        y: i32,
    },
    ButtonDown {
        button: MouseButton,
        x: i32,
        y: i32,
    },
    ButtonUp {
        button: MouseButton,
        x: i32,
        y: i32,
    },
    Wheel {
        axis: WheelAxis,
        delta: i32,
        x: i32,
        y: i32,
    },
    KeyDown {
        scan_code: u16,
        extended: bool,
        repeat: bool,
    },
    KeyUp {
        scan_code: u16,
        extended: bool,
    },
}

impl EventKind {
    /// JSON 里的 `kind` 字符串。
    pub const fn kind_str(&self) -> &'static str {
        match self {
            EventKind::Move { .. } => "move",
            EventKind::ButtonDown { .. } => "button_down",
            EventKind::ButtonUp { .. } => "button_up",
            EventKind::Wheel { .. } => "wheel",
            EventKind::KeyDown { .. } => "key_down",
            EventKind::KeyUp { .. } => "key_up",
        }
    }

    /// 列表里“操作”列的文案。
    pub fn action_text(&self) -> String {
        match self {
            EventKind::Move { .. } => "鼠标移动".to_string(),
            EventKind::ButtonDown { button, .. } => format!("{}按下", button.chinese()),
            EventKind::ButtonUp { button, .. } => format!("{}释放", button.chinese()),
            EventKind::Wheel { axis, .. } => axis.chinese().to_string(),
            EventKind::KeyDown { .. } => "按键按下".to_string(),
            EventKind::KeyUp { .. } => "按键释放".to_string(),
        }
    }

    /// 列表里“详情”列的文案。键盘只给扫描码，不还原文本。
    pub fn detail_text(&self) -> String {
        match self {
            EventKind::Move { x, y } => format!("({x}, {y})"),
            EventKind::ButtonDown { x, y, .. } | EventKind::ButtonUp { x, y, .. } => {
                format!("({x}, {y})")
            }
            EventKind::Wheel { delta, x, y, .. } => format!("{delta:+} ({x}, {y})"),
            EventKind::KeyDown {
                scan_code,
                extended,
                repeat,
            } => {
                let mut s = format!("扫描码 {scan_code}");
                if *extended {
                    s.push_str(" · 扩展");
                }
                if *repeat {
                    s.push_str(" · 自动重复");
                }
                s
            }
            EventKind::KeyUp {
                scan_code,
                extended,
            } => {
                let mut s = format!("扫描码 {scan_code}");
                if *extended {
                    s.push_str(" · 扩展");
                }
                s
            }
        }
    }

    pub fn position(&self) -> Option<(i32, i32)> {
        match self {
            EventKind::Move { x, y }
            | EventKind::ButtonDown { x, y, .. }
            | EventKind::ButtonUp { x, y, .. }
            | EventKind::Wheel { x, y, .. } => Some((*x, *y)),
            EventKind::KeyDown { .. } | EventKind::KeyUp { .. } => None,
        }
    }
}

/// 时间轴上的一个事件：`t_us` 相对录制起点（微秒）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub t_us: u64,
    #[serde(flatten)]
    pub kind: EventKind,
}

impl Event {
    pub fn new(t_us: u64, kind: EventKind) -> Self {
        Self { t_us, kind }
    }

    /// `00:00.120` 形式的相对时间。
    pub fn time_text(&self) -> String {
        format_relative_time(self.t_us)
    }
}

/// 把微秒格式化为 `mm:ss.SSS`（超过 1 小时时为 `h:mm:ss.SSS`）。
pub fn format_relative_time(us: u64) -> String {
    let total_ms = us / 1000;
    let ms = total_ms % 1000;
    let total_s = total_ms / 1000;
    let s = total_s % 60;
    let total_m = total_s / 60;
    let m = total_m % 60;
    let h = total_m / 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}.{ms:03}")
    } else {
        format!("{m:02}:{s:02}.{ms:03}")
    }
}

/// `HH:MM:SS` 形式的运行时长（连点计时用）。
pub fn format_elapsed_hms(us: u64) -> String {
    let total_s = us / 1_000_000;
    let s = total_s % 60;
    let total_m = total_s / 60;
    let m = total_m % 60;
    let h = total_m / 60;
    format!("{h:02}:{m:02}:{s:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_time_formats() {
        assert_eq!(format_relative_time(0), "00:00.000");
        assert_eq!(format_relative_time(120_000), "00:00.120");
        assert_eq!(format_relative_time(61_500_000), "01:01.500");
        assert_eq!(format_relative_time(3_600_000_000), "1:00:00.000");
    }

    #[test]
    fn elapsed_hms_formats() {
        assert_eq!(format_elapsed_hms(0), "00:00:00");
        assert_eq!(format_elapsed_hms(59_400_000), "00:00:59");
        assert_eq!(format_elapsed_hms(3_661_000_000), "01:01:01");
    }
}
