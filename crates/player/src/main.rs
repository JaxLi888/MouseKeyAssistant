//! 独立回放播放器：数据来自自身 PE 资源的固定读取位置，不含录制与导出能力。
//!
//! 双击只打开界面，绝不会自动开始回放。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//!
//! v0.5：所有界面文案由同一个状态快照生成（见 `PlayerView`），不再在多个回调里
//! 各自维护“是否在播放”；主按钮的文案与动作始终一致；倒计时、播放、停止、
//! 完成、失败分别呈现；热键只注册“播放 + 急停”两项。

mod plan;

#[cfg(test)]
mod view_tests;

slint::include_modules!();

use mka_core::{CancelToken, PlaybackParams, Rounds, TaskError};
use mka_format::{BlockedKeys, PLAYER_RESOURCE_NAME, PackageError, PlayerPackage};
use mka_win::{HotkeyAction, HotkeyManager, WinEnv, WinInputSink, WinTarget};
use plan::{StartDecision, StartMode, TargetSize};
use slint::{ComponentHandle, SharedString, TimerMode, Weak};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 本轮回放的结局。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    Completed,
    Stopped,
    Cancelled,
    Failed(String),
}

impl Outcome {
    fn text(&self) -> String {
        match self {
            Outcome::Completed => "播放完成".to_string(),
            Outcome::Stopped => "已停止".to_string(),
            Outcome::Cancelled => "已取消".to_string(),
            Outcome::Failed(err) => format!("播放失败：{err}"),
        }
    }
}

/// 提示级别：0 信息 / 1 提醒 / 2 错误。
type Notice = Option<(String, i32)>;

struct State {
    package: Option<PlayerPackage>,
    target: Option<isize>,
    target_title: String,
    playing: bool,
    stopping: bool,
    arming: Option<Instant>,
    cancel: Option<CancelToken>,
    worker: Option<std::thread::JoinHandle<()>>,
    run_id: u64,
    choose_deadline: Option<Instant>,
    notice: Notice,
    hotkeys: Option<HotkeyManager>,
    emergency_ok: bool,
    progress: f32,
    progress_text: String,
    outcome: Option<Outcome>,
}

/// 由状态生成的界面快照：主按钮文字/动作/可用性、进度、提示、目标可编辑性。
#[derive(Clone, Debug, PartialEq)]
struct PlayerView {
    phase: String,
    phase_level: i32,
    title: String,
    summary: String,
    hint: String,
    target_text: String,
    has_target: bool,
    target_locked: bool,
    target_action: String,
    target_action_enabled: bool,
    main_label: String,
    main_enabled: bool,
    main_primary: bool,
    main_danger: bool,
    main_action: MainAction,
    progress_visible: bool,
    progress: f32,
    progress_text: String,
    notice: String,
    notice_level: i32,
    armed_text: String,
    play_hotkey: String,
    stop_hotkey: String,
    emergency_label: String,
}

/// 主按钮点击后应当执行的动作（与 `main_label` 一一对应）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MainAction {
    None,
    ChooseTarget,
    CancelChoose,
    Start,
    CancelArming,
    Stop,
}

