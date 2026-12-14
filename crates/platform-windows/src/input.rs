//! 输入注入与目标保护。所有 `SendInput` 调用集中在这里。

use crate::{WinError, window};
use mka_core::{InjectedInput, InputError, InputSink, MouseButton, TargetLost, TaskTarget};
use mka_format::WheelAxis;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
    MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput,
};

/// 注入标记：写进 `dwExtraInfo`，便于区分“本程序注入的输入”。
pub const INJECT_TAG: usize = 0x4D4B_4100;

/// 真实的输入接收器。
///
/// 客户区坐标 → 屏幕绝对坐标只在构造时确定一次（任务开始时取客户区原点），
/// 任务运行期间不会因为窗口移动而改变换算基准（由目标保护负责发现并取消）。
pub struct WinInputSink {
    origin_x: i32,
    origin_y: i32,
    desktop_x: i32,
    desktop_y: i32,
    desktop_w: i32,
    desktop_h: i32,
    pressed_buttons: [bool; 3],
    pressed_keys: Vec<(u16, bool)>,
}

impl WinInputSink {
    pub fn new(client_origin: (i32, i32)) -> Self {
        let (dx, dy, dw, dh) = window::desktop_bounds();
        Self {
            origin_x: client_origin.0,
            origin_y: client_origin.1,
            desktop_x: dx,
            desktop_y: dy,
            desktop_w: dw as i32,
            desktop_h: dh as i32,
            pressed_buttons: [false; 3],
            pressed_keys: Vec::new(),
        }
    }

    fn abs_coords(&self, x: i32, y: i32) -> (i32, i32) {
        let sx = self.origin_x.saturating_add(x);
        let sy = self.origin_y.saturating_add(y);
        let ax = ((sx - self.desktop_x) as i64 * 65_535) / (self.desktop_w.max(2) as i64 - 1);
        let ay = ((sy - self.desktop_y) as i64 * 65_535) / (self.desktop_h.max(2) as i64 - 1);
        (ax as i32, ay as i32)
    }

    fn send_inputs(inputs: &[INPUT]) -> Result<(), InputError> {
        // SAFETY: inputs 是合法的 INPUT 数组，长度由 slice 给出。
        let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent as usize == inputs.len() {
            Ok(())
        } else {
            // 系统拒绝：常见原因是 UIPI（目标以管理员运行）或输入桌面不可用。
            let code = unsafe { windows::Win32::Foundation::GetLastError().0 };
            Err(InputError::Platform(format!(
                "SendInput 只发送了 {sent}/{} 条输入（Win32 错误 {code}）",
                inputs.len()
            )))
        }
    }

    fn mouse(
        dx: i32,
        dy: i32,
        data: i32,
        flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS,
    ) -> INPUT {
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: data as u32,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: INJECT_TAG,
                },
            },
        }
    }

    fn key(scan_code: u16, extended: bool, up: bool) -> INPUT {
        let mut flags = KEYEVENTF_SCANCODE;
        if extended {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        if up {
            flags |= KEYEVENTF_KEYUP;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: Default::default(),
                    wScan: scan_code,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: INJECT_TAG,
                },
            },
        }
    }
}

impl InputSink for WinInputSink {
    fn send(&mut self, input: InjectedInput) -> Result<(), InputError> {
        match input {
            InjectedInput::Move { x, y } => {
                let (ax, ay) = self.abs_coords(x, y);
                let flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
                Self::send_inputs(&[Self::mouse(ax, ay, 0, flags)])
            }
            InjectedInput::ButtonDown(button) => {
                let flags = match button {
                    MouseButton::Left => MOUSEEVENTF_LEFTDOWN,
                    MouseButton::Middle => MOUSEEVENTF_MIDDLEDOWN,
                    MouseButton::Right => MOUSEEVENTF_RIGHTDOWN,
                };
                Self::send_inputs(&[Self::mouse(0, 0, 0, flags)])?;
                self.pressed_buttons[button_index(button)] = true;
                Ok(())
            }
            InjectedInput::ButtonUp(button) => {
                let flags = match button {
                    MouseButton::Left => MOUSEEVENTF_LEFTUP,
                    MouseButton::Middle => MOUSEEVENTF_MIDDLEUP,
                    MouseButton::Right => MOUSEEVENTF_RIGHTUP,
                };
                Self::send_inputs(&[Self::mouse(0, 0, 0, flags)])?;
                self.pressed_buttons[button_index(button)] = false;
                Ok(())
            }
            InjectedInput::Wheel { axis, delta } => {
                let flags = match axis {
                    WheelAxis::Vertical => MOUSEEVENTF_WHEEL,
                    WheelAxis::Horizontal => MOUSEEVENTF_HWHEEL,
                };
                // Win32 只接受 16 位有符号增量，超出时按段发送。
                let mut remaining = delta;
                while remaining != 0 {
                    let step = remaining.clamp(i32::from(i16::MIN), i32::from(i16::MAX));
                    Self::send_inputs(&[Self::mouse(0, 0, step, flags)])?;
                    remaining -= step;
                }
                Ok(())
            }
            InjectedInput::KeyDown {
                scan_code,
                extended,
            } => {
                Self::send_inputs(&[Self::key(scan_code, extended, false)])?;
                if !self.pressed_keys.contains(&(scan_code, extended)) {
                    self.pressed_keys.push((scan_code, extended));
                }
                Ok(())
            }
            InjectedInput::KeyUp {
                scan_code,
                extended,
            } => {
                Self::send_inputs(&[Self::key(scan_code, extended, true)])?;
                self.pressed_keys.retain(|k| *k != (scan_code, extended));
                Ok(())
            }
        }
    }

