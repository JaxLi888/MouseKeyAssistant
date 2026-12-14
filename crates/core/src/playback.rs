use crate::TaskError;
use crate::cancel::CancelToken;
use crate::env::{TaskEnv, TaskTarget, WaitOutcome};
use crate::input::{InjectedInput, InputSink};
use mka_format::{EventKind, MacroDoc};

/// 循环方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rounds {
    /// 总播放次数（含首轮），1..=999999。
    Finite(u32),
    Infinite,
}

/// 回放参数。倍率用分数 `p/q` 表示，`0.5×` 是 `1/2`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackParams {
    pub speed_p: u32,
    pub speed_q: u32,
    pub rounds: Rounds,
}

impl PlaybackParams {
    pub const MAX_SPEED: u32 = 100;
    pub const MAX_ROUNDS: u32 = 999_999;

    pub fn speed_ratio(&self) -> f64 {
        if self.speed_p == 0 || self.speed_q == 0 {
            return 0.0;
        }
        f64::from(self.speed_p) / f64::from(self.speed_q)
    }

    pub fn validate(&self) -> Result<(), TaskError> {
        if self.speed_p == 0 || self.speed_q == 0 {
            return Err(TaskError::BadParams("倍率分子或分母为 0".to_string()));
        }
        let ratio = self.speed_ratio();
        if !ratio.is_finite() || ratio <= 0.0 || ratio > f64::from(Self::MAX_SPEED) {
            return Err(TaskError::BadParams(format!(
                "倍率 {ratio} 超出允许范围 0.5–{}",
                Self::MAX_SPEED
            )));
        }
        if let Rounds::Finite(n) = self.rounds {
            if !(1..=Self::MAX_ROUNDS).contains(&n) {
                return Err(TaskError::BadParams(format!(
                    "总播放次数 {n} 超出 1–{}",
                    Self::MAX_ROUNDS
                )));
            }
        }
        Ok(())
    }
}

/// 把微秒偏移按倍率换算：`floor(t * q / p)`，用 128 位中间值避免溢出。
pub fn scaled_deadline_us(offset_us: u128, speed_p: u32, speed_q: u32) -> u64 {
    let numerator = offset_us.saturating_mul(u128::from(speed_q));
    let denom = u128::from(speed_p.max(1));
    let scaled = numerator / denom;
    u64::try_from(scaled).unwrap_or(u64::MAX)
}

/// 回放进度快照。
#[derive(Clone, Copy, Debug, Default)]
pub struct PlaybackProgress {
    pub round_index: u32,
    pub total_rounds: Option<u32>,
    pub event_index: usize,
    pub event_total: usize,
    pub planned_us: u64,
    pub actual_us: u64,
    pub lagging: bool,
}

/// 回放结果。
#[derive(Clone, Copy, Debug, Default)]
pub struct PlaybackReport {
    pub rounds_completed: u32,
    pub events_sent: u64,
    pub planned_us: u64,
    pub actual_us: u64,
    pub max_lag_us: u64,
    pub cancelled: bool,
    pub throttled: bool,
}

/// 落后超过该阈值就标记“严重落后”，界面提示实际时长被拉长。
pub const LAG_WARN_US: u64 = 50_000;
/// 无限循环下，单轮换算后短于该值时强制加的最小间隔，避免空转。
pub const MIN_ROUND_WAIT_US: u64 = 5_000;

fn to_input(kind: &EventKind) -> Option<InjectedInput> {
    match kind {
        EventKind::Move { x, y } => Some(InjectedInput::Move { x: *x, y: *y }),
        EventKind::ButtonDown { button, .. } => Some(InjectedInput::ButtonDown(*button)),
        EventKind::ButtonUp { button, .. } => Some(InjectedInput::ButtonUp(*button)),
        EventKind::Wheel { axis, delta, .. } => Some(InjectedInput::Wheel {
            axis: *axis,
            delta: *delta,
        }),
        EventKind::KeyDown {
            scan_code,
            extended,
            ..
        } => Some(InjectedInput::KeyDown {
            scan_code: *scan_code,
            extended: *extended,
        }),
        EventKind::KeyUp {
            scan_code,
            extended,
        } => Some(InjectedInput::KeyUp {
            scan_code: *scan_code,
            extended: *extended,
        }),
    }
}

