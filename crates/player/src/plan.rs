//! 播放器的纯决策逻辑（不碰 Win32、不碰界面），便于单元测试。
//!
//! v0.4.1 修复：原来这些判断直接写在 `start_play` 里，既容易重复加锁，
//! 也没法测。抽出来以后，“能不能开始”“要不要倒计时”都是可测的纯函数。

use mka_format::HotkeySpec;
use mka_win::HotkeyAction;

/// 按钮启动时给用户的倒计时时长（秒）。
pub const ARM_SECONDS: u64 = 3;

/// 目标窗口的客户区尺寸。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetSize {
    pub width: u32,
    pub height: u32,
}

/// 触发播放的来源。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartMode {
    /// 点了界面上的“开始播放”按钮：必须先倒计时，好让用户切到目标窗口。
    Button,
    /// 按了播放热键：目标应已在前台，直接开。
    Hotkey,
    /// 倒计时结束：重新校验后开或拒。
    AfterArm,
}

/// 启动前的结论。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartDecision {
    Start,
    Arm,
    Reject { message: String },
}

/// 播放器自己的两项热键。
///
/// 独立播放器只需要“播放 + 急停”。这里显式拒绝二者相同（导出配置冲突），
/// 而不是像 v0.4 那样为了凑满四个功能去填重复值、最后被整组校验挡下。
pub fn hotkey_entries(
    play: HotkeySpec,
    stop: HotkeySpec,
) -> Result<[(HotkeyAction, HotkeySpec); 2], String> {
    if play == stop {
        return Err(format!(
            "播放与停止用了同一个热键 {}：这是导出时的配置冲突，播放器无法注册",
            play.display()
        ));
    }
    Ok([
        (HotkeyAction::TogglePlayback, play),
        (HotkeyAction::EmergencyStop, stop),
    ])
}

/// 资源与目标的前置校验（不含前台判定）。
///
/// 返回 `Err(消息)` 表示不能开始；这些消息直接展示给用户。
pub fn check_ready(
    has_package: bool,
    emergency_ok: bool,
    target: Option<TargetSize>,
    doc_client: Option<(u32, u32)>,
) -> Result<(), String> {
    if !has_package {
        return Err("这个播放器里没有宏数据，无法回放".to_string());
    }
    // 任务书要求：没有有效急停键就不允许启动任务。
    if !emergency_ok {
        return Err("紧急停止热键没有注册成功，为安全起见不能开始回放".to_string());
    }
    let Some(target) = target else {
        return Err("请先选择目标窗口".to_string());
    };
    let Some((width, height)) = doc_client else {
        return Err("播放器数据缺少客户区尺寸，无法校验目标窗口".to_string());
    };
    if target.width != width || target.height != height {
        return Err(format!(
            "目标客户区是 {}×{}，与录制时的 {}×{} 不一致：为安全起见拒绝回放",
            target.width, target.height, width, height
        ));
    }
    Ok(())
}

/// 根据来源与“目标是否已在前台”决定下一步。
pub fn decide_start(mode: StartMode, target_in_front: bool) -> StartDecision {
    match mode {
        // 按钮启动时播放器自己就是前台窗口，必须给用户切换的机会。
        StartMode::Button => StartDecision::Arm,
        StartMode::Hotkey => {
            if target_in_front {
                StartDecision::Start
            } else {
                StartDecision::Reject {
                    message: "请先把目标窗口切到前台，再按播放热键".to_string(),
                }
            }
        }
        StartMode::AfterArm => {
            if target_in_front {
                StartDecision::Start
            } else {
                StartDecision::Reject {
                    message: format!("{ARM_SECONDS} 秒倒计时结束时目标窗口仍不在前台，已取消回放"),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mka_format::{MOD_ALT, MOD_CONTROL};

    fn play() -> HotkeySpec {
        HotkeySpec::new(0x78, 0) // F9
    }

    fn stop() -> HotkeySpec {
        HotkeySpec::new(0x79, MOD_CONTROL | MOD_ALT) // Ctrl+Alt+F10
    }

    #[test]
    fn only_two_entries_are_registered() {
        // 回归：v0.4 把 clicker/record 也填进去导致整组校验失败。
        let entries = hotkey_entries(play(), stop()).expect("播放 + 急停应当合法");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].0, HotkeyAction::TogglePlayback);
        assert_eq!(entries[1].0, HotkeyAction::EmergencyStop);
        assert!(
            !entries
                .iter()
                .any(|(a, _)| *a == HotkeyAction::ToggleClicker || *a == HotkeyAction::ToggleRecord)
        );
    }

    #[test]
    fn duplicate_play_and_stop_is_reported_as_config_conflict() {
        let err = hotkey_entries(play(), play()).unwrap_err();
        assert!(err.contains("配置冲突"), "{err}");
    }

    #[test]
    fn cannot_start_without_emergency_hotkey() {
        let err = check_ready(
            true,
            false,
            Some(TargetSize {
                width: 800,
                height: 600,
            }),
            Some((800, 600)),
        )
        .unwrap_err();
        assert!(err.contains("紧急停止"), "{err}");
    }

    #[test]
    fn cannot_start_without_target_or_after_target_closed() {
        let none = check_ready(true, true, None, Some((800, 600))).unwrap_err();
        assert!(none.contains("请先选择目标窗口"), "{none}");
        // 目标被关闭：调用方拿不到尺寸 → 传 None（等价于“窗口已关闭”）
        let closed = check_ready(
            true,
            true,
            Some(TargetSize {
                width: 800,
                height: 600,
            }),
            None,
        )
        .unwrap_err();
        assert!(closed.contains("缺少客户区尺寸"), "{closed}");
    }

    #[test]
    fn size_mismatch_is_rejected() {
        let err = check_ready(
            true,
            true,
            Some(TargetSize {
                width: 1024,
                height: 768,
            }),
            Some((800, 600)),
        )
        .unwrap_err();
        assert!(err.contains("不一致"), "{err}");
    }

    #[test]
    fn button_start_always_arms_a_countdown() {
        assert_eq!(decide_start(StartMode::Button, false), StartDecision::Arm);
        assert_eq!(decide_start(StartMode::Button, true), StartDecision::Arm);
    }

    #[test]
    fn hotkey_start_requires_target_in_front() {
        assert_eq!(decide_start(StartMode::Hotkey, true), StartDecision::Start);
        assert!(matches!(
            decide_start(StartMode::Hotkey, false),
            StartDecision::Reject { .. }
        ));
    }

    #[test]
    fn after_arm_revalidates_foreground() {
        assert_eq!(
            decide_start(StartMode::AfterArm, true),
            StartDecision::Start
        );
        assert!(matches!(
            decide_start(StartMode::AfterArm, false),
            StartDecision::Reject { .. }
        ));
    }
}
