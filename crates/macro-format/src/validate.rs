//! 校验顺序严格按任务书第 06 节：
//! 文件大小 → 版本/字段/枚举白名单 → 事件数与总时长 → 时间非递减且不超总时长
//! → 尺寸/坐标/按下释放配对/重复键 → 与控制热键无碰撞。

use crate::doc::{ClientGeom, DesktopGeom, MacroDoc};
use crate::event::{Event, EventKind, MouseButton, WheelAxis};
use crate::{FORMAT_VERSION, MAX_DIMENSION_PX, MAX_DURATION_US, MAX_EVENTS, MAX_FILE_BYTES};
use serde_json::{Map, Value};
use std::path::Path;

/// 一个扫描码 + 是否扩展键，用来表达按键身份。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanKey {
    pub scan_code: u16,
    pub extended: bool,
}

impl ScanKey {
    pub const fn new(scan_code: u16, extended: bool) -> Self {
        Self {
            scan_code,
            extended,
        }
    }
}

/// 当前生效的控制热键所对应的物理按键集合。录制文件里出现这些按键即拒绝。
#[derive(Clone, Debug, Default)]
pub struct BlockedKeys {
    keys: Vec<ScanKey>,
}

impl BlockedKeys {
    pub fn new(keys: Vec<ScanKey>) -> Self {
        Self { keys }
    }

    pub fn push(&mut self, key: ScanKey) {
        if !self.keys.contains(&key) {
            self.keys.push(key);
        }
    }

    pub fn contains(&self, key: ScanKey) -> bool {
        self.keys.contains(&key)
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// 遍历被占用的物理按键。
    pub fn iter(&self) -> impl Iterator<Item = &ScanKey> {
        self.keys.iter()
    }
}

/// 可识别的错误类型。所有面向用户的文案都是中文并尽量带上事件序号。
#[derive(Debug, thiserror::Error)]
pub enum MacroError {
    #[error("文件过大：{actual} 字节，上限 {limit} 字节")]
    TooLarge { actual: u64, limit: u64 },
    #[error("不支持的版本：{0}（本程序只支持版本 1）")]
    UnsupportedVersion(i64),
    #[error("事件数量超限：{actual} 个，上限 {limit} 个")]
    TooManyEvents { actual: usize, limit: usize },
    #[error("总时长超限：{actual_us} 微秒，上限 {limit_us} 微秒")]
    DurationTooLong { actual_us: u64, limit_us: u64 },
    #[error("第 {index} 个事件：{message}")]
    Event { index: usize, message: String },
    #[error("字段 {field} 非法：{message}")]
    Field { field: String, message: String },
    #[error("第 {index} 个事件（{at_us} 微秒）使用了控制热键，请在设置里改用其他热键")]
    HotkeyCollision { index: usize, at_us: u64 },
    #[error("JSON 解析失败：{0}")]
    Json(String),
    #[error("读取失败：{0}")]
    Io(String),
}

fn missing(index: Option<usize>, field: &str) -> MacroError {
    match index {
        Some(i) => MacroError::Event {
            index: i,
            message: format!("缺少字段 `{field}`"),
        },
        None => MacroError::Field {
            field: field.to_string(),
            message: "缺少该字段".to_string(),
        },
    }
}

fn bad_type(index: Option<usize>, field: &str, want: &str) -> MacroError {
    match index {
        Some(i) => MacroError::Event {
            index: i,
            message: format!("`{field}` 类型不对，应为 {want}"),
        },
        None => MacroError::Field {
            field: field.to_string(),
            message: format!("类型不对，应为 {want}"),
        },
    }
}

fn check_allowed_keys(
    obj: &Map<String, Value>,
    allowed: &[&str],
    index: Option<usize>,
) -> Result<(), MacroError> {
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            let message = format!("出现未定义字段 `{key}`（不允许脚本或其他扩展字段）");
            return Err(match index {
                Some(i) => MacroError::Event { index: i, message },
                None => MacroError::Field {
                    field: key.clone(),
                    message: "未定义字段".to_string(),
                },
            });
        }
    }
    Ok(())
}