/// 执行回放。
///
/// 第 `k` 轮（从 0 起）事件 `t` 的计划偏移为 `floor((k * duration_us + t) * q / p)` 微秒。
/// 迟到时不颠倒事件、不丢按键，只拉长实际时长；每轮末都等待到本轮结束时间。
pub fn run_playback<F>(
    env: &dyn TaskEnv,
    sink: &mut dyn InputSink,
    target: &dyn TaskTarget,
    doc: &MacroDoc,
    params: &PlaybackParams,
    cancel: &CancelToken,
    mut on_progress: F,
) -> Result<PlaybackReport, TaskError>
where
    F: FnMut(&PlaybackProgress),
{
    params.validate()?;
    if doc.events.is_empty() {
        return Err(TaskError::BadParams("空文档不能播放".to_string()));
    }
    if doc.duration_us == 0 {
        return Err(TaskError::BadParams("零时长文档不能播放".to_string()));
    }

    let total_rounds = match params.rounds {
        Rounds::Finite(n) => Some(n),
        Rounds::Infinite => None,
    };
    let start_us = env.now_us();
    let mut report = PlaybackReport::default();
    let duration = u128::from(doc.duration_us);
    let event_total = doc.events.len();
    let mut failure: Option<TaskError> = None;
    let mut round: u32 = 0;

    'rounds: loop {
        if total_rounds.is_some_and(|total| round >= total) {
            break;
        }
        if cancel.is_cancelled() {
            report.cancelled = true;
            break;
        }
        let round_base = u128::from(round).saturating_mul(duration);

        for (index, event) in doc.events.iter().enumerate() {
            if cancel.is_cancelled() {
                report.cancelled = true;
                break 'rounds;
            }
            if let Err(err) = target.verify() {
                failure = Some(TaskError::TargetLost(err));
                break 'rounds;
            }

            let offset = round_base.saturating_add(u128::from(event.t_us));
            let planned = scaled_deadline_us(offset, params.speed_p, params.speed_q);
            let deadline = start_us.saturating_add(planned);
            if env.wait_until(deadline, cancel) == WaitOutcome::Cancelled {
                report.cancelled = true;
                break 'rounds;
            }
            let now = env.now_us();
            let lag = now.saturating_sub(deadline);
            if lag > report.max_lag_us {
                report.max_lag_us = lag;
            }

            if let Some(input) = to_input(&event.kind)
                && let Err(err) = sink.send(input)
            {
                failure = Some(TaskError::Input(err));
                break 'rounds;
            }
            report.events_sent = report.events_sent.saturating_add(1);

            on_progress(&PlaybackProgress {
                round_index: round,
                total_rounds,
                event_index: index,
                event_total,
                planned_us: planned,
                actual_us: now.saturating_sub(start_us),
                lagging: lag >= LAG_WARN_US,
            });
        }

        // 末轮结束也要等待对应的轮次时长。
        let round_end = scaled_deadline_us(
            round_base.saturating_add(duration),
            params.speed_p,
            params.speed_q,
        );
        let round_deadline = start_us.saturating_add(round_end);
        if env.wait_until(round_deadline, cancel) == WaitOutcome::Cancelled {
            report.cancelled = true;
            break;
        }
        report.rounds_completed = round.saturating_add(1);
        report.planned_us = round_end;

        // 无限循环且换算后几乎零等待时限制负载。
        let scaled_round_us = round_end.saturating_sub(scaled_deadline_us(
            round_base,
            params.speed_p,
            params.speed_q,
        ));
        let is_last = total_rounds.is_some_and(|total| round + 1 >= total);
        if total_rounds.is_none() && scaled_round_us < MIN_ROUND_WAIT_US {
            report.throttled = true;
            let extra = round_deadline.saturating_add(MIN_ROUND_WAIT_US);
            if env.wait_until(extra, cancel) == WaitOutcome::Cancelled {
                report.cancelled = true;
                break;
            }
            report.planned_us = report.planned_us.saturating_add(MIN_ROUND_WAIT_US);
        }
        if is_last {
            break;
        }
        round = round.saturating_add(1);
    }

    let release = sink.release_all();
    if let Some(err) = failure {
        return Err(match release {
            Ok(()) => err,
            Err(release_err) => TaskError::Cleanup(format!(
                "回放失败且释放失败：{release_err}（原始错误：{err}）"
            )),
        });
    }
    if let Err(release_err) = release {
        return Err(TaskError::Cleanup(format!(
            "回放结束但释放按键失败：{release_err}"
        )));
    }
    report.actual_us = env.now_us().saturating_sub(start_us);
    Ok(report)
}
