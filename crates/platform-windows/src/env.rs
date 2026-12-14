//! 可取消的高精度等待：`CREATE_WAITABLE_TIMER_HIGH_RESOLUTION` + 取消事件。

use crate::WinError;
use mka_core::{CancelToken, TaskEnv, WaitOutcome};
use std::time::Instant;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_EVENT, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateEventW, CreateWaitableTimerExW,
    SetWaitableTimerEx, WaitForMultipleObjects,
};

const TIMER_ALL_ACCESS: u32 = 0x1F_FFFF;
const INFINITE: u32 = u32::MAX;

/// 拥有一个高精度等待定时器和一个取消事件句柄。
///
/// 句柄由 RAII 管理（`Drop` 里 `CloseHandle`）。一个任务一个实例，
/// 用完随任务释放，不会在线程间共享内部可变状态。
pub struct WinEnv {
    origin: Instant,
    timer: HANDLE,
    cancel_event: HANDLE,
    high_resolution: bool,
}

// SAFETY: 两个句柄都是进程级内核对象；`SetWaitableTimerEx` / `WaitForMultipleObjects`
// 支持跨线程使用，本结构不含非线程安全的可变状态。
unsafe impl Send for WinEnv {}
unsafe impl Sync for WinEnv {}

impl WinEnv {
    /// 创建等待环境。高精度定时器不可用时自动降级为普通可等待定时器。
    pub fn new() -> Result<Self, WinError> {
        // SAFETY: 未命名对象、默认安全属性；句柄在 Drop 中关闭。
        let high = unsafe {
            CreateWaitableTimerExW(
                None,
                None,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
        };
        let (timer, high_resolution) = match high {
            Ok(handle) if !handle.is_invalid() => (handle, true),
            _ => {
                // SAFETY: 同上，去掉高精度标志重试。
                let handle = unsafe { CreateWaitableTimerExW(None, None, 0, TIMER_ALL_ACCESS) }
                    .map_err(|_| WinError::new("创建等待定时器"))?;
                (handle, false)
            }
        };
        // SAFETY: 自动重置、未触发的未命名事件。
        let cancel_event = unsafe { CreateEventW(None, false, false, None) }
            .map_err(|_| WinError::new("创建取消事件"))?;

        Ok(Self {
            origin: Instant::now(),
            timer,
            cancel_event,
            high_resolution,
        })
    }

    /// 是否拿到了高精度定时器。
    pub fn is_high_resolution(&self) -> bool {
        self.high_resolution
    }

    /// 把取消令牌接到等待环境：令牌被取消时立刻唤醒等待。
    pub fn attach(&self, cancel: &CancelToken) {
        let raw = self.cancel_event.0 as usize;
        cancel.set_waker(move || {
            // SAFETY: 句柄由 WinEnv 持有，在其生命周期内有效。
            unsafe {
                let _ = windows::Win32::System::Threading::SetEvent(HANDLE(
                    raw as *mut core::ffi::c_void,
                ));
            }
        });
    }

    /// 等到绝对时间点（与 `now_us` 同一时基）。
    pub fn sleep_until(&self, deadline_us: u64, cancel: &CancelToken) -> WaitOutcome {
        let now = self.now_us();
        if deadline_us <= now {
            return if cancel.is_cancelled() {
                WaitOutcome::Cancelled
            } else {
                WaitOutcome::Reached
            };
        }
        let delta_us = deadline_us - now;
        // 相对到期时间，单位 100 纳秒；负值表示相对当前时刻。
        let due = -((delta_us as i64).saturating_mul(10));
        // SAFETY: 定时器句柄有效；`due` 指向合法的 i64；没有完成例程与唤醒上下文。
        let armed = unsafe { SetWaitableTimerEx(self.timer, &due, 0, None, None, None, 0) };
        if armed.is_err() {
            return self.sleep_fallback(delta_us, cancel);
        }
        let handles = [self.timer, self.cancel_event];
        // SAFETY: handles 是有效句柄数组，长度由 slice 决定；INFINITE 表示一直等。
        let result = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
        if cancel.is_cancelled() {
            return WaitOutcome::Cancelled;
        }
        if result == WAIT_OBJECT_0 {
            // 定时器到点：再确认一次是否已经被取消。
            return if cancel.is_cancelled() {
                WaitOutcome::Cancelled
            } else {
                WaitOutcome::Reached
            };
        }
        if result == WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
            return WaitOutcome::Cancelled;
        }
        if cancel.is_cancelled() {
            WaitOutcome::Cancelled
        } else {
            WaitOutcome::Reached
        }
    }

    /// 定时器不可用时的降级路径：分段睡眠，每 1 ms 检查一次取消。
    fn sleep_fallback(&self, mut remaining_us: u64, cancel: &CancelToken) -> WaitOutcome {
        while remaining_us > 0 {
            if cancel.is_cancelled() {
                return WaitOutcome::Cancelled;
            }
            let chunk = remaining_us.min(1_000);
            std::thread::sleep(std::time::Duration::from_micros(chunk));
            remaining_us -= chunk;
        }
        if cancel.is_cancelled() {
            WaitOutcome::Cancelled
        } else {
            WaitOutcome::Reached
        }
    }
}

impl Drop for WinEnv {
    fn drop(&mut self) {
        // SAFETY: 两个句柄都由本结构独占，关闭后不再使用。
        unsafe {
            let _ = CloseHandle(self.timer);
            let _ = CloseHandle(self.cancel_event);
        }
    }
}

impl TaskEnv for WinEnv {
    fn now_us(&self) -> u64 {
        self.origin.elapsed().as_micros() as u64
    }

    fn wait_until(&self, deadline_us: u64, cancel: &CancelToken) -> WaitOutcome {
        self.sleep_until(deadline_us, cancel)
    }
}