fn as_u64(obj: &Map<String, Value>, field: &str, index: Option<usize>) -> Result<u64, MacroError> {
    match obj.get(field) {
        None => Err(missing(index, field)),
        Some(v) => v.as_u64().ok_or_else(|| bad_type(index, field, "非负整数")),
    }
}

fn as_i64(obj: &Map<String, Value>, field: &str, index: Option<usize>) -> Result<i64, MacroError> {
    match obj.get(field) {
        None => Err(missing(index, field)),
        Some(v) => v.as_i64().ok_or_else(|| bad_type(index, field, "整数")),
    }
}

fn as_i32(obj: &Map<String, Value>, field: &str, index: Option<usize>) -> Result<i32, MacroError> {
    let v = as_i64(obj, field, index)?;
    i32::try_from(v).map_err(|_| bad_type(index, field, "32 位整数"))
}

fn as_u32(obj: &Map<String, Value>, field: &str, index: Option<usize>) -> Result<u32, MacroError> {
    let v = as_u64(obj, field, index)?;
    u32::try_from(v).map_err(|_| bad_type(index, field, "32 位非负整数"))
}

fn as_bool(
    obj: &Map<String, Value>,
    field: &str,
    index: Option<usize>,
) -> Result<bool, MacroError> {
    match obj.get(field) {
        None => Err(missing(index, field)),
        Some(v) => v
            .as_bool()
            .ok_or_else(|| bad_type(index, field, "true 或 false")),
    }
}

fn parse_event(value: &Value, index: usize) -> Result<Event, MacroError> {
    let obj = value.as_object().ok_or(MacroError::Event {
        index,
        message: "事件必须是 JSON 对象".to_string(),
    })?;
    let t_us = as_u64(obj, "t_us", Some(index))?;
    let kind = match obj.get("kind") {
        None => return Err(missing(Some(index), "kind")),
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return Err(bad_type(Some(index), "kind", "字符串")),
    };

    let kind = match kind {
        "move" => {
            check_allowed_keys(obj, &["t_us", "kind", "x", "y"], Some(index))?;
            EventKind::Move {
                x: as_i32(obj, "x", Some(index))?,
                y: as_i32(obj, "y", Some(index))?,
            }
        }
        "button_down" | "button_up" => {
            check_allowed_keys(obj, &["t_us", "kind", "button", "x", "y"], Some(index))?;
            let button = match obj.get("button") {
                None => return Err(missing(Some(index), "button")),
                Some(Value::String(s)) => match s.as_str() {
                    "left" => MouseButton::Left,
                    "middle" => MouseButton::Middle,
                    "right" => MouseButton::Right,
                    other => {
                        return Err(MacroError::Event {
                            index,
                            message: format!("未知按键 `{other}`，只允许 left / middle / right"),
                        });
                    }
                },
                Some(_) => return Err(bad_type(Some(index), "button", "字符串")),
            };
            let x = as_i32(obj, "x", Some(index))?;
            let y = as_i32(obj, "y", Some(index))?;
            if kind == "button_down" {
                EventKind::ButtonDown { button, x, y }
            } else {
                EventKind::ButtonUp { button, x, y }
            }
        }
        "wheel" => {
            check_allowed_keys(
                obj,
                &["t_us", "kind", "axis", "delta", "x", "y"],
                Some(index),
            )?;
            let axis = match obj.get("axis") {
                None => return Err(missing(Some(index), "axis")),
                Some(Value::String(s)) => match s.as_str() {
                    "vertical" => WheelAxis::Vertical,
                    "horizontal" => WheelAxis::Horizontal,
                    other => {
                        return Err(MacroError::Event {
                            index,
                            message: format!(
                                "未知滚轮轴向 `{other}`，只允许 vertical / horizontal"
                            ),
                        });
                    }
                },
                Some(_) => return Err(bad_type(Some(index), "axis", "字符串")),
            };
            EventKind::Wheel {
                axis,
                delta: as_i32(obj, "delta", Some(index))?,
                x: as_i32(obj, "x", Some(index))?,
                y: as_i32(obj, "y", Some(index))?,
            }
        }
        "key_down" => {
            check_allowed_keys(
                obj,
                &["t_us", "kind", "scan_code", "extended", "repeat"],
                Some(index),
            )?;
            let scan_code = as_u32(obj, "scan_code", Some(index))?;
            let scan_code = u16::try_from(scan_code).map_err(|_| MacroError::Event {
                index,
                message: "scan_code 超出 0..=65535".to_string(),
            })?;
            EventKind::KeyDown {
                scan_code,
                extended: as_bool(obj, "extended", Some(index))?,
                repeat: as_bool(obj, "repeat", Some(index))?,
            }
        }
        "key_up" => {
            check_allowed_keys(obj, &["t_us", "kind", "scan_code", "extended"], Some(index))?;
            let scan_code = as_u32(obj, "scan_code", Some(index))?;
            let scan_code = u16::try_from(scan_code).map_err(|_| MacroError::Event {
                index,
                message: "scan_code 超出 0..=65535".to_string(),
            })?;
            EventKind::KeyUp {
                scan_code,
                extended: as_bool(obj, "extended", Some(index))?,
            }
        }
        other => {
            return Err(MacroError::Event {
                index,
                message: format!("未知事件类型 `{other}`"),
            });
        }
    };
    Ok(Event { t_us, kind })
}

