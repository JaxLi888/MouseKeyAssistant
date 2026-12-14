use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

type Waker = Box<dyn Fn() + Send + Sync>;

/// 取消标记。可唤醒正在等待的线程：平台层在任务开始前注册唤醒回调（例如 `SetEvent`）。
#[derive(Clone, Default)]
pub struct CancelToken {
    flag: Arc<AtomicBool>,
    waker: Arc<Mutex<Option<Waker>>>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    /// 设置取消标记并唤醒等待者。可重复调用。
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
        let guard = self.waker.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(wake) = guard.as_ref() {
            wake();
        }
    }

    /// 注册唤醒回调，覆盖旧值。
    pub fn set_waker<F>(&self, waker: F)
    where
        F: Fn() + Send + Sync + 'static,
    {
        let mut guard = self.waker.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(Box::new(waker));
    }

    /// 清除唤醒回调与标记，用于复用同一个令牌做下一轮任务（一般不需要）。
    pub fn reset(&self) {
        self.flag.store(false, Ordering::SeqCst);
        let mut guard = self.waker.lock().unwrap_or_else(|e| e.into_inner());
        *guard = None;
    }
}

impl std::fmt::Debug for CancelToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CancelToken(cancelled={})", self.is_cancelled())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn cancel_notifies_waker_once() {
        let token = CancelToken::new();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits2 = Arc::clone(&hits);
        token.set_waker(move || {
            hits2.fetch_add(1, Ordering::SeqCst);
        });
        assert!(!token.is_cancelled());
        token.cancel();
        assert!(token.is_cancelled());
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }
}
