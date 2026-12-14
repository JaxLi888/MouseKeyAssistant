pub use mka_format::MouseButton;
use mka_format::WheelAxis;

/// 要注入到系统的一次输入。坐标是客户区相对坐标，由平台接收器转换。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InjectedInput {
    /// 移动光标到客户区坐标。
    Move {
        x: i32,
        y: i32,
    },
    /// 在当前位置按下（不移动光标）。
    ButtonDown(MouseButton),
    /// 在当前位置释放。
    ButtonUp(MouseButton),
    /// 滚轮，`delta` 为原始增量。
    Wheel {
        axis: WheelAxis,
        delta: i32,
    },
    KeyDown {
        scan_code: u16,
        extended: bool,
    },
    KeyUp {
        scan_code: u16,
        extended: bool,
    },
}

/// 平台输入接收器。实现负责：坐标转换、按下集合跟踪与清理。
pub trait InputSink {
    fn send(&mut self, input: InjectedInput) -> Result<(), InputError>;

    /// 释放本任务自己按下、但还没释放的按键。由任务在收尾时统一调用。
    fn release_all(&mut self) -> Result<(), InputError>;
}

/// 输入发送失败的原因。
#[derive(Debug, thiserror::Error)]
pub enum InputError {
    /// 系统拒绝发送（例如被 UIPI 拦下）。
    #[error("系统拒绝发送输入（可能权限不足或被目标窗口拒绝）")]
    Rejected,
    /// 平台调用失败，附带 Win32 错误码。
    #[error("发送输入失败：{0}")]
    Platform(String),
    /// 释放清理失败。
    #[error("释放按键失败：{0}")]
    ReleaseFailed(String),
}

/// 目标窗口保护失败的原因。全部会导致任务取消并清理。
#[derive(Debug, thiserror::Error)]
pub enum TargetLost {
    #[error("目标窗口失去焦点")]
    FocusLost,
    #[error("目标窗口已关闭")]
    Closed,
    #[error("目标窗口已进入敏感输入区域")]
    SensitiveInput,
    #[error("目标窗口尺寸已从 {width0}×{height0} 变为 {width}×{height}")]
    SizeChanged {
        width0: u32,
        height0: u32,
        width: u32,
        height: u32,
    },
    #[error("目标窗口 DPI 已从 {dpi0} 变为 {dpi}")]
    DpiChanged { dpi0: u32, dpi: u32 },
    #[error("客户区原点已离开虚拟桌面范围")]
    OutsideDesktop,
}

/// 内存接收器，用于测试与“只统计不注入”的场景。
#[derive(Default, Debug)]
pub struct MemorySink {
    pub sent: Vec<InjectedInput>,
    pub released: Vec<InjectedInput>,
    pub fail_after: Option<usize>,
}

impl MemorySink {
    pub fn new() -> Self {
        Self::default()
    }
}

impl InputSink for MemorySink {
    fn send(&mut self, input: InjectedInput) -> Result<(), InputError> {
        if let Some(limit) = self.fail_after {
            if self.sent.len() >= limit {
                return Err(InputError::Rejected);
            }
        }
        self.sent.push(input);
        Ok(())
    }

    fn release_all(&mut self) -> Result<(), InputError> {
        self.released.push(InjectedInput::KeyUp {
            scan_code: 0,
            extended: false,
        });
        Ok(())
    }
}