/// 解析并校验一份 JSON 文本。
pub fn parse_json(text: &str, blocked: &BlockedKeys) -> Result<MacroDoc, MacroError> {
    let value: Value = serde_json::from_str(text).map_err(|e| MacroError::Json(e.to_string()))?;
    let obj = value.as_object().ok_or(MacroError::Field {
        field: "根".to_string(),
        message: "顶层必须是 JSON 对象".to_string(),
    })?;
    check_allowed_keys(
        obj,
        &[
            "version",
            "name",
            "duration_us",
            "client",
            "desktop",
            "events",
        ],
        None,
    )?;

    let version_raw = as_i64(obj, "version", None)?;
    if version_raw != i64::from(FORMAT_VERSION) {
        return Err(MacroError::UnsupportedVersion(version_raw));
    }
    let version = FORMAT_VERSION;

    let name = match obj.get("name") {
        None => String::new(),
        Some(Value::String(s)) => {
            if s.chars().count() > 1024 {
                return Err(MacroError::Field {
                    field: "name".to_string(),
                    message: "名称过长（上限 1024 字符）".to_string(),
                });
            }
            s.clone()
        }
        Some(_) => return Err(bad_type(None, "name", "字符串")),
    };

    let duration_us = as_u64(obj, "duration_us", None)?;

    let client_obj = match obj.get("client") {
        None => return Err(missing(None, "client")),
        Some(Value::Object(o)) => o,
        Some(_) => return Err(bad_type(None, "client", "对象")),
    };
    check_allowed_keys(client_obj, &["width_px", "height_px", "dpi"], None)?;
    let client = ClientGeom {
        width_px: as_u32(client_obj, "width_px", None)?,
        height_px: as_u32(client_obj, "height_px", None)?,
        dpi: as_u32(client_obj, "dpi", None)?,
    };

    let desktop_obj = match obj.get("desktop") {
        None => return Err(missing(None, "desktop")),
        Some(Value::Object(o)) => o,
        Some(_) => return Err(bad_type(None, "desktop", "对象")),
    };
    check_allowed_keys(desktop_obj, &["x", "y", "width_px", "height_px"], None)?;
    let desktop = DesktopGeom {
        x: as_i32(desktop_obj, "x", None)?,
        y: as_i32(desktop_obj, "y", None)?,
        width_px: as_u32(desktop_obj, "width_px", None)?,
        height_px: as_u32(desktop_obj, "height_px", None)?,
    };

    let events_value = match obj.get("events") {
        None => return Err(missing(None, "events")),
        Some(Value::Array(a)) => a,
        Some(_) => return Err(bad_type(None, "events", "数组")),
    };
    if events_value.len() > MAX_EVENTS {
        return Err(MacroError::TooManyEvents {
            actual: events_value.len(),
            limit: MAX_EVENTS,
        });
    }

    let mut events = Vec::with_capacity(events_value.len());
    for (index, raw) in events_value.iter().enumerate() {
        events.push(parse_event(raw, index)?);
    }

    let doc = MacroDoc {
        version,
        name,
        duration_us,
        client,
        desktop,
        events,
    };
    validate_doc(&doc, blocked)?;
    Ok(doc)
}

