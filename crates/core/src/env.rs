use crate::cancel::CancelToken;
use crate::input::TargetLost;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// 单调时钟，单位微秒，起点由实现决定（同一进程内单调不减）。
pub trait Clock: Send + Sync {
    fn now_us(&self) -> u64;
}

/// 可取消的绝对截止时间等待。
pub trait WaitUntil: Send + Sync {
    /// 等到 `deadline_us`（与 `Clock::now_us` 同一时基）或取消。
    fn wait_until(&self, deadline_us: u64, cancel: &CancelToken) -> WaitOutcome;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitOutcome {
    Reached,
    Cancelled,
}

/// 任务执行环境：时钟 + 等待能力。
pub trait TaskEnv: Send + Sync {
    fn now_us(&self) -> u64;
    fn wait_until(&self, deadline_us: u64, cancel: &CancelToken) -> WaitOutcome;
}

/// 录制/回放的目标窗口保护。
pub trait TaskTarget: Send + Sync {
    /// 每次发送输入前检查：前台是否仍是目标、尺寸/DPI 是否变化、是否进入敏感输入。
    fn verify(&self) -> Result<(), TargetLost>;

    /// 连点保护：当前光标是否落在本程序自己的窗口上。
    fn cursor_over_self(&self) -> bool;
}

/// 一个“什么都不拦”的目标，供测试和无需窗口的连点使用。
pub struct UnguardedTarget;

impl TaskTarget for UnguardedTarget {
    fn verify(&self) -> Result<(), TargetLost> {
        Ok(())
    }

    fn cursor_over_self(&self) -> bool {
        false
    }
}

/// 真实单调时钟。
pub struct MonoClock {
    start: Instant,
}

impl MonoClock {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl Default for MonoClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for MonoClock {
    fn now_us(&self) -> u64 {
        self.start.elapsed().as_micros() as u64
    }
}

/// 虚拟时钟：等待立即推进时间，用于确定性的单元测试。
///
/// `hold_us` 用来模拟“实际落后于计划”：每次等待都额外前进这么多时间。
pub struct VirtualClock {
    now_us: AtomicU64,
    hold_us: AtomicU64,
    waits: Mutex<Vec<(u64, WaitOutcome)>>,
}

impl VirtualClock {
    pub fn new() -> Self {
        Self {
            now_us: AtomicU64::new(0),
            hold_us: AtomicU64::new(0),
            waits: Mutex::new(Vec::new()),
        }
    }

    pub fn with_lag(lag_us: u64) -> Self {
        let clock = Self::new();
        clock.hold_us.store(lag_us, Ordering::SeqCst);
        clock
    }

    pub fn set_now(&self, now_us: u64) {
        self.now_us.store(now_us, Ordering::SeqCst);
    }

    pub fn advance(&self, delta_us: u64) {
        self.now_us.fetch_add(delta_us, Ordering::SeqCst);
    }

    pub fn wait_log(&self) -> Vec<(u64, WaitOutcome)> {
        self.waits.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Default for VirtualClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for VirtualClock {
    fn now_us(&self) -> u64 {
        self.now_us.load(Ordering::SeqCst)
    }
}

impl WaitUntil for VirtualClock {
    fn wait_until(&self, deadline_us: u64, cancel: &CancelToken) -> WaitOutcome {
        if cancel.is_cancelled() {
            self.waits
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((deadline_us, WaitOutcome::Cancelled));
            return WaitOutcome::Cancelled;
        }
        let hold = self.hold_us.load(Ordering::SeqCst);
        let current = self.now_us.load(Ordering::SeqCst);
        // 只有在确实需要等待时才叠加调度抖动；已经过期的时间点不再额外滞后。
        if deadline_us > current {
            let target = deadline_us.saturating_add(hold);
            self.now_us.store(target, Ordering::SeqCst);
        }
        self.waits
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((deadline_us, WaitOutcome::Reached));
        WaitOutcome::Reached
    }
}

impl TaskEnv for VirtualClock {
    fn now_us(&self) -> u64 {
        Clock::now_us(self)
    }

    fn wait_until(&self, deadline_us: u64, cancel: &CancelToken) -> WaitOutcome {
        WaitUntil::wait_until(self, deadline_us, cancel)
    }
}

/// 把 `Clock` + `WaitUntil` 组合成一个 `TaskEnv`。
pub struct CombinedEnv<C, W> {
    pub clock: C,
    pub waiter: W,
}

impl<C: Clock, W: WaitUntil> TaskEnv for CombinedEnv<C, W> {
    fn now_us(&self) -> u64 {
        self.clock.now_us()
    }

    fn wait_until(&self, deadline_us: u64, cancel: &CancelToken) -> WaitOutcome {
        self.waiter.wait_until(deadline_us, cancel)
    }
}