impl State {
    fn view(&self, now: Instant) -> PlayerView {
        let play_hotkey = self
            .hotkeys
            .as_ref()
            .and_then(|m| m.registered_spec(HotkeyAction::TogglePlayback))
            .map(|s| s.display())
            .unwrap_or_else(|| "未注册".to_string());
        let stop_hotkey = self
            .hotkeys
            .as_ref()
            .and_then(|m| m.registered_spec(HotkeyAction::EmergencyStop))
            .map(|s| s.display())
            .unwrap_or_else(|| "未注册".to_string());
        let emergency_label = if self.emergency_ok {
            format!("急停 · {stop_hotkey}")
        } else {
            "急停未注册".to_string()
        };

        let (title, summary) = match &self.package {
            Some(package) => (
                if package.doc.name.is_empty() {
                    "未命名录制".to_string()
                } else {
                    package.doc.name.clone()
                },
                package.summary_text(),
            ),
            None => ("宏回放播放器".to_string(), "没有可回放的数据".to_string()),
        };

        let target_text = if self.target_title.is_empty() {
            "未选择".to_string()
        } else {
            self.target_title.clone()
        };

        let (notice, notice_level) = match &self.notice {
            Some((text, level)) => (text.clone(), *level),
            None => (String::new(), 0),
        };

        // 无数据 / 阻断错误
        if self.package.is_none() {
            return PlayerView {
                phase: "无数据".to_string(),
                phase_level: 3,
                title,
                summary,
                hint: "这个播放器里没有可用的宏数据".to_string(),
                target_text,
                has_target: self.target.is_some(),
                target_locked: false,
                target_action: "选择窗口".to_string(),
                target_action_enabled: false,
                main_label: "无法播放".to_string(),
                main_enabled: false,
                main_primary: false,
                main_danger: false,
                main_action: MainAction::None,
                progress_visible: false,
                progress: 0.0,
                progress_text: String::new(),
                notice,
                notice_level,
                armed_text: String::new(),
                play_hotkey,
                stop_hotkey,
                emergency_label,
            };
        }

        // 急停未注册：禁止开始
        if !self.emergency_ok {
            return PlayerView {
                phase: "已阻断".to_string(),
                phase_level: 3,
                title,
                summary,
                hint: "紧急停止热键没有注册成功，为安全起见不能开始回放".to_string(),
                target_text,
                has_target: self.target.is_some(),
                target_locked: false,
                target_action: "选择窗口".to_string(),
                target_action_enabled: false,
                main_label: "无法播放".to_string(),
                main_enabled: false,
                main_primary: false,
                main_danger: false,
                main_action: MainAction::None,
                progress_visible: false,
                progress: 0.0,
                progress_text: String::new(),
                notice: if notice.is_empty() {
                    "请先在导出时换一个急停热键，或退出占用该热键的程序".to_string()
                } else {
                    notice
                },
                notice_level: 2,
                armed_text: String::new(),
                play_hotkey,
                stop_hotkey,
                emergency_label,
            };
        }

        // 选择目标中
        if let Some(deadline) = self.choose_deadline {
            let left = deadline.saturating_duration_since(now).as_secs_f32();
            return PlayerView {
                phase: "选择目标".to_string(),
                phase_level: 1,
                title,
                summary,
                hint: "3 秒内把目标窗口切到前台，到时自动读取".to_string(),
                target_text,
                has_target: self.target.is_some(),
                target_locked: false,
                target_action: format!("取消（{:.1}）", left.max(0.0)),
                target_action_enabled: true,
                main_label: "取消选择目标".to_string(),
                main_enabled: true,
                main_primary: false,
                main_danger: false,
                main_action: MainAction::CancelChoose,
                progress_visible: false,
                progress: 0.0,
                progress_text: String::new(),
                notice,
                notice_level,
                armed_text: String::new(),
                play_hotkey,
                stop_hotkey,
                emergency_label,
            };
        }

        // 播放中 / 停止中
        if self.playing {
            let (label, enabled, action, danger) = if self.stopping {
                ("正在停止…".to_string(), false, MainAction::None, true)
            } else {
                (
                    format!("停止播放 · {play_hotkey}"),
                    true,
                    MainAction::Stop,
                    true,
                )
            };
            return PlayerView {
                phase: if self.stopping {
                    "正在停止".to_string()
                } else {
                    "播放中".to_string()
                },
                phase_level: 1,
                title,
                summary,
                hint: String::new(),
                target_text,
                has_target: true,
                target_locked: true,
                target_action: "更换".to_string(),
                target_action_enabled: false,
                main_label: label,
                main_enabled: enabled,
                main_primary: false,
                main_danger: danger,
                main_action: action,
                progress_visible: true,
                progress: self.progress,
                progress_text: self.progress_text.clone(),
                notice,
                notice_level,
                armed_text: String::new(),
                play_hotkey,
                stop_hotkey,
                emergency_label,
            };
        }

        // 启动倒计时
        if let Some(deadline) = self.arming {
            let left = deadline.saturating_duration_since(now).as_secs_f32().ceil() as i64;
            return PlayerView {
                phase: "准备播放".to_string(),
                phase_level: 2,
                title,
                summary,
                hint: String::new(),
                target_text: target_text.clone(),
                has_target: true,
                target_locked: true,
                target_action: "更换".to_string(),
                target_action_enabled: false,
                main_label: format!("取消倒计时（{left} 秒）"),
                main_enabled: true,
                main_primary: false,
                main_danger: false,
                main_action: MainAction::CancelArming,
                progress_visible: false,
                progress: 0.0,
                progress_text: String::new(),
                notice,
                notice_level,
                armed_text: format!("{left} 秒后开始 · 请切换到「{target_text}」"),
                play_hotkey,
                stop_hotkey,
                emergency_label,
            };
        }

        // 未选目标
        if self.target.is_none() {
            return PlayerView {
                phase: "待选择目标".to_string(),
                phase_level: 2,
                title,
                summary,
                hint: "先选择要回放的窗口，再开始播放".to_string(),
                target_text,
                has_target: false,
                target_locked: false,
                target_action: "选择窗口".to_string(),
                target_action_enabled: true,
                main_label: "选择目标窗口".to_string(),
                main_enabled: true,
                main_primary: true,
                main_danger: false,
                main_action: MainAction::ChooseTarget,
                progress_visible: false,
                progress: 0.0,
                progress_text: String::new(),
                notice,
                notice_level,
                armed_text: String::new(),
                play_hotkey,
                stop_hotkey,
                emergency_label,
            };
        }

        // 终态 / 就绪
        let (phase, phase_level, label) = match &self.outcome {
            Some(Outcome::Completed) => ("已完成".to_string(), 0, "再次播放"),
            Some(Outcome::Stopped) => ("已停止".to_string(), 0, "再次播放"),
            Some(Outcome::Cancelled) => ("已取消".to_string(), 0, "再次播放"),
            Some(Outcome::Failed(_)) => ("出错".to_string(), 3, "重试播放"),
            None => ("就绪".to_string(), 0, "开始播放"),
        };
        let outcome_notice = match &self.outcome {
            Some(Outcome::Failed(message)) => (message.clone(), 2),
            Some(other) if !other.text().is_empty() && notice.is_empty() => (other.text(), 0),
            _ => (notice, notice_level),
        };
        PlayerView {
            phase,
            phase_level,
            title,
            summary,
            hint: if self.outcome.is_none() {
                "点开始后请切换到目标窗口：按钮启动会先倒计时 3 秒".to_string()
            } else {
                String::new()
            },
            target_text,
            has_target: true,
            target_locked: false,
            target_action: "更换".to_string(),
            target_action_enabled: true,
            main_label: format!("{label} · {play_hotkey}"),
            main_enabled: true,
            main_primary: true,
            main_danger: false,
            main_action: MainAction::Start,
            progress_visible: false,
            progress: match &self.outcome {
                Some(Outcome::Completed) => 1.0,
                _ => 0.0,
            },
            progress_text: String::new(),
            notice: outcome_notice.0,
            notice_level: outcome_notice.1,
            armed_text: String::new(),
            play_hotkey,
            stop_hotkey,
            emergency_label,
        }
    }
}

