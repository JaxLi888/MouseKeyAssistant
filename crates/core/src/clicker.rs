use crate::TaskError;
use crate::cancel::CancelToken;
use crate::env::{TaskEnv, TaskTarget, WaitOutcome};
use crate::input::{InjectedInput, InputSink, MouseButton};

/// 连续跳过节拍的上限：超过说明系统调度长期跟不上设定间隔，直接停止而不是空转。
pub const MAX_CONSECUTIVE_SKIPS: u32 = 1000;

/// 连点参数。间隔以相邻两次点击的“开始时间”之差定义。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClickParams {
    pub button: MouseButton,
    pub interval_ms: u64,
}

impl ClickParams {
    /// 自定义间隔允许 0.001–3600.000 秒（1–3600000 毫秒）。
    pub const MIN_INTERVAL_MS: u64 = 1;
    pub const MAX_INTERVAL_MS: u64 = 3_600_000;

    pub fn validate(&self) -> Result<(), TaskError> {
        if !(Self::MIN_INTERVAL_MS..=Self::MAX_INTERVAL_MS).contains(&self.interval_ms) {
            return Err(TaskError::BadParams(format!(
                "间隔 {} 毫秒超出 {}–{} 毫秒",
                self.interval_ms,
                Self::MIN_INTERVAL_MS,
                Self::MAX_INTERVAL_MS
            )));
        }
        Ok(())
    }

    pub fn interval_us(&self) -> u64 {
        self.interval_ms.saturating_mul(1000)
    }
}

/// 连点过程中的统计快照。
#[derive(Clone, Copy, Debug, Default)]
pub struct ClickProgress {
    pub clicks: u64,
    pub skipped_self: u64,
    pub dropped_ticks: u64,
    pub elapsed_us: u64,
}

/// 连点结束统计。
#[derive(Clone, Copy, Debug, Default)]
pub struct ClickReport {
    pub clicks: u64,
    pub skipped_self: u64,
    pub dropped_ticks: u64,
    pub elapsed_us: u64,
    pub cancelled: bool,
}

/// 执行连点。每次点击都跟随鼠标当前位置：不锁定坐标、不移动光标。
///
/// 落后时跳过过期节拍，不集中补点；光标落在本程序窗口上时跳过该次点击。
pub fn run_clicker<F>(
    env: &dyn TaskEnv,
    sink: &mut dyn InputSink,
    target: &dyn TaskTarget,
    params: &ClickParams,
    cancel: &CancelToken,
    mut on_progress: F,
) -> Result<ClickReport, TaskError>
where
    F: FnMut(&ClickProgress),
{
    params.validate()?;
    let interval_us = params.interval_us();
    let start_us = env.now_us();
    let mut report = ClickReport::default();
    let mut tick: u64 = 0;
    let mut consecutive_skips: u32 = 0;
    let mut failure: Option<TaskError> = None;

    loop {
        if cancel.is_cancelled() {
            report.cancelled = true;
            break;
        }
        if let Err(err) = target.verify() {
            failure = Some(TaskError::TargetLost(err));
            break;
        }

        let deadline = start_us.saturating_add(tick.saturating_mul(interval_us));
        if env.wait_until(deadline, cancel) == WaitOutcome::Cancelled {
            report.cancelled = true;
            break;
        }
        let now = env.now_us();
        // 落后超过一个整间隔就跳过过期节拍，避免集中补点。
        let behind = now.saturating_sub(deadline);
        if behind >= interval_us {
            let skip = behind / interval_us;
            report.dropped_ticks = report.dropped_ticks.saturating_add(skip);
            tick = tick.saturating_add(skip);
            consecutive_skips = consecutive_skips.saturating_add(1);
            if consecutive_skips > MAX_CONSECUTIVE_SKIPS {
                failure = Some(TaskError::BadParams(
                    "系统调度持续落后于设定间隔，连点已停止（请调大间隔或降低系统负载）"
                        .to_string(),
                ));
                break;
            }
            continue;
        }
        consecutive_skips = 0;

        if target.cursor_over_self() {
            report.skipped_self = report.skipped_self.saturating_add(1);
        } else if let Err(err) = sink.send(InjectedInput::ButtonDown(params.button)) {
            failure = Some(TaskError::Input(err));
            break;
        } else if let Err(err) = sink.send(InjectedInput::ButtonUp(params.button)) {
            failure = Some(TaskError::Input(err));
            break;
        } else {
            report.clicks = report.clicks.saturating_add(1);
        }

        report.elapsed_us = now.saturating_sub(start_us);
        on_progress(&ClickProgress {
            clicks: report.clicks,
            skipped_self: report.skipped_self,
            dropped_ticks: report.dropped_ticks,
            elapsed_us: report.elapsed_us,
        });

        tick = tick.saturating_add(1);
    }

    let release = sink.release_all();
    if let Some(err) = failure {
        return Err(match release {
            Ok(()) => err,
            Err(release_err) => TaskError::Cleanup(format!(
                "任务失败且释放失败：{release_err}（原始错误：{err}）"
            )),
        });
    }
    if let Err(release_err) = release {
        return Err(TaskError::Cleanup(format!(
            "任务结束但释放按键失败：{release_err}"
        )));
    }
    report.elapsed_us = env.now_us().saturating_sub(start_us);
    Ok(report)
}
