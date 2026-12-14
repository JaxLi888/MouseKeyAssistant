//! Windows 平台层：`unsafe` 只在这一个 crate 里出现，并且每处都写明安全前提。
//!
//! 对上层暴露的是安全接口：热键管理器、目标窗口信息、输入注入、录制钩子、
//! 可取消的高精度等待，以及 PE 资源读写。

pub mod env;
pub mod hook;
pub mod hotkey;
pub mod input;
pub mod resource;
pub mod window;

pub use env::WinEnv;
pub use hook::{RawEvent, Recorder};
pub use hotkey::{HotkeyAction, HotkeyError, HotkeyManager, HotkeySet};
pub use input::{WinInputSink, WinTarget};
pub use window::{
    WindowInfo, client_metrics, desktop_bounds, foreground_window, hide_winit_helper_windows,
    target_windows, window_info,
};

use std::fmt;

/// 平台层错误。`code` 是 Win32 错误码，`context` 说明是哪一步失败。
#[derive(Clone, Copy, Debug)]
pub struct WinError {
    pub context: &'static str,
    pub code: u32,
}

impl WinError {
    pub fn new(context: &'static str) -> Self {
        Self {
            context,
            code: unsafe { windows::Win32::Foundation::GetLastError().0 },
        }
    }

    pub fn with_code(context: &'static str, code: u32) -> Self {
        Self { context, code }
    }
}

impl fmt::Display for WinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}失败（Win32 错误 {}）", self.context, self.code)
    }
}

impl std::error::Error for WinError {}

/// 进程级初始化：Per-Monitor DPI Aware V2。必须在创建任何窗口前调用。
pub fn init_process() -> Result<(), WinError> {
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };
    // SAFETY: 只设置本进程的 DPI 感知上下文，参数是常量；重复调用是幂等的（失败返回错误码）。
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
        .map_err(|e| WinError::with_code("设置 DPI 感知", e.code().0 as u32))
}

/// 本进程 id，用来判定“光标是不是落在自己的窗口上”。
pub fn current_process_id() -> u32 {
    std::process::id()
}

/// 全进程共享的单调时钟（微秒）。录制钩子与录制会话必须用同一个时基，
/// 否则事件时间戳会相对错误，回放时序就失真。
pub fn monotonic_us() -> u64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    ORIGIN.get_or_init(Instant::now).elapsed().as_micros() as u64
}