    fn release_all(&mut self) -> Result<(), InputError> {
        let mut failed: Option<String> = None;
        for (scan_code, extended) in self.pressed_keys.clone().into_iter().rev() {
            if let Err(err) = Self::send_inputs(&[Self::key(scan_code, extended, true)]) {
                failed = Some(err.to_string());
            }
        }
        self.pressed_keys.clear();
        for (index, pressed) in self.pressed_buttons.iter_mut().enumerate() {
            if *pressed {
                let button = match index {
                    0 => MouseButton::Left,
                    1 => MouseButton::Middle,
                    _ => MouseButton::Right,
                };
                let flags = match button {
                    MouseButton::Left => MOUSEEVENTF_LEFTUP,
                    MouseButton::Middle => MOUSEEVENTF_MIDDLEUP,
                    MouseButton::Right => MOUSEEVENTF_RIGHTUP,
                };
                if let Err(err) = Self::send_inputs(&[Self::mouse(0, 0, 0, flags)]) {
                    failed = Some(err.to_string());
                }
                *pressed = false;
            }
        }
        match failed {
            None => Ok(()),
            Some(message) => Err(InputError::ReleaseFailed(message)),
        }
    }
}

fn button_index(button: MouseButton) -> usize {
    match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
    }
}

/// 目标窗口保护：每步输入前确认前台、尺寸、DPI 与敏感输入状态。
pub struct WinTarget {
    hwnd: isize,
    client: window::ClientMetrics,
    check_sensitive: bool,
}

impl WinTarget {
    pub fn new(hwnd: isize, client: window::ClientMetrics) -> Self {
        Self {
            hwnd,
            client,
            check_sensitive: true,
        }
    }

    /// 录制目标（前台校验用）与回放目标共用这一实现。
    pub fn current_metrics(&self) -> Result<window::ClientMetrics, TargetLost> {
        window::client_metrics(self.hwnd).ok_or(TargetLost::Closed)
    }

    pub fn hwnd(&self) -> isize {
        self.hwnd
    }
}

impl TaskTarget for WinTarget {
    fn verify(&self) -> Result<(), TargetLost> {
        // 仅测试用旁路：只在带 `test-hooks` 特性构建的验收二进制里编译进来。
        // 正式发布版本没有这段代码，设置 MKA_SKIP_TARGET_CHECK 也不会有任何效果。
        #[cfg(feature = "test-hooks")]
        if std::env::var_os("MKA_SKIP_TARGET_CHECK").is_some() {
            let now = self.current_metrics()?;
            if now.width != self.client.width || now.height != self.client.height {
                return Err(TargetLost::SizeChanged {
                    width0: self.client.width,
                    height0: self.client.height,
                    width: now.width,
                    height: now.height,
                });
            }
            return Ok(());
        }
        // 前台句柄偶尔会瞬时读成 0（桌面切换、窗口激活过渡都会发生），
        // 这里短暂重试；持续读不到才判定为目标失效。
        let mut fg = window::foreground_raw();
        if fg == 0 {
            for _ in 0..8 {
                std::thread::sleep(std::time::Duration::from_millis(15));
                fg = window::foreground_raw();
                if fg != 0 {
                    break;
                }
            }
        }
        if fg == 0 {
            crate::hook::debug_log(&format!(
                "目标校验失败：前台句柄持续为 0（target={}）",
                self.hwnd
            ));
            return Err(TargetLost::FocusLost);
        }
        if fg != self.hwnd && window::root_of(fg) != window::root_of(self.hwnd) {
            crate::hook::debug_log(&format!(
                "目标校验失败：fg={fg} target={} own_pid={}",
                self.hwnd,
                std::process::id()
            ));
            return Err(TargetLost::FocusLost);
        }
        let now = self.current_metrics()?;
        if now.width != self.client.width || now.height != self.client.height {
            return Err(TargetLost::SizeChanged {
                width0: self.client.width,
                height0: self.client.height,
                width: now.width,
                height: now.height,
            });
        }
        if now.dpi != self.client.dpi {
            return Err(TargetLost::DpiChanged {
                dpi0: self.client.dpi,
                dpi: now.dpi,
            });
        }
        if self.check_sensitive && window::focus_sensitivity() == Some(true) {
            return Err(TargetLost::SensitiveInput);
        }
        let (dx, dy, dw, dh) = window::desktop_bounds();
        let inside = now.origin_x >= dx
            && now.origin_y >= dy
            && now.origin_x < dx.saturating_add(dw as i32)
            && now.origin_y < dy.saturating_add(dh as i32);
        if !inside {
            return Err(TargetLost::OutsideDesktop);
        }
        Ok(())
    }

    fn cursor_over_self(&self) -> bool {
        let (x, y) = window::cursor_pos();
        window::point_in_own_process(x, y)
    }
}

/// 供上层把平台错误转成可读文本。
pub fn describe_error(err: &WinError) -> String {
    err.to_string()
}
