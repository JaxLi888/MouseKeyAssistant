use crate::input::MouseButton;
use mka_format::{
    ClientGeom, DesktopGeom, Event, EventKind, MAX_DURATION_US, MAX_EVENTS, MacroDoc,
};

/// 录制容量限制：读取与录制共用同一组上限。
#[derive(Clone, Copy, Debug)]
pub struct RecordLimits {
    pub max_events: usize,
    pub max_duration_us: u64,
}

impl Default for RecordLimits {
    fn default() -> Self {
        Self {
            max_events: MAX_EVENTS,
            max_duration_us: MAX_DURATION_US,
        }
    }
}

/// 录制过程中的错误。
#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    #[error("事件数已达上限 {0} 个，录制停止")]
    EventLimit(usize),
    #[error("录制时长已达上限 {0} 微秒，录制停止")]
    DurationLimit(u64),
}

/// 一次录制会话：只保存原始时间轴，不做文本识别。
#[derive(Debug)]
pub struct RecordSession {
    start_us: u64,
    last_t_us: u64,
    events: Vec<Event>,
    limits: RecordLimits,
    client: ClientGeom,
    desktop: DesktopGeom,
    pressed_buttons: [bool; 3],
    pressed_keys: Vec<(u16, bool)>,
    truncated: bool,
}

impl RecordSession {
    pub fn new(
        start_us: u64,
        client: ClientGeom,
        desktop: DesktopGeom,
        limits: RecordLimits,
    ) -> Self {
        Self {
            start_us,
            last_t_us: 0,
            events: Vec::new(),
            limits,
            client,
            desktop,
            pressed_buttons: [false; 3],
            pressed_keys: Vec::new(),
            truncated: false,
        }
    }

    pub fn start_us(&self) -> u64 {
        self.start_us
    }

    pub fn event_count(&self) -> usize {
        self.events.len()
    }

    /// 当前相对时长（微秒）。
    pub fn elapsed_us(&self, now_us: u64) -> u64 {
        now_us.saturating_sub(self.start_us)
    }

    pub fn is_truncated(&self) -> bool {
        self.truncated
    }

    fn ensure_capacity(&mut self, now_us: u64) -> Result<(), RecordError> {
        if self.events.len() >= self.limits.max_events {
            self.truncated = true;
            return Err(RecordError::EventLimit(self.limits.max_events));
        }
        if now_us.saturating_sub(self.start_us) > self.limits.max_duration_us {
            self.truncated = true;
            return Err(RecordError::DurationLimit(self.limits.max_duration_us));
        }
        Ok(())
    }

    /// 追加一个事件。时间会强制非递减（同毫秒内的抖动被校正到上一个时间）。
    pub fn push(&mut self, now_us: u64, kind: EventKind) -> Result<(), RecordError> {
        self.ensure_capacity(now_us)?;
        let t_us = now_us.saturating_sub(self.start_us).max(self.last_t_us);
        self.last_t_us = t_us;
        self.track_state(&kind);
        self.events.push(Event::new(t_us, kind));
        Ok(())
    }

    fn track_state(&mut self, kind: &EventKind) {
        match kind {
            EventKind::ButtonDown { button, .. } => {
                self.pressed_buttons[button_index(*button)] = true;
            }
            EventKind::ButtonUp { button, .. } => {
                self.pressed_buttons[button_index(*button)] = false;
            }
            EventKind::KeyDown {
                scan_code,
                extended,
                repeat,
            } => {
                if !*repeat {
                    let key = (*scan_code, *extended);
                    if !self.pressed_keys.contains(&key) {
                        self.pressed_keys.push(key);
                    }
                }
            }
            EventKind::KeyUp {
                scan_code,
                extended,
            } => {
                self.pressed_keys.retain(|k| *k != (*scan_code, *extended));
            }
            EventKind::Move { .. } | EventKind::Wheel { .. } => {}
        }
    }

    /// 结束录制：补齐仍按下的按键/鼠标释放事件，返回文档。
    ///
    /// 只补齐“文档里的释放事件”，不会再向系统发送任何输入。
    pub fn finish(mut self, now_us: u64) -> (MacroDoc, bool) {
        let mut appended = false;
        let duration = self.elapsed_us(now_us).max(self.last_t_us);
        let release_at = duration;

        let last_pos = self
            .events
            .iter()
            .rev()
            .find_map(|e| e.kind.position())
            .unwrap_or((0, 0));

        for (index, button) in [MouseButton::Left, MouseButton::Middle, MouseButton::Right]
            .into_iter()
            .enumerate()
        {
            if self.pressed_buttons[index] {
                self.events.push(Event::new(
                    release_at,
                    EventKind::ButtonUp {
                        button,
                        x: last_pos.0,
                        y: last_pos.1,
                    },
                ));
                appended = true;
            }
        }
        let keys: Vec<(u16, bool)> = self.pressed_keys.clone();
        for (scan_code, extended) in keys {
            self.events.push(Event::new(
                release_at,
                EventKind::KeyUp {
                    scan_code,
                    extended,
                },
            ));
            appended = true;
        }
        self.pressed_buttons = [false; 3];
        self.pressed_keys.clear();
        self.last_t_us = release_at;

        let doc = MacroDoc {
            version: mka_format::FORMAT_VERSION,
            name: String::new(),
            duration_us: release_at,
            client: self.client,
            desktop: self.desktop,
            events: self.events,
        };
        (doc, appended)
    }
}

fn button_index(button: MouseButton) -> usize {
    match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
    }
}
