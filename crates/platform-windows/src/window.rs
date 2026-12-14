//! 目标窗口、客户区度量、虚拟桌面边界与敏感输入判定。

use crate::WinError;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    ES_PASSWORD, EnumWindows, GA_ROOT, GWL_STYLE, GetAncestor, GetClassNameW, GetClientRect,
    GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowLongW, GetWindowTextW,
    GetWindowThreadProcessId, IsWindow, IsWindowVisible, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE, ShowWindow, WindowFromPoint,
};
use windows::core::BOOL;

/// 一个可见的顶层窗口。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowInfo {
    /// 原生句柄值。以 `isize` 暴露，避免上层依赖 windows crate。
    pub hwnd: isize,
    pub title: String,
    pub class_name: String,
    pub pid: u32,
}

/// 客户区度量：屏幕物理像素原点、尺寸与 DPI。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientMetrics {
    pub origin_x: i32,
    pub origin_y: i32,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
}

fn to_hwnd(handle: isize) -> HWND {
    HWND(handle as *mut core::ffi::c_void)
}

unsafe fn window_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    // SAFETY: buf 是合法的可写切片，函数按字符数写入（不超过长度）。
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

unsafe fn window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: 同上。
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

unsafe fn describe(hwnd: HWND) -> WindowInfo {
    let mut pid = 0u32;
    // SAFETY: pid 是合法的可写指针。
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    WindowInfo {
        hwnd: hwnd.0 as isize,
        // SAFETY: 两个调用只读取窗口自身属性。
        title: unsafe { window_text(hwnd) },
        class_name: unsafe { window_class(hwnd) },
        pid,
    }
}

/// 窗口信息（不检查可见性）。
pub fn window_info(hwnd: isize) -> Option<WindowInfo> {
    let handle = to_hwnd(hwnd);
    if handle.0.is_null() {
        return None;
    }
    // SAFETY: IsWindow 先验证句柄是否仍有效。
    if !unsafe { IsWindow(Some(handle)) }.as_bool() {
        return None;
    }
    // SAFETY: 句柄有效。
    Some(unsafe { describe(handle) })
}

/// 可选的录制目标：可见、有标题、属于其他进程的顶层窗口。
pub fn target_windows() -> Vec<WindowInfo> {
    let mut collected: Vec<WindowInfo> = Vec::new();
    let ptr = &mut collected as *mut Vec<WindowInfo>;

    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam 是 `target_windows` 传入的 `&mut Vec` 指针，遍历期间一直有效。
        let list = unsafe { &mut *(lparam.0 as *mut Vec<WindowInfo>) };
        // SAFETY: 句柄由系统在回调中提供，且只在本次回调内使用。
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return BOOL(1);
        }
        let info = unsafe { describe(hwnd) };
        if info.title.is_empty() || info.pid == std::process::id() {
            return BOOL(1);
        }
        const SHELL_CLASSES: [&str; 4] = [
            "Progman",
            "WorkerW",
            "Shell_TrayWnd",
            "Windows.UI.Core.CoreWindow",
        ];
        if SHELL_CLASSES.contains(&info.class_name.as_str()) {
            return BOOL(1);
        }
        list.push(info);
        BOOL(1)
    }

    // SAFETY: 回调在本次调用内同步执行，指针生命周期覆盖整个调用。
    let ok = unsafe { EnumWindows(Some(callback), LPARAM(ptr as isize)) };
    if ok.is_err() {
        return collected;
    }
    collected.sort_by(|a, b| a.title.cmp(&b.title));
    collected
}

/// 当前前台窗口。
pub fn foreground_window() -> Option<WindowInfo> {
    // SAFETY: 无参数查询，句柄可能为空。
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return None;
    }
    Some(unsafe { describe(hwnd) })
}