fn main() -> anyhow::Result<()> {
    let _ = mka_win::init_process();

    let (package, data_error) = load_package();
    let state = Arc::new(Mutex::new(State {
        package,
        target: None,
        target_title: String::new(),
        playing: false,
        stopping: false,
        arming: None,
        cancel: None,
        worker: None,
        run_id: 0,
        choose_deadline: None,
        notice: data_error.map(|text| (text, 2)),
        hotkeys: None,
        emergency_ok: false,
        progress: 0.0,
        progress_text: String::new(),
        outcome: None,
    }));

    register_hotkeys(&state);

    let ui = PlayerWindow::new().map_err(|e| anyhow::anyhow!("创建播放器窗口失败：{e}"))?;
    ui.window()
        .set_size(slint::WindowSize::Logical(slint::LogicalSize::new(
            460.0, 300.0,
        )));
    fill_static_ui(&ui, &state);
    wire_requests(&ui, &state);
    wire_timer(&ui, Arc::clone(&state));
    ui.run()?;

    // 退出：先取消，再在锁外等线程收尾
    let handle = {
        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
        guard.arming = None;
        if let Some(cancel) = &guard.cancel {
            cancel.cancel();
        }
        guard.hotkeys = None;
        guard.worker.take()
    };
    if let Some(worker) = handle {
        let deadline = Instant::now() + Duration::from_millis(1500);
        while !worker.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    Ok(())
}

fn load_package() -> (Option<PlayerPackage>, Option<String>) {
    match mka_win::resource::read_own_resource(PLAYER_RESOURCE_NAME) {
        Ok(None) => (
            None,
            Some("这个播放器里没有宏数据（可能是模板本身），无法回放。".to_string()),
        ),
        Ok(Some(bytes)) => match mka_format::decode_package(&bytes, &BlockedKeys::default()) {
            Ok(package) => (Some(package), None),
            Err(err) => (None, Some(package_error_text(&err))),
        },
        Err(err) => (None, Some(format!("读取内置数据失败：{err}"))),
    }
}

fn package_error_text(err: &PackageError) -> String {
    match err {
        PackageError::BadChecksum => "内置宏数据校验失败（文件已损坏），不能回放。".to_string(),
        PackageError::BadMagic | PackageError::BadVersion(_) => {
            "内置数据格式不受支持，可能来自更新版本的主程序。".to_string()
        }
        other => format!("内置宏数据无效：{other}"),
    }
}

/// 只注册“播放 + 急停”两项；区分内部配置冲突与外部占用。
fn register_hotkeys(state: &Arc<Mutex<State>>) {
    let (play, stop) = {
        let guard = state.lock().unwrap_or_else(|e| e.into_inner());
        match &guard.package {
            Some(package) => (package.config.play_hotkey, package.config.stop_hotkey),
            None => return,
        }
    };

    let entries = match plan::hotkey_entries(play, stop) {
        Ok(entries) => entries,
        Err(message) => {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            guard.notice = Some((format!("{message}；只能用界面按钮操作，且不能开始回放"), 2));
            return;
        }
    };

    let mut manager = match HotkeyManager::start() {
        Ok(manager) => manager,
        Err(err) => {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            guard.notice = Some((
                format!("热键线程启动失败（{err}）：只能用按钮操作，且不能开始回放"),
                2,
            ));
            return;
        }
    };

    let mut notice: Notice = None;
    let mut ok = manager.apply_partial(&entries).is_ok();
    if !ok {
        // 外部占用（多半是主程序还开着）→ 退到备用组合，属于“提醒”而非阻断
        let fallback = [
            (
                HotkeyAction::TogglePlayback,
                mka_format::HotkeySpec::new(0x78, mka_format::MOD_CONTROL | mka_format::MOD_ALT),
            ),
            (
                HotkeyAction::EmergencyStop,
                mka_format::HotkeySpec::new(0x79, mka_format::MOD_CONTROL | mka_format::MOD_ALT),
            ),
        ];
        match manager.apply_partial(&fallback) {
            Ok(()) => {
                ok = true;
                notice = Some((
                    format!(
                        "{} 被其他程序占用，已改用 Ctrl+Alt+F9 播放、Ctrl+Alt+F10 停止",
                        play.display()
                    ),
                    1,
                ));
            }
            Err(err) => {
                notice = Some((
                    format!("热键注册失败（{err}）：只能用界面按钮操作，且不能开始回放"),
                    2,
                ));
            }
        }
    }

    let emergency_ok = ok && manager.is_registered(HotkeyAction::EmergencyStop);
    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
    guard.hotkeys = Some(manager);
    guard.emergency_ok = emergency_ok;
    if let Some((text, level)) = notice {
        guard.notice = Some((text, level));
    }
}

fn fill_static_ui(ui: &PlayerWindow, state: &Arc<Mutex<State>>) {
    let guard = state.lock().unwrap_or_else(|e| e.into_inner());
    let glob = ui.global::<PlayerUi>();
    glob.set_version_text(SharedString::from(format!(
        "v{}",
        env!("CARGO_PKG_VERSION")
    )));
    let view = guard.view(Instant::now());
    apply_view(&glob, &view);
}

fn apply_view(glob: &PlayerUi<'_>, view: &PlayerView) {
    glob.set_title_text(SharedString::from(view.title.clone()));
    glob.set_summary_text(SharedString::from(view.summary.clone()));
    glob.set_phase_text(SharedString::from(view.phase.clone()));
    glob.set_phase_level(view.phase_level);
    glob.set_hint_text(SharedString::from(view.hint.clone()));
    glob.set_target_text(SharedString::from(view.target_text.clone()));
    glob.set_has_target(view.has_target);
    glob.set_target_locked(view.target_locked);
    glob.set_target_action_label(SharedString::from(view.target_action.clone()));
    glob.set_target_action_enabled(view.target_action_enabled);
    glob.set_main_label(SharedString::from(view.main_label.clone()));
    glob.set_main_enabled(view.main_enabled);
    glob.set_main_primary(view.main_primary);
    glob.set_main_danger(view.main_danger);
    glob.set_progress_visible(view.progress_visible);
    glob.set_progress(view.progress);
    glob.set_progress_text(SharedString::from(view.progress_text.clone()));
    glob.set_notice(SharedString::from(view.notice.clone()));
    glob.set_notice_level(view.notice_level);
    glob.set_armed_text(SharedString::from(view.armed_text.clone()));
    glob.set_play_hotkey_text(SharedString::from(view.play_hotkey.clone()));
    glob.set_stop_hotkey_text(SharedString::from(view.stop_hotkey.clone()));
    glob.set_emergency_label(SharedString::from(view.emergency_label.clone()));
}

fn wire_requests(ui: &PlayerWindow, state: &Arc<Mutex<State>>) {
    let weak: Weak<PlayerWindow> = ui.as_weak();
    let state = Arc::clone(state);
    ui.global::<PlayerUi>().on_request(move |action| {
        let Some(_ui) = weak.upgrade() else { return };
        match action.as_str() {
            "choose-target" => toggle_choose_target(&state),
            "main-action" => {
                let action = {
                    let guard = state.lock().unwrap_or_else(|e| e.into_inner());
                    guard.view(Instant::now()).main_action
                };
                match action {
                    MainAction::ChooseTarget | MainAction::CancelChoose => {
                        toggle_choose_target(&state)
                    }
                    MainAction::Start => request_play(&state, StartMode::Button),
                    MainAction::CancelArming => cancel_arming(&state, "已取消倒计时"),
                    MainAction::Stop => stop_play(&state),
                    MainAction::None => {}
                }
            }
            "emergency" => {
                let busy = state
                    .lock()
                    .map(|g| g.playing || g.arming.is_some())
                    .unwrap_or(false);
                if busy {
                    stop_play(&state);
                } else if state
                    .lock()
                    .map(|g| g.choose_deadline.is_some())
                    .unwrap_or(false)
                {
                    cancel_choose(&state, "已取消选择目标");
                } else {
                    set_notice(&state, "当前没有正在运行的回放", 0);
                }
            }
            _ => {}
        }
    });
}

fn set_notice(state: &Arc<Mutex<State>>, message: &str, level: i32) {
    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
    guard.notice = Some((message.to_string(), level));
}

/// 选择目标：开/关 3 秒倒计时。选择与启动两个倒计时互斥。
fn toggle_choose_target(state: &Arc<Mutex<State>>) {
    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
    if guard.choose_deadline.is_some() {
        guard.choose_deadline = None;
        guard.notice = Some(("已取消选择目标".to_string(), 0));
        return;
    }
    if guard.playing {
        guard.notice = Some(("播放中不能更换目标".to_string(), 1));
        return;
    }
    // 与启动倒计时互斥
    guard.arming = None;
    guard.choose_deadline = Some(Instant::now() + Duration::from_secs(3));
    guard.notice = Some((
        "3 秒内把目标窗口切到前台，到时自动读取；再点一次可取消".to_string(),
        0,
    ));
}

fn cancel_choose(state: &Arc<Mutex<State>>, message: &str) {
    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
    guard.choose_deadline = None;
    guard.notice = Some((message.to_string(), 0));
}

fn cancel_arming(state: &Arc<Mutex<State>>, message: &str) {
    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
    if guard.arming.take().is_some() {
        guard.notice = Some((message.to_string(), 0));
        guard.outcome = Some(Outcome::Cancelled);
    }
}

/// 启动入口：一次取快照，锁外做 Win32 查询与开线程。
fn request_play(state: &Arc<Mutex<State>>, mode: StartMode) {
    let (playing, arming, package, target, emergency_ok, target_title) = {
        let guard = state.lock().unwrap_or_else(|e| e.into_inner());
        (
            guard.playing,
            guard.arming.is_some(),
            guard.package.clone(),
            guard.target,
            guard.emergency_ok,
            guard.target_title.clone(),
        )
    };
    if playing {
        stop_play(state);
        return;
    }
    if arming {
        cancel_arming(state, "已取消倒计时");
        return;
    }

    let target_size = target.and_then(|hwnd| {
        mka_win::client_metrics(hwnd).map(|metrics| {
            (
                metrics,
                TargetSize {
                    width: metrics.width,
                    height: metrics.height,
                },
            )
        })
    });
    let doc_client = package
        .as_ref()
        .map(|package| (package.doc.client.width_px, package.doc.client.height_px));
    if let Err(message) = plan::check_ready(
        package.is_some(),
        emergency_ok,
        target_size.map(|(_, size)| size),
        doc_client,
    ) {
        set_notice(state, &message, 2);
        return;
    }

    let (Some(package), Some(hwnd), Some((client, _))) = (package, target, target_size) else {
        set_notice(state, "目标窗口不可用", 2);
        return;
    };

    let in_front = mka_win::window::foreground_raw() == hwnd;
    match plan::decide_start(mode, in_front) {
        StartDecision::Arm => {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            guard.choose_deadline = None;
            guard.arming = Some(Instant::now() + Duration::from_secs(plan::ARM_SECONDS));
            guard.outcome = None;
            guard.progress = 0.0;
            guard.progress_text = "第 1 轮 · 0%".to_string();
            // 倒计时信息由 armed 行呈现，这里不再重复占用提示条
            guard.notice = None;
            let _ = &target_title;
        }
        StartDecision::Start => begin_playback(state, package, hwnd, client),
        StartDecision::Reject { message } => set_notice(state, &message, 1),
    }
}

fn begin_playback(
    state: &Arc<Mutex<State>>,
    package: PlayerPackage,
    target: isize,
    client: mka_win::window::ClientMetrics,
) {
    let cancel = CancelToken::new();
    let run_id = {
        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.playing {
            return;
        }
        guard.run_id = guard.run_id.wrapping_add(1);
        let id = guard.run_id;
        guard.playing = true;
        guard.stopping = false;
        guard.arming = None;
        guard.choose_deadline = None;
        guard.cancel = Some(cancel.clone());
        guard.progress = 0.0;
        guard.progress_text = "第 1 轮 · 0%".to_string();
        guard.outcome = None;
        // 启动后清掉“正在倒计时/请切换窗口”这类运行态提示
        guard.notice = None;
        id
    };

    let params = PlaybackParams {
        speed_p: package.config.speed_p,
        speed_q: package.config.speed_q,
        rounds: if package.config.infinite {
            Rounds::Infinite
        } else {
            Rounds::Finite(package.config.play_count)
        },
    };
    let doc = package.doc.clone();
    let state_thread = Arc::clone(state);
    let cancel_thread = cancel.clone();
    let spawned = std::thread::Builder::new()
        .name("mka-player-run".to_string())
        .spawn(move || {
            let result = (|| -> Result<(), TaskError> {
                let env = WinEnv::new().map_err(|e| TaskError::BadParams(e.to_string()))?;
                env.attach(&cancel_thread);
                let mut sink = WinInputSink::new((client.origin_x, client.origin_y));
                let guard = WinTarget::new(target, client);
                mka_core::run_playback(
                    &env,
                    &mut sink,
                    &guard,
                    &doc,
                    &params,
                    &cancel_thread,
                    |progress| {
                        if let Ok(mut guard) = state_thread.lock()
                            && guard.run_id == run_id
                        {
                            guard.progress = if progress.event_total > 0 {
                                (progress.event_index + 1) as f32 / progress.event_total as f32
                            } else {
                                0.0
                            };
                            guard.progress_text = match progress.total_rounds {
                                Some(total) => format!(
                                    "第 {} / {} 轮 · {:.0}%",
                                    progress.round_index + 1,
                                    total,
                                    guard.progress * 100.0
                                ),
                                None => format!(
                                    "第 {} 轮 / ∞ · {:.0}%",
                                    progress.round_index + 1,
                                    guard.progress * 100.0
                                ),
                            };
                        }
                    },
                )
                .map(|_| ())
            })();

            let mut guard = state_thread.lock().unwrap_or_else(|e| e.into_inner());
            if guard.run_id != run_id {
                return;
            }
            guard.playing = false;
            guard.stopping = false;
            guard.cancel = None;
            guard.worker = None;
            let outcome = match &result {
                Ok(()) => Outcome::Completed,
                Err(TaskError::Cancelled) => Outcome::Stopped,
                Err(err) => Outcome::Failed(format!("{err}")),
            };
            // 终态清除运行态提示，只保留真实结果
            guard.notice = None;
            guard.progress_text = outcome.text();
            if matches!(outcome, Outcome::Failed(_)) {
                guard.progress = 0.0;
            }
            guard.outcome = Some(outcome);
        });

    match spawned {
        Ok(handle) => {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.run_id == run_id {
                guard.worker = Some(handle);
            }
        }
        Err(err) => {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            guard.playing = false;
            guard.cancel = None;
            guard.outcome = Some(Outcome::Failed(format!("无法启动回放线程：{err}")));
            guard.notice = Some((format!("无法启动回放线程：{err}"), 2));
        }
    }
}

fn stop_play(state: &Arc<Mutex<State>>) {
    let cancel = {
        let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.arming.take().is_some() {
            guard.outcome = Some(Outcome::Cancelled);
            guard.notice = Some(("已取消倒计时".to_string(), 0));
            return;
        }
        if !guard.playing {
            return;
        }
        guard.stopping = true;
        guard.cancel.clone()
    };
    if let Some(cancel) = cancel {
        cancel.cancel();
    }
}

fn wire_timer(ui: &PlayerWindow, state: Arc<Mutex<State>>) {
    let weak = ui.as_weak();
    let timer = slint::Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(50), move || {
        let Some(ui) = weak.upgrade() else { return };
        let glob = ui.global::<PlayerUi>();
        let now = Instant::now();

        // 1) 先处理已经收到的热键/急停，再判断倒计时是否到期
        //    （若同一轮里既有“取消”又有“到期”，以取消优先）
        let mut actions: Vec<HotkeyAction> = Vec::new();
        {
            let guard = state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(manager) = &guard.hotkeys {
                let events = manager.events();
                while let Ok(action) = events.try_recv() {
                    actions.push(action);
                }
            }
        }
        let mut cancelled_this_tick = false;
        for action in actions {
            match action {
                HotkeyAction::TogglePlayback => {
                    let (playing, arming) = {
                        let guard = state.lock().unwrap_or_else(|e| e.into_inner());
                        (guard.playing, guard.arming.is_some())
                    };
                    if playing || arming {
                        stop_play(&state);
                        cancelled_this_tick = true;
                    } else {
                        request_play(&state, StartMode::Hotkey);
                    }
                }
                HotkeyAction::EmergencyStop => {
                    let busy = {
                        let guard = state.lock().unwrap_or_else(|e| e.into_inner());
                        guard.playing || guard.arming.is_some() || guard.choose_deadline.is_some()
                    };
                    if busy {
                        stop_play(&state);
                        cancelled_this_tick = true;
                    }
                }
                _ => {}
            }
        }

        // 2) 选择目标倒计时到期
        let choose_due = {
            let guard = state.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .choose_deadline
                .is_some_and(|deadline| now >= deadline)
        };
        if choose_due && !cancelled_this_tick {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            guard.choose_deadline = None;
            drop(guard);
            if let Some(info) = mka_win::foreground_window() {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                if info.pid == std::process::id() {
                    guard.notice = Some(("不能把播放器自己当作目标窗口".to_string(), 1));
                } else {
                    guard.target = Some(info.hwnd);
                    guard.notice = Some((format!("已选择目标窗口：{}", info.title), 0));
                    guard.target_title = info.title;
                }
            }
        }

        // 3) 启动倒计时到期（若本轮已收到取消则不执行）
        let arm_due = {
            let guard = state.lock().unwrap_or_else(|e| e.into_inner());
            guard.arming.is_some_and(|deadline| now >= deadline)
        };
        if arm_due && !cancelled_this_tick {
            // 先清掉倒计时，再走“到期重校验”路径
            {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.arming = None;
            }
            request_play(&state, StartMode::AfterArm);
        }

        // 4) 刷新界面
        let view = {
            let guard = state.lock().unwrap_or_else(|e| e.into_inner());
            guard.view(now)
        };
        apply_view(&glob, &view);
    });
    // 定时器交给 Slint 事件循环持有
    std::mem::forget(timer);
}
