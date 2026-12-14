//! 录制的低层钩子：只在用户明确开启、并且目标窗口位于前台时工作。
//!
//! 排除自己的注入输入（`LL*HF_INJECTED`）和控制热键本身，不做全桌面采集。

use crate::{WinError, window};
use crossbeam_channel::{Receiver, Sender, unbounded};
use mka_format::{MouseButton, WheelAxis};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, LLKHF_UP, LLMHF_INJECTED,
    MSLLHOOKSTRUCT, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL,
    WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN,
    WM_SYSKEYUP,
};

/// 录制停止的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopReason {
    FocusLost,
    Closed,
    SensitiveInput,
    UnknownInput,
    Stopped,
}

impl StopReason {
    pub fn message(&self) -> String {
        match self {
            StopReason::FocusLost => "目标窗口失去焦点，录制已停止".to_string(),
            StopReason::Closed => "目标窗口已关闭，录制已停止".to_string(),
            StopReason::SensitiveInput => "检测到密码输入框，录制已停止".to_string(),
            StopReason::UnknownInput => {
                "无法确认焦点控件是否为敏感输入，已停止录制（避免记录按键内容）".to_string()
            }
            StopReason::Stopped => "录制已停止".to_string(),
        }
    }
}

/// 钩子产出的原始事件（客户区物理像素坐标）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RawEvent {
    Move {
        at_us: u64,
        x: i32,
        y: i32,
    },
    Button {
        at_us: u64,
        button: MouseButton,
        down: bool,
        x: i32,
        y: i32,
    },
    Wheel {
        at_us: u64,
        axis: WheelAxis,
        delta: i32,
        x: i32,
        y: i32,
    },
    Key {
        at_us: u64,
        scan_code: u16,
        extended: bool,
        down: bool,
        repeat: bool,
    },
    Stopped(StopReason),
}

/// 连续移动的有界合并：最多每 4 ms 记一个点。
const MOVE_MIN_INTERVAL_US: u64 = 4_000;

struct HookState {
    tx: Sender<RawEvent>,
    target: isize,
    excluded: Vec<(u16, bool)>,
    stop: AtomicBool,
    last_move_us: AtomicU64,
    keys_down: Mutex<Vec<(u16, bool)>>,
    stop_reason: Mutex<Option<StopReason>>,
    /// 测试开关：置位时连“注入的输入”也记录（生产默认关闭，避免录到自己回放）。
    record_injected: bool,
    /// 敏感输入判定的缓存时间戳（微秒）。
    sens_checked_us: AtomicU64,
    /// 缓存值：0 = 未检查，1 = 非敏感，2 = 密码框，3 = 无法判定。
    sens_cache: AtomicU8,
    /// 钩子线程 id，用于停止时投递 WM_QUIT 唤醒消息循环。
    thread_id: AtomicU32,
}