/// 隐藏 winit 在后台创建的 14×14 事件窗口（屏幕左上角会显示成一个黑点/黑框）。
pub fn hide_winit_helper_windows() -> usize {
    // SAFETY: 回调只在本次调用内同步执行，只读句柄。
    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let out = lparam.0 as *mut usize;
        let mut pid = 0u32;
        let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid != std::process::id() {
            return BOOL(1);
        }
        let mut buf = [0u16; 128];
        let len = unsafe { GetClassNameW(hwnd, &mut buf) };
        if len <= 0 {
            return BOOL(1);
        }
        let name = String::from_utf16_lossy(&buf[..len as usize]);
        // winit 的线程消息窗口类名为 "Winit Thread Event Target"
        if name.contains("Winit Thread Event Target") {
            let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            unsafe { *out += 1 };
        }
        BOOL(1)
    }

    let mut count: usize = 0;
    let ptr = &mut count as *mut usize;
    // SAFETY: 指针在调用期间有效。
    let _ = unsafe { EnumWindows(Some(callback), LPARAM(ptr as isize)) };
    count
}

/// 前台窗口的原始句柄（用于和目标比较）。
pub fn foreground_raw() -> isize {
    // SAFETY: 无参数查询。
    let hwnd = unsafe { GetForegroundWindow() };
    hwnd.0 as isize
}

/// 取窗口的顶层祖先（子窗口的前台判定用它比较）。
pub fn root_of(hwnd: isize) -> isize {
    let handle = to_hwnd(hwnd);
    if handle.0.is_null() {
        return 0;
    }
    // SAFETY: 句柄无效时 GetAncestor 返回空。
    unsafe { GetAncestor(handle, GA_ROOT) }.0 as isize
}

/// 客户区原点（屏幕物理像素）、尺寸与 DPI。
pub fn client_metrics(hwnd: isize) -> Option<ClientMetrics> {
    let handle = to_hwnd(hwnd);
    if handle.0.is_null() {
        return None;
    }
    // SAFETY: 句柄有效性由 IsWindow 检查。
    if !unsafe { IsWindow(Some(handle)) }.as_bool() {
        return None;
    }
    let mut rect = RECT::default();
    // SAFETY: rect 是合法的可写结构。
    if unsafe { GetClientRect(handle, &mut rect) }.is_err() {
        return None;
    }
    let mut origin = POINT { x: 0, y: 0 };
    // SAFETY: origin 是可写结构。
    if !unsafe { ClientToScreen(handle, &mut origin) }.as_bool() {
        return None;
    }
    // SAFETY: 句柄有效；DPI 查询失败返回 0。
    let dpi = unsafe { GetDpiForWindow(handle) };
    Some(ClientMetrics {
        origin_x: origin.x,
        origin_y: origin.y,
        width: (rect.right - rect.left).max(0) as u32,
        height: (rect.bottom - rect.top).max(0) as u32,
        dpi: if dpi == 0 { 96 } else { dpi },
    })
}

/// 客户区坐标 → 屏幕坐标。
pub fn client_to_screen(hwnd: isize, x: i32, y: i32) -> Option<(i32, i32)> {
    let handle = to_hwnd(hwnd);
    let mut point = POINT { x, y };
    // SAFETY: 句柄来自已选目标；point 是合法可写结构。
    if !unsafe { ClientToScreen(handle, &mut point) }.as_bool() {
        return None;
    }
    Some((point.x, point.y))
}

/// 屏幕坐标 → 客户区坐标。
pub fn screen_to_client(hwnd: isize, x: i32, y: i32) -> Option<(i32, i32)> {
    let handle = to_hwnd(hwnd);
    let mut point = POINT { x, y };
    // SAFETY: 同上。
    if !unsafe { ScreenToClient(handle, &mut point) }.as_bool() {
        return None;
    }
    Some((point.x, point.y))
}

/// 虚拟桌面边界：`(x, y, width, height)`，副屏在左侧时 x 可能为负。
pub fn desktop_bounds() -> (i32, i32, u32, u32) {
    // SAFETY: 都是无参数的系统度量查询。
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1) as u32,
            GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1) as u32,
        )
    }
}

/// 当前光标位置（屏幕物理像素）。
pub fn cursor_pos() -> (i32, i32) {
    let mut point = POINT { x: 0, y: 0 };
    // SAFETY: point 是可写结构。
    let _ = unsafe { GetCursorPos(&mut point) };
    (point.x, point.y)
}