/// 从字节解析，先按 64 MiB 上限截断判断。
pub fn from_slice(bytes: &[u8], blocked: &BlockedKeys) -> Result<MacroDoc, MacroError> {
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(MacroError::TooLarge {
            actual: bytes.len() as u64,
            limit: MAX_FILE_BYTES,
        });
    }
    let text =
        std::str::from_utf8(bytes).map_err(|e| MacroError::Json(format!("不是 UTF-8：{e}")))?;
    parse_json(text, blocked)
}

/// 读文件并解析。文件大小上限在读取前先按元数据判断，避免把巨大文件读进内存。
pub fn load_path(path: &Path, blocked: &BlockedKeys) -> Result<MacroDoc, MacroError> {
    let meta = std::fs::metadata(path).map_err(|e| MacroError::Io(e.to_string()))?;
    if meta.len() > MAX_FILE_BYTES {
        return Err(MacroError::TooLarge {
            actual: meta.len(),
            limit: MAX_FILE_BYTES,
        });
    }
    let bytes = std::fs::read(path).map_err(|e| MacroError::Io(e.to_string()))?;
    from_slice(&bytes, blocked)
}

/// 语义校验（不改动文档）。
pub fn validate_doc(doc: &MacroDoc, blocked: &BlockedKeys) -> Result<(), MacroError> {
    if doc.version != FORMAT_VERSION {
        return Err(MacroError::UnsupportedVersion(i64::from(doc.version)));
    }
    if doc.events.len() > MAX_EVENTS {
        return Err(MacroError::TooManyEvents {
            actual: doc.events.len(),
            limit: MAX_EVENTS,
        });
    }
    if doc.duration_us > MAX_DURATION_US {
        return Err(MacroError::DurationTooLong {
            actual_us: doc.duration_us,
            limit_us: MAX_DURATION_US,
        });
    }
    let c = doc.client;
    if c.width_px == 0
        || c.height_px == 0
        || c.width_px > MAX_DIMENSION_PX
        || c.height_px > MAX_DIMENSION_PX
    {
        return Err(MacroError::Field {
            field: "client".to_string(),
            message: format!(
                "客户区尺寸不合理：{}×{}（每边需在 1..{MAX_DIMENSION_PX} 之间）",
                c.width_px, c.height_px
            ),
        });
    }
    if !(48..=960).contains(&c.dpi) {
        return Err(MacroError::Field {
            field: "client.dpi".to_string(),
            message: format!("DPI {} 超出合理范围 48..=960", c.dpi),
        });
    }
    if doc.desktop.width_px == 0
        || doc.desktop.height_px == 0
        || doc.desktop.width_px > MAX_DIMENSION_PX
        || doc.desktop.height_px > MAX_DIMENSION_PX
    {
        return Err(MacroError::Field {
            field: "desktop".to_string(),
            message: format!(
                "虚拟桌面尺寸不合理：{}×{}",
                doc.desktop.width_px, doc.desktop.height_px
            ),
        });
    }

    let width = i64::from(c.width_px);
    let height = i64::from(c.height_px);

    let mut last_t = 0u64;
    let mut pressed_buttons: [Option<usize>; 3] = [None, None, None];
    let mut pressed_keys: Vec<(u16, bool, usize)> = Vec::new();

    for (index, event) in doc.events.iter().enumerate() {
        if event.t_us < last_t {
            return Err(MacroError::Event {
                index,
                message: format!(
                    "时间逆序：{} 微秒小于上一个事件的 {} 微秒",
                    event.t_us, last_t
                ),
            });
        }
        if event.t_us > doc.duration_us {
            return Err(MacroError::Event {
                index,
                message: format!(
                    "时间超出总时长：{} 微秒 > 总时长 {} 微秒",
                    event.t_us, doc.duration_us
                ),
            });
        }
        last_t = event.t_us;

        if let Some((x, y)) = event.kind.position() {
            if i64::from(x) < 0
                || i64::from(y) < 0
                || i64::from(x) >= width
                || i64::from(y) >= height
            {
                return Err(MacroError::Event {
                    index,
                    message: format!("坐标 ({x}, {y}) 超出客户区 {width}×{height}"),
                });
            }
        }

        match &event.kind {
            EventKind::ButtonDown { button, .. } => {
                let slot = button_slot(*button);
                if pressed_buttons[slot].is_some() {
                    return Err(MacroError::Event {
                        index,
                        message: format!("{}重复按下，缺少释放事件", button.chinese()),
                    });
                }
                pressed_buttons[slot] = Some(index);
            }
            EventKind::ButtonUp { button, .. } => {
                let slot = button_slot(*button);
                if pressed_buttons[slot].take().is_none() {
                    return Err(MacroError::Event {
                        index,
                        message: format!("{}释放事件没有对应的按下", button.chinese()),
                    });
                }
            }
            EventKind::KeyDown {
                scan_code,
                extended,
                repeat,
            } => {
                let key = (*scan_code, *extended);
                let is_down = pressed_keys
                    .iter()
                    .any(|(c, e, _)| *c == key.0 && *e == key.1);
                if *repeat && !is_down {
                    return Err(MacroError::Event {
                        index,
                        message: format!(
                            "扫描码 {} 被标记为自动重复，但此前没有对应的按下",
                            scan_code
                        ),
                    });
                }
                if !*repeat {
                    if is_down {
                        return Err(MacroError::Event {
                            index,
                            message: format!("扫描码 {} 重复按下，缺少释放事件", scan_code),
                        });
                    }
                    pressed_keys.push((*scan_code, *extended, index));
                }
                if !blocked.is_empty() && blocked.contains(ScanKey::new(*scan_code, *extended)) {
                    return Err(MacroError::HotkeyCollision {
                        index,
                        at_us: event.t_us,
                    });
                }
            }
            EventKind::KeyUp {
                scan_code,
                extended,
            } => {
                let key = (*scan_code, *extended);
                let pos = pressed_keys
                    .iter()
                    .position(|(c, e, _)| *c == key.0 && *e == key.1);
                match pos {
                    None => {
                        return Err(MacroError::Event {
                            index,
                            message: format!("扫描码 {} 的释放事件没有对应的按下", scan_code),
                        });
                    }
                    Some(p) => {
                        pressed_keys.remove(p);
                    }
                }
                if !blocked.is_empty() && blocked.contains(ScanKey::new(*scan_code, *extended)) {
                    return Err(MacroError::HotkeyCollision {
                        index,
                        at_us: event.t_us,
                    });
                }
            }
            EventKind::Move { .. } | EventKind::Wheel { .. } => {}
        }
    }

    for (slot, value) in pressed_buttons.iter().enumerate() {
        if let Some(index) = value {
            let button = match slot {
                0 => MouseButton::Left,
                1 => MouseButton::Middle,
                _ => MouseButton::Right,
            };
            return Err(MacroError::Event {
                index: doc.events.len(),
                message: format!(
                    "文档结束仍有未释放的{}（第 {index} 个事件按下）",
                    button.chinese()
                ),
            });
        }
    }
    if let Some((scan_code, _, index)) = pressed_keys.first() {
        return Err(MacroError::Event {
            index: doc.events.len(),
            message: format!("文档结束仍有未释放的扫描码 {scan_code}（第 {index} 个事件按下）"),
        });
    }

    Ok(())
}

fn button_slot(button: MouseButton) -> usize {
    match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
    }
}

/// 序列化为带缩进、`t_us` 在前的 JSON。
pub fn to_json_pretty(doc: &MacroDoc) -> Result<String, MacroError> {
    serde_json::to_string_pretty(doc).map_err(|e| MacroError::Json(e.to_string()))
}
