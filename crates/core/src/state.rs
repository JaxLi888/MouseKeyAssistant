/// 当前占用协调器的任务类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskKind {
    Clicker,
    Recorder,
    Playback,
}

impl TaskKind {
    pub const fn chinese(self) -> &'static str {
        match self {
            TaskKind::Clicker => "连点",
            TaskKind::Recorder => "录制",
            TaskKind::Playback => "回放",
        }
    }
}

/// 协调器状态机：`Idle → Arming → Clicking/Recording/Playing → Stopping → Idle`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskState {
    Idle,
    Arming(TaskKind),
    Clicking,
    Recording,
    Playing,
    Stopping,
}

impl TaskState {
    pub const fn is_busy(self) -> bool {
        !matches!(self, TaskState::Idle)
    }

    pub const fn kind(self) -> Option<TaskKind> {
        match self {
            TaskState::Idle => None,
            TaskState::Arming(kind) => Some(kind),
            TaskState::Clicking => Some(TaskKind::Clicker),
            TaskState::Recording => Some(TaskKind::Recorder),
            TaskState::Playing => Some(TaskKind::Playback),
            TaskState::Stopping => None,
        }
    }

    pub const fn chinese(self) -> &'static str {
        match self {
            TaskState::Idle => "就绪",
            TaskState::Arming(_) => "等待启动",
            TaskState::Clicking => "连点中",
            TaskState::Recording => "录制中",
            TaskState::Playing => "播放中",
            TaskState::Stopping => "正在停止",
        }
    }
}