impl HookState {
    fn request_stop(&self, reason: StopReason) {
        if !self.stop.swap(true, Ordering::SeqCst) {
            // 唤醒可能阻塞在 GetMessage 的钩子线程。
            let tid = self.thread_id.load(Ordering::SeqCst);
            if tid != 0 {
                // SAFETY: 只向本进程内的线程投递 WM_QUIT，线程 id 由钩子线程自己登记。
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                        tid,
                        windows::Win32::UI::WindowsAndMessaging::WM_QUIT,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
            *self.stop_reason.lock().unwrap_or_else(|e| e.into_inner()) = Some(reason.clone());
            let _ = self.tx.send(RawEvent::Stopped(reason));
        }
    }

    fn should_record(&self) -> bool {
        !self.stop.load(Ordering::SeqCst)
    }

    /// 焦点敏感度：30 ms 内复用缓存。
    ///
    /// 每个按键都做一次 `GetGUIThreadInfo` 会增加钩子回调耗时，
    /// 反而可能丢事件；30 ms 的窗口足够短，不会漏掉“切到密码框”这种状态变化。
    fn sensitivity(&self) -> Option<bool> {
        const TTL_US: u64 = 30_000;
        let now = crate::monotonic_us();
        let checked = self.sens_checked_us.load(Ordering::Relaxed);
        let cached = self.sens_cache.load(Ordering::Relaxed);
        if cached != 0 && now.saturating_sub(checked) < TTL_US {
            return match cached {
                1 => Some(false),
                2 => Some(true),
                _ => None,
            };
        }
        let value = window::focus_sensitivity();
        let code = match value {
            Some(false) => 1u8,
            Some(true) => 2,
            None => 3,
        };
        self.sens_cache.store(code, Ordering::Relaxed);
        self.sens_checked_us.store(now, Ordering::Relaxed);
        value
    }
}

static HOOK_STATE: Mutex<Option<Arc<HookState>>> = Mutex::new(None);

fn with_state<R>(f: impl FnOnce(&Arc<HookState>) -> R) -> Option<R> {
    let guard = HOOK_STATE.lock().unwrap_or_else(|e| e.into_inner());
    guard.as_ref().map(f)
}

fn now_us() -> u64 {
    crate::monotonic_us()
}

/// 调试日志：只在带 `test-hooks` 特性的验收构建里编译，正式版为空实现。
pub(crate) fn debug_log(message: &str) {
    #[cfg(feature = "test-hooks")]
    {
        use std::io::Write;
        use std::sync::OnceLock;
        static LOG_PATH: OnceLock<Option<std::ffi::OsString>> = OnceLock::new();
        let cached = LOG_PATH.get_or_init(|| std::env::var_os("MKA_DEBUG_LOG"));
        if let Some(path) = cached
            && let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
        {
            let _ = writeln!(file, "[hook {}] {message}", crate::monotonic_us());
        }
    }
    #[cfg(not(feature = "test-hooks"))]
    {
        let _ = message;
    }
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 {
        // SAFETY: 交给下一个钩子处理。
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    }
    let Some(()) = with_state(|state| {
        if !state.should_record() {
            return;
        }
        // SAFETY: LL 钩子在 code >= 0 时 lparam 指向 MSLLHOOKSTRUCT。
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        if !state.record_injected && info.flags & LLMHF_INJECTED != 0 {
            return;
        }
        debug_log(&format!(
            "鼠标消息 {:#x} injected={} foreground={} target={}",
            wparam.0 as u32,
            info.flags & LLMHF_INJECTED,
            window::foreground_raw(),
            state.target
        ));
        // 目标窗口必须在前台，否则立刻停止（不记录其他程序的输入）。
        if window::foreground_raw() != state.target {
            if window::window_info(state.target).is_none() {
                state.request_stop(StopReason::Closed);
            } else {
                state.request_stop(StopReason::FocusLost);
            }
            return;
        }
        let Some((x, y)) = to_client(state.target, info.pt.x, info.pt.y) else {
            return;
        };
        let message = wparam.0 as u32;
        match message {
            WM_MOUSEMOVE => {
                let now = now_us();
                let last = state.last_move_us.load(Ordering::Relaxed);
                if now.saturating_sub(last) < MOVE_MIN_INTERVAL_US {
                    debug_log(&format!("移动被节流 now={now} last={last}"));
                    return;
                }
                state.last_move_us.store(now, Ordering::Relaxed);
                let _ = state.tx.send(RawEvent::Move { at_us: now, x, y });
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_RBUTTONDOWN
            | WM_RBUTTONUP => {
                let (button, down) = match message {
                    WM_LBUTTONDOWN => (MouseButton::Left, true),
                    WM_LBUTTONUP => (MouseButton::Left, false),
                    WM_MBUTTONDOWN => (MouseButton::Middle, true),
                    WM_MBUTTONUP => (MouseButton::Middle, false),
                    WM_RBUTTONDOWN => (MouseButton::Right, true),
                    _ => (MouseButton::Right, false),
                };
                let _ = state.tx.send(RawEvent::Button {
                    at_us: now_us(),
                    button,
                    down,
                    x,
                    y,
                });
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let raw = ((info.mouseData >> 16) & 0xFFFF) as u16;
                let delta = i32::from(raw as i16);
                let axis = if message == WM_MOUSEWHEEL {
                    WheelAxis::Vertical
                } else {
                    WheelAxis::Horizontal
                };
                let _ = state.tx.send(RawEvent::Wheel {
                    at_us: now_us(),
                    axis,
                    delta,
                    x,
                    y,
                });
            }
            _ => {}
        }
    }) else {
        // SAFETY: 没有活动录制时直接放行。
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    };
    // SAFETY: 一律放行，不吞掉用户的真实输入。
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 {
        // SAFETY: 交给下一个钩子。
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    }
    with_state(|state| {
        if !state.should_record() {
            return;
        }
        // SAFETY: LL 钩子在 code >= 0 时 lparam 指向 KBDLLHOOKSTRUCT。
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if !state.record_injected && info.flags.contains(LLKHF_INJECTED) {
            return;
        }
        debug_log(&format!(
            "键盘消息 scan={} extended={} down={}",
            info.scanCode,
            info.flags.contains(LLKHF_EXTENDED),
            !info.flags.contains(LLKHF_UP)
        ));
        let scan_code = info.scanCode as u16;
        let extended = info.flags.contains(LLKHF_EXTENDED);
        // 控制热键本身及其组合键不记录。
        if state.excluded.contains(&(scan_code, extended)) {
            return;
        }
        if window::foreground_raw() != state.target {
            if window::window_info(state.target).is_none() {
                state.request_stop(StopReason::Closed);
            } else {
                state.request_stop(StopReason::FocusLost);
            }
            return;
        }
        // 敏感输入判定：确认是密码框或无法判定时停止，绝不记录按键内容。
        match state.sensitivity() {
            Some(true) => {
                state.request_stop(StopReason::SensitiveInput);
                return;
            }
            None => {
                state.request_stop(StopReason::UnknownInput);
                return;
            }
            Some(false) => {}
        }
        let down = !info.flags.contains(LLKHF_UP);
        let message = wparam.0 as u32;
        if !matches!(message, WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP) {
            return;
        }
        let mut keys = state.keys_down.lock().unwrap_or_else(|e| e.into_inner());
        let key = (scan_code, extended);
        let repeat = if down {
            let already = keys.contains(&key);
            if !already {
                keys.push(key);
            }
            already
        } else {
            keys.retain(|k| *k != key);
            false
        };
        drop(keys);
        let _ = state.tx.send(RawEvent::Key {
            at_us: crate::monotonic_us(),
            scan_code,
            extended,
            down,
            repeat,
        });
    });
    // SAFETY: 一律放行。
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn to_client(hwnd: isize, sx: i32, sy: i32) -> Option<(i32, i32)> {
    window::screen_to_client(hwnd, sx, sy)
}

/// 一个正在运行的录制会话。
pub struct Recorder {
    events: Receiver<RawEvent>,
    stop: Arc<Mutex<Option<Arc<HookState>>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Recorder {
    pub fn events(&self) -> Receiver<RawEvent> {
        self.events.clone()
    }

    /// 请求停止并等待钩子线程退出。
    pub fn stop(mut self) -> StopReason {
        let reason = {
            let guard = self.stop.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(state) = guard.as_ref() {
                state.request_stop(StopReason::Stopped);
                state
                    .stop_reason
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
                    .unwrap_or(StopReason::Stopped)
            } else {
                StopReason::Stopped
            }
        };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        reason
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if let Some(state) = self.stop.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            state.request_stop(StopReason::Stopped);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let mut guard = HOOK_STATE.lock().unwrap_or_else(|e| e.into_inner());
        *guard = None;
    }
}

/// 启动录制钩子。`excluded` 是需要排除的控制热键物理按键。
pub fn start(target: isize, excluded: Vec<(u16, bool)>) -> Result<Recorder, WinError> {
    // 只有带 `test-hooks` 特性构建的验收二进制才允许把“合成输入”也录下来；
    // 正式发布版本里这个分支不会被编译，环境变量完全无效。
    #[cfg(feature = "test-hooks")]
    let record_injected = std::env::var_os("MKA_RECORD_INJECTED").is_some();
    #[cfg(not(feature = "test-hooks"))]
    let record_injected = false;
    if window::window_info(target).is_none() {
        return Err(WinError::with_code("目标窗口无效", 1400));
    }
    let (tx, rx) = unbounded::<RawEvent>();
    let state = Arc::new(HookState {
        tx,
        target,
        excluded,
        stop: AtomicBool::new(false),
        last_move_us: AtomicU64::new(0),
        record_injected,
        keys_down: Mutex::new(Vec::new()),
        stop_reason: Mutex::new(None),
        sens_checked_us: AtomicU64::new(0),
        sens_cache: AtomicU8::new(0),
        thread_id: AtomicU32::new(0),
    });
    let state_slot = Arc::new(Mutex::new(Some(Arc::clone(&state))));
    {
        let mut guard = HOOK_STATE.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(Arc::clone(&state));
    }

    let (ready_tx, ready_rx) = crossbeam_channel::bounded::<Result<(), WinError>>(1);
    let thread_state = Arc::clone(&state);
    let thread = std::thread::Builder::new()
        .name("mka-hooks".to_string())
        .spawn(move || hook_thread(thread_state, ready_tx))
        .map_err(|e| WinError::with_code("启动钩子线程", e.raw_os_error().unwrap_or(0) as u32))?;

    match ready_rx.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(Recorder {
            events: rx,
            stop: state_slot,
            thread: Some(thread),
        }),
        Ok(Err(err)) => {
            let mut guard = HOOK_STATE.lock().unwrap_or_else(|e| e.into_inner());
            *guard = None;
            Err(err)
        }
        Err(_) => Err(WinError::with_code("钩子线程无响应", 0)),
    }
}

fn hook_thread(state: Arc<HookState>, ready: Sender<Result<(), WinError>>) {
    // SAFETY: 低层钩子可以在没有 DLL 的情况下使用；回调是 `extern "system"` 静态函数。
    let mouse_hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), None, 0) };
    let keyboard_hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), None, 0) };
    let (mouse_hook, keyboard_hook) = match (mouse_hook, keyboard_hook) {
        (Ok(m), Ok(k)) => (m, k),
        (mouse, keyboard) => {
            // SAFETY: 安装了一半的钩子要卸掉。
            unsafe {
                if let Ok(m) = mouse {
                    let _ = UnhookWindowsHookEx(m);
                }
                if let Ok(k) = keyboard {
                    let _ = UnhookWindowsHookEx(k);
                }
            }
            let _ = ready.send(Err(WinError::new("安装录制钩子")));
            return;
        }
    };
    let _ = ready.send(Ok(()));
    // 登记线程 id，供 request_stop 投递 WM_QUIT。
    // SAFETY: 查询当前线程 id。
    let tid = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
    state.thread_id.store(tid, Ordering::SeqCst);
    debug_log("钩子已安装，进入消息泵");
    let mut msg = windows::Win32::UI::WindowsAndMessaging::MSG::default();
    loop {
        if state.stop.load(Ordering::SeqCst) {
            break;
        }
        // 阻塞式 GetMessage：低层钩子回调会被即时派发，没有额外睡眠延迟。
        // SAFETY: msg 是合法的可写结构；停止时由 PostThreadMessageW(WM_QUIT) 唤醒。
        let got =
            unsafe { windows::Win32::UI::WindowsAndMessaging::GetMessageW(&mut msg, None, 0, 0) };
        if got.0 <= 0 {
            break;
        }
        if msg.message == windows::Win32::UI::WindowsAndMessaging::WM_QUIT {
            break;
        }
    }

    // SAFETY: 两个钩子都由本线程安装，只卸载一次。
    unsafe {
        let _ = UnhookWindowsHookEx(mouse_hook);
        let _ = UnhookWindowsHookEx(keyboard_hook);
    }
    let _ = state.tx.send(RawEvent::Stopped(StopReason::Stopped));
}
