//! 核心层：不依赖 Slint 与 Win32，可用虚拟时钟与内存接收器测试。

pub mod cancel;
pub mod clicker;
pub mod env;
pub mod input;
pub mod playback;
pub mod record;
pub mod state;

pub use cancel::CancelToken;
pub use clicker::{ClickParams, ClickProgress, ClickReport, run_clicker};
pub use env::{Clock, TaskEnv, TaskTarget, WaitOutcome, WaitUntil};
pub use input::{InjectedInput, InputError, InputSink, MouseButton, TargetLost};
pub use playback::{
    PlaybackParams, PlaybackProgress, PlaybackReport, Rounds, run_playback, scaled_deadline_us,
};
pub use record::{RecordError, RecordLimits, RecordSession};
pub use state::{TaskKind, TaskState};

/// 任务级错误。取消是正常路径，用独立变体表达。
#[derive(Debug, thiserror::Error)]
pub enum TaskError {
    #[error("已取消")]
    Cancelled,
    #[error("目标窗口失效：{0}")]
    TargetLost(#[from] TargetLost),
    #[error("输入发送失败：{0}")]
    Input(#[from] InputError),
    #[error("参数非法：{0}")]
    BadParams(String),
    #[error("清理失败：{0}")]
    Cleanup(String),
}
