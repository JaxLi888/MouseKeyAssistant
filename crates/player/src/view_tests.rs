//! 播放器界面状态映射的回归测试。
//!
//! 这些用例直接对 `State::view()` 断言：主按钮文字、动作、可用性、进度与提示
//! 必须由同一份状态生成，避免再出现“按钮写着开始、实际走停止”这类不一致。

use super::*;
use mka_format::{HotkeySpec, MacroDoc, PlaybackConfig};
use std::time::{Duration, Instant};

fn state_with_package() -> State {
    let mut doc = MacroDoc::empty();
    doc.name = "测试录制".to_string();
    doc.duration_us = 1_000_000;
    doc.client.width_px = 952;
    doc.client.height_px = 666;
    doc.client.dpi = 96;
    let package = PlayerPackage {
        config: PlaybackConfig {
            speed_p: 2,
            speed_q: 1,
            play_count: 3,
            infinite: false,
            play_hotkey: HotkeySpec::new(0x78, 0),
            stop_hotkey: HotkeySpec::new(0x79, mka_format::MOD_CONTROL | mka_format::MOD_ALT),
        },
        doc,
    };
    State {
        package: Some(package),
        target: Some(1234),
        target_title: "演示窗口".to_string(),
        playing: false,
        stopping: false,
        arming: None,
        cancel: None,
        worker: None,
        run_id: 0,
        choose_deadline: None,
        notice: None,
        hotkeys: None,
        emergency_ok: true,
        progress: 0.0,
        progress_text: String::new(),
        outcome: None,
    }
}

#[test]
fn ready_state_offers_start() {
    let view = state_with_package().view(Instant::now());
    assert_eq!(view.phase, "就绪");
    assert!(view.main_enabled);
    assert_eq!(view.main_action, MainAction::Start);
    assert!(view.main_label.contains("开始播放"), "{}", view.main_label);
}

#[test]
fn arming_state_offers_cancel_not_stop() {
    let mut state = state_with_package();
    state.arming = Some(Instant::now() + Duration::from_secs(3));
    let view = state.view(Instant::now());
    assert_eq!(view.phase, "准备播放");
    assert_eq!(view.main_action, MainAction::CancelArming);
    assert!(view.main_label.contains("取消"), "{}", view.main_label);
    assert!(view.main_enabled, "倒计时必须可以取消");
    assert!(view.armed_text.contains("秒后开始"), "{}", view.armed_text);
    assert!(!view.progress_visible);
}

#[test]
fn playing_state_offers_stop_only() {
    let mut state = state_with_package();
    state.playing = true;
    state.progress = 0.42;
    state.progress_text = "第 1 / 3 轮 · 42%".to_string();
    let view = state.view(Instant::now());
    assert_eq!(view.phase, "播放中");
    assert_eq!(view.main_action, MainAction::Stop);
    assert!(view.main_label.contains("停止播放"), "{}", view.main_label);
    assert!(view.progress_visible);
    assert!(view.target_locked);
    assert!(!view.main_label.contains("开始播放"), "播放中不能出现开始");
}

#[test]
fn stopping_state_disables_restart() {
    let mut state = state_with_package();
    state.playing = true;
    state.stopping = true;
    let view = state.view(Instant::now());
    assert_eq!(view.phase, "正在停止");
    assert!(!view.main_enabled, "停止中不得重复启动");
    assert_eq!(view.main_action, MainAction::None);
}

#[test]
fn completed_state_shows_result_and_allows_again() {
    let mut state = state_with_package();
    state.outcome = Some(Outcome::Completed);
    state.progress = 1.0;
    let view = state.view(Instant::now());
    assert_eq!(view.phase, "已完成");
    assert!(view.main_label.contains("再次播放"), "{}", view.main_label);
    assert_eq!(view.main_action, MainAction::Start);
    assert!(!view.notice.contains("正在回放"), "{}", view.notice);
}

#[test]
fn failed_state_shows_reason() {
    let mut state = state_with_package();
    state.outcome = Some(Outcome::Failed("目标窗口已失去焦点".to_string()));
    let view = state.view(Instant::now());
    assert_eq!(view.phase, "出错");
    assert_eq!(view.phase_level, 3);
    assert!(view.notice.contains("失去焦点"), "{}", view.notice);
    assert_eq!(view.notice_level, 2);
}

#[test]
fn missing_emergency_blocks_start() {
    let mut state = state_with_package();
    state.emergency_ok = false;
    let view = state.view(Instant::now());
    assert_eq!(view.phase, "已阻断");
    assert!(!view.main_enabled);
    assert_eq!(view.main_action, MainAction::None);
    assert!(view.hint.contains("紧急停止"), "{}", view.hint);
}

#[test]
fn no_target_prompts_selection() {
    let mut state = state_with_package();
    state.target = None;
    state.target_title.clear();
    let view = state.view(Instant::now());
    assert_eq!(view.phase, "待选择目标");
    assert_eq!(view.main_action, MainAction::ChooseTarget);
    assert!(view.hint.contains("先选择"), "{}", view.hint);
}

#[test]
fn choosing_target_shows_cancel() {
    let mut state = state_with_package();
    state.choose_deadline = Some(Instant::now() + Duration::from_secs(3));
    let view = state.view(Instant::now());
    assert_eq!(view.phase, "选择目标");
    assert_eq!(view.main_action, MainAction::CancelChoose);
}

#[test]
fn no_package_disables_everything() {
    let mut state = state_with_package();
    state.package = None;
    let view = state.view(Instant::now());
    assert_eq!(view.phase, "无数据");
    assert!(!view.main_enabled);
    assert_eq!(view.main_action, MainAction::None);
}