/// 指定屏幕点下的窗口是否属于本进程。
pub fn point_in_own_process(x: i32, y: i32) -> bool {
    // SAFETY: 纯查询。
    let hwnd = unsafe { WindowFromPoint(POINT { x, y }) };
    if hwnd.0.is_null() {
        return false;
    }
    let mut pid = 0u32;
    // SAFETY: pid 是可写指针。
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid == std::process::id()
}

/// 前台焦点控件：`(类名, 是否密码输入框)`。`None` 表示取不到焦点控件。
pub fn focused_control_kind() -> Option<(String, bool)> {
    use windows::Win32::UI::WindowsAndMessaging::{GUITHREADINFO, GetGUIThreadInfo};

    // SAFETY: 全部是查询；GUITHREADINFO 的 cbSize 先写好，句柄只在本次调用内使用。
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return None;
        }
        let mut pid = 0u32;
        let fg_thread = GetWindowThreadProcessId(fg, Some(&mut pid));
        if fg_thread == 0 {
            return None;
        }
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        // 用 GetGUIThreadInfo 直接取焦点窗口：不需要 AttachThreadInput，
        // 比“挂接前台线程再 GetFocus”更轻，也不会扰动对方的输入队列。
        if GetGUIThreadInfo(fg_thread, &mut info).is_err() {
            return None;
        }
        let focus = info.hwndFocus;
        if focus.0.is_null() {
            return None;
        }
        let style = GetWindowLongW(focus, GWL_STYLE);
        let password = style & ES_PASSWORD != 0;
        Some((window_class(focus), password))
    }
}
/// 已知的文本输入控件类名（这些类的 `ES_PASSWORD` 判定是可靠的）。
pub const TEXT_INPUT_CLASSES: [&str; 6] = [
    "Edit",
    "RichEdit",
    "RichEdit20A",
    "RichEdit20W",
    "RichEdit50W",
    "ComboBoxEx32",
];

/// 明确“不可能是密码框”的控件类白名单。
///
/// 判定策略是**默认拒绝**：只有落在文本控件类（按 ES_PASSWORD 判断）或这份
/// 白名单里的控件才允许录制键盘；其余一律视为“无法可靠确定”，停止录制键盘并提示。
/// 这样不会为了兼容某个界面而降低保护标准。
pub const NON_TEXT_CLASSES: [&str; 14] = [
    "Static",
    "Button",
    "SysListView32",
    "SysTreeView32",
    "SysHeader32",
    "SysTabControl32",
    "ToolbarWindow32",
    "msctls_trackbar32",
    "msctls_progress32",
    "msctls_statusbar32",
    "ScrollBar",
    "SysMonthCal32",
    "SysDateTimePick32",
    "ListBox",
];

/// 焦点是否处于“敏感输入”状态。
///
/// - `Some(true)`：确认是密码框（带 `ES_PASSWORD`），必须立即停止录制；
/// - `Some(false)`：确认是**非文本**控件（白名单）或明文文本控件，可以录制；
/// - `None`：无法可靠判定（无焦点控件、未知控件类），按任务书要求停止录制键盘并提示。
pub fn focus_sensitivity() -> Option<bool> {
    match focused_control_kind() {
        // 没有焦点子控件时，按键直接交给目标窗口自己处理，无法排除自绘密码框 → 保守拒绝。
        None => None,
        Some((class_name, password)) => {
            if password {
                return Some(true);
            }
            if TEXT_INPUT_CLASSES.contains(&class_name.as_str()) {
                return Some(false);
            }
            let lower = class_name.to_ascii_lowercase();
            if lower.starts_with("edit") || lower.contains("richedit") {
                return Some(false);
            }
            if NON_TEXT_CLASSES.contains(&class_name.as_str()) {
                return Some(false);
            }
            // WinForms 的类名形如 WindowsForms10.STATIC.app.0.xxxx
            if lower.contains("static")
                || lower.contains("button")
                || lower.contains("listview")
                || lower.contains("treeview")
                || lower.contains("trackbar")
            {
                return Some(false);
            }
            // 其余一律“无法可靠判定”。
            None
        }
    }
}
/// 前台窗口存在（锁屏或切换桌面时可能为 0）。
pub fn has_foreground() -> bool {
    foreground_raw() != 0
}

/// 包装错误，供上层统一处理。
pub type WindowResult<T> = Result<T, WinError>;
