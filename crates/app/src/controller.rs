//! 协调器：独占状态，界面只发命令、只读快照。
//!
//! 线程边界：
//! - 界面线程：Slint 事件循环 + 定时拉取快照 + 原生文件对话框；
//! - 协调线程（本模块的 `Engine`）：状态机、录制会话、文件读写、导出调度；
//! - 工作线程：连点 / 回放，各自持有一个 `CancelToken` 和 `WinEnv`。

use crossbeam_channel::{Receiver, Sender, unbounded};
use mka_core::{
    CancelToken, ClickParams, ClickReport, PlaybackParams, PlaybackReport, Rounds, TaskError,
    TaskKind, TaskState,
};
use mka_format::{ClientGeom, DesktopGeom, EventKind, MacroDoc, MouseButton};
use mka_win::{
    HotkeyAction, HotkeyManager, HotkeySet, RawEvent, Recorder, WinEnv, WinInputSink, WinTarget,
};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::settings::Settings;

/// 界面快照。全部是纯数据，可跨线程传递。
#[derive(Clone, Default)]
pub struct View {
    pub status: String,
    pub notice: String,
    pub notice_error: bool,
    pub busy: bool,
    /// 0 就绪 / 1 运行中 / 2 提醒 / 3 错误（界面用它决定状态点颜色与文案层级）
    pub status_level: i32,
    /// 0 无任务 / 1 连点 / 2 录制 / 3 播放
    pub task_kind: i32,
    /// 底栏中部：当前任务可用的热键（空串表示不显示）
    pub current_task_hotkey: String,
    /// 0 信息 / 1 提醒（琥珀）/ 2 错误
    pub notice_level: i32,
    pub version_text: String,
    pub theme_mode: i32,
    // 连点
    pub interval_hint: String,
    pub rate_hint: String,
    pub custom_error: String,
    pub clicker_running: bool,
    pub clicker_arming: bool,
    pub clicker_count: u64,
    pub clicker_elapsed_us: u64,
    pub clicker_hotkey: String,
    pub clicker_button_label: String,
    pub clicker_note: String,
    // 文档
    pub file_name: String,
    pub doc_path: String,
    pub dirty: bool,
    pub has_document: bool,
    pub doc_summary: String,
    pub doc_meta: String,
    pub first_action_hint: String,
    pub doc: Arc<MacroDoc>,
    pub doc_version: u64,
    // 目标
    pub target_name: String,
    pub has_target: bool,
    pub target_invalid: bool,
    // 播放
    pub can_play: bool,
    pub playing: bool,
    pub progress_text: String,
    pub round_progress: f32,
    pub progress_visible: bool,
    pub current_speed: String,
    pub speed_error: String,
    pub count_error: String,
    pub playback_button_label: String,
    // 录制
    pub recording: bool,
    pub record_timer: String,
    pub record_count_text: String,
    pub record_button_label: String,
    // 其它
    pub hotkey_summary: String,
    pub hk_clicker_text: String,
    pub hk_record_text: String,
    pub hk_playback_text: String,
    pub hk_emergency_text: String,
    pub export_enabled: bool,
    pub export_note: String,
    pub export_template_info: String,
    pub export_detail: String,
    pub export_busy: bool,
    pub export_summary: String,
    pub export_speed_now: String,
    pub template_bytes: usize,
}

/// 连点界面参数。
#[derive(Clone, Copy, Debug)]
pub struct ClickUi {
    pub button: u8,
    pub mode: u8,
    pub custom_ms: u64,
    pub custom_valid: bool,
}

/// 播放界面参数。
#[derive(Clone, Copy, Debug)]
pub struct PlayUi {
    pub speed_p: u32,
    pub speed_q: u32,
    pub loop_enabled: bool,
    pub play_count: u32,
    pub infinite: bool,
}

/// 导出请求（界面收集好后一次提交）。
#[derive(Clone, Debug)]
pub struct ExportRequest {
    pub path: PathBuf,
    pub speed_p: u32,
    pub speed_q: u32,
    pub play_count: u32,
    pub infinite: bool,
    pub play_hotkey: mka_format::HotkeySpec,
    pub stop_hotkey: mka_format::HotkeySpec,
}

/// 设置对话框应用后的完整设置。
#[derive(Clone, Debug)]
pub struct AppliedSettings {
    pub hotkeys: HotkeySet,
    pub theme: u8,
    pub click_button: u8,
    pub click_mode: u8,
    pub custom_interval_ms: u64,
    pub target: Option<isize>,
}

/// 发给协调器的命令。
pub enum Command {
    Ui(String),
    UpdateClicker {
        button: u8,
        mode: u8,
        custom_text: String,
    },
    UpdatePlayback(PlayUi),
    StartClicker,
    StartPlay,
    StopTask,
    EmergencyStop,
    OpenFile(PathBuf),
    SaveTo(Option<PathBuf>),
    ApplySettings(Box<AppliedSettings>),

    ExportStart(Box<ExportRequest>),
    ClickerDone {
        run: u64,
        result: Result<ClickReport, TaskError>,
    },
    PlaybackDone {
        run: u64,
        result: Result<PlaybackReport, TaskError>,
    },
    ExportDone {
        run: u64,
        result: Result<mka_export::ExportReport, String>,
    },
    Shutdown,
}

/// 界面动作名，与 Slint 里的字符串一一对应。
pub mod actions {
    pub const START_CLICKER: &str = "start-clicker";
    pub const STOP_TASK: &str = "stop-task";
    pub const EMERGENCY_STOP: &str = "emergency-stop";
    pub const CLICK_PARAMS: &str = "click-params";
    pub const OPEN_FILE: &str = "open-file";
    pub const SAVE_FILE: &str = "save-file";
    pub const SAVE_AS: &str = "save-as";
    pub const START_RECORD: &str = "start-record";
    pub const STOP_RECORD: &str = "stop-record";
    pub const START_PLAY: &str = "start-play";

    pub const CHOOSE_TARGET: &str = "choose-target";
    pub const OPEN_SETTINGS: &str = "open-settings";
    pub const SETTINGS_APPLY: &str = "settings-apply";
    pub const SETTINGS_CLOSE: &str = "settings-close";
    pub const SETTINGS_RESET: &str = "settings-reset";
    pub const OPEN_EXPORT: &str = "open-export";
    pub const EXPORT_CLOSE: &str = "export-close";
    pub const EXPORT_START: &str = "export-start";

    pub const EXPORT_BROWSE: &str = "export-browse";
}

/// 协调器句柄（界面线程持有）。
pub struct Controller {
    pub view: Arc<Mutex<View>>,
    tx: Sender<Command>,
    join: Option<JoinHandle<()>>,
}

impl Controller {
    pub fn start(settings: Settings, initial_notice: Option<String>) -> Self {
        let view = Arc::new(Mutex::new(View::default()));
        let (tx, rx) = unbounded();
        let engine = Engine::new(Arc::clone(&view), tx.clone(), rx, settings, initial_notice);
        let join = std::thread::Builder::new()
            .name("mka-engine".to_string())
            .spawn(move || engine.run())
            .ok();
        Self { view, tx, join }
    }

    pub fn send(&self, command: Command) {
        let _ = self.tx.send(command);
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// 解析自定义间隔文本：十进制定点、最多三位小数、1–3600000 毫秒。
pub fn parse_interval_ms(text: &str) -> Result<u64, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("不能为空".to_string());
    }
    if trimmed.starts_with('-') {
        return Err("不能是负数".to_string());
    }
    let (int_part, frac_part) = match trimmed.split_once('.') {
        Some((a, b)) => (a, b),
        None => (trimmed, ""),
    };
    if int_part.is_empty() && frac_part.is_empty() {
        return Err("不是有效数字".to_string());
    }
    if !int_part.chars().all(|c| c.is_ascii_digit())
        || !frac_part.chars().all(|c| c.is_ascii_digit())
    {
        return Err("只能输入数字和小数点".to_string());
    }
    if frac_part.len() > 3 {
        return Err("最多三位小数".to_string());
    }
    let int_value: u64 = if int_part.is_empty() {
        0
    } else {
        int_part.parse().map_err(|_| "数值过大".to_string())?
    };
    let mut frac_value: u64 = 0;
    let mut digits: u32 = 0;
    for ch in frac_part.chars() {
        frac_value = frac_value * 10 + u64::from(ch as u8 - b'0');
        digits += 1;
    }
    let frac_ms = match digits {
        0 => 0,
        1 => frac_value * 100,
        2 => frac_value * 10,
        _ => frac_value,
    };
    let ms = int_value
        .checked_mul(1000)
        .and_then(|v| v.checked_add(frac_ms))
        .ok_or_else(|| "数值过大".to_string())?;
    if ms == 0 {
        return Err("必须大于 0".to_string());
    }
    if ms > 3_600_000 {
        return Err("不能超过 3600.000 秒".to_string());
    }
    Ok(ms)
}

/// 毫秒 → 三位小数的秒文本。
pub fn format_seconds(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

/// 解析自定义倍率文本（1–100 的整数）。
pub fn parse_speed(text: &str) -> Result<u32, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("不能为空".to_string());
    }
    if !trimmed.chars().all(|c| c.is_ascii_digit()) {
        return Err("自定义倍率必须是 1–100 的整数".to_string());
    }
    let value: u32 = trimmed.parse().map_err(|_| "数值过大".to_string())?;
    if !(1..=100).contains(&value) {
        return Err("自定义倍率必须是 1–100 的整数".to_string());
    }
    Ok(value)
}

/// 解析播放次数文本（1–999999）。
pub fn parse_count(text: &str) -> Result<u32, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("不能为空".to_string());
    }
    if !trimmed.chars().all(|c| c.is_ascii_digit()) {
        return Err("总播放次数必须是 1–999999 的整数".to_string());
    }
    let value: u32 = trimmed.parse().map_err(|_| "数值过大".to_string())?;
    if !(1..=999_999).contains(&value) {
        return Err("总播放次数必须在 1–999999 之间".to_string());
    }
    Ok(value)
}

struct Engine {
    view: Arc<Mutex<View>>,
    tx: Sender<Command>,
    rx: Receiver<Command>,
    settings: Settings,
    doc: Arc<MacroDoc>,
    doc_version: u64,
    doc_path: Option<PathBuf>,
    dirty: bool,
    state: TaskState,
    run_id: u64,
    cancel: Option<CancelToken>,
    worker: Option<JoinHandle<()>>,
    arming: Option<(TaskKind, Instant)>,
    recorder: Option<Recorder>,
    session: Option<mka_core::RecordSession>,
    target_hwnd: Option<isize>,
    target_name: String,
    click: ClickUi,
    play: PlayUi,
    hotkeys: Option<HotkeyManager>,
    /// 四个热键是否全部注册成功。
    hotkeys_full: bool,
    /// 紧急停止键是否可用：不可用时禁止启动任何任务。
    emergency_ok: bool,

    notice: Option<(String, bool)>,
    pending_stop_reason: Option<mka_win::hook::StopReason>,
    choose_target_deadline: Option<Instant>,
    /// 本次录制里因坐标越界被忽略的事件数（会在停止时提示）。
    dropped_out_of_bounds: u64,
    /// 提醒级提示的到期时间：这段时间内提示条显示为琥珀色，之后降为普通信息色。
    notice_warn_until: Option<Instant>,
    export_busy: bool,
    doc_name: String,
    subscriber_hotkeys: HotkeySet,
}

impl Engine {
    fn new(
        view: Arc<Mutex<View>>,
        tx: Sender<Command>,
        rx: Receiver<Command>,
        settings: Settings,
        initial_notice: Option<String>,
    ) -> Self {
        let click = ClickUi {
            button: settings.click_button,
            mode: settings.click_mode,
            custom_ms: settings.custom_interval_ms,
            custom_valid: true,
        };
        let play = PlayUi {
            speed_p: settings.speed_p,
            speed_q: settings.speed_q,
            loop_enabled: settings.loop_enabled,
            play_count: settings.play_count,
            infinite: settings.infinite,
        };
        let subscriber_hotkeys: HotkeySet = settings.hotkeys.into();
        let mut engine = Self {
            view,
            tx,
            rx,
            settings,
            doc: Arc::new(MacroDoc::empty()),
            doc_version: 0,
            doc_path: None,
            dirty: false,
            state: TaskState::Idle,
            run_id: 1,
            cancel: None,
            worker: None,
            arming: None,
            recorder: None,
            session: None,
            target_hwnd: None,
            target_name: String::new(),
            click,
            play,
            hotkeys: None,
            hotkeys_full: false,
            emergency_ok: false,

            notice: initial_notice.filter(|s| !s.is_empty()).map(|t| (t, true)),
            pending_stop_reason: None,
            choose_target_deadline: None,
            dropped_out_of_bounds: 0,
            notice_warn_until: None,
            export_busy: false,
            doc_name: String::new(),
            subscriber_hotkeys,
        };
        engine.start_hotkeys();
        engine
    }

    fn start_hotkeys(&mut self) {
        let mut manager = match HotkeyManager::start() {
            Ok(manager) => manager,
            Err(err) => {
                self.notice = Some((
                    format!("全局热键线程启动失败（{err}）：没有急停键，禁止启动任务"),
                    true,
                ));
                return;
            }
        };
        match manager.apply(self.subscriber_hotkeys) {
            Ok(()) => {
                self.hotkeys_full = true;
                self.emergency_ok = true;
                self.hotkeys = Some(manager);
            }
            Err(err) => {
                // 整组回滚后只保留急停：急停可用才允许启动任务。
                let emergency = self.subscriber_hotkeys.emergency;
                match manager.apply_emergency_only(emergency) {
                    Ok(()) => {
                        self.emergency_ok = true;
                        self.notice = Some((
                            format!(
                                "部分热键被占用（{err}）：当前只有急停 {} 可用，任务请用按钮启动",
                                emergency.display()
                            ),
                            false,
                        ));
                        self.notice_warn_until = Some(Instant::now() + Duration::from_secs(8));
                    }
                    Err(err2) => {
                        self.notice = Some((
                            format!(
                                "热键全部不可用（{err} / {err2}）：没有有效急停键，禁止启动任务"
                            ),
                            true,
                        ));
                    }
                }
                self.hotkeys = Some(manager);
            }
        }
    }

    /// 没有可用急停键时禁止启动任何任务。
    fn require_emergency(&mut self) -> bool {
        if self.emergency_ok {
            return true;
        }
        self.notice = Some((
            "紧急停止键没有注册成功，为安全起见禁止启动任务：请先在“设置”里换一个急停热键"
                .to_string(),
            true,
        ));
        false
    }

    fn run(mut self) {
        loop {
            let wait = if self.state == TaskState::Idle {
                Duration::from_millis(40)
            } else {
                Duration::from_millis(10)
            };
            match self.rx.recv_timeout(wait) {
                Ok(Command::Shutdown) => break,
                Ok(command) => self.handle(command),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            }
            let mut pending: Vec<HotkeyAction> = Vec::new();
            if let Some(manager) = &self.hotkeys {
                let events = manager.events();
                while let Ok(action) = events.try_recv() {
                    pending.push(action);
                }
            }
            for action in pending {
                self.handle_hotkey(action);
            }
            self.pump_recording();
            self.pump_arming();
            self.pump_choose_target();
            self.pump_worker();
            self.publish();
        }
        if self.recorder.is_some() {
            self.stop_recording();
        }
        self.stop_all();
        self.hotkeys = None;
        if let Err(err) = self.settings.save() {
            eprintln!("保存设置失败：{err}");
        }
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Ui(action) => self.handle_action(&action),
            Command::UpdateClicker {
                button,
                mode,
                custom_text,
            } => {
                self.click.button = button;
                self.click.mode = mode;
                match parse_interval_ms(&custom_text) {
                    Ok(ms) => {
                        self.click.custom_ms = ms;
                        self.click.custom_valid = true;
                        self.settings.custom_interval_ms = ms;
                    }
                    Err(_) => self.click.custom_valid = false,
                }
            }
            Command::UpdatePlayback(play) => {
                self.play = play;
                self.apply_play_to_settings();
            }
            Command::StartClicker => self.start_clicker(),
            Command::StartPlay => self.start_play(),
            Command::StopTask => self.stop_all(),
            Command::EmergencyStop => {
                self.stop_all();
                if self.recorder.is_some() {
                    self.stop_recording();
                }
                self.notice = Some(("紧急停止：任务已停止并清理".to_string(), false));
            }
            Command::OpenFile(path) => self.open_file(path),
            Command::SaveTo(path) => self.save_file(path),
            Command::ApplySettings(applied) => self.apply_settings(*applied),

            Command::ExportStart(request) => self.start_export(*request),
            Command::ClickerDone { run, result } => {
                if run == self.run_id {
                    self.finish_task(result.map(|_| ()));
                }
            }
            Command::PlaybackDone { run, result } => {
                if run == self.run_id {
                    self.finish_task(result.map(|_| ()));
                }
            }
            Command::ExportDone { run, result } => {
                if run == self.run_id {
                    self.export_busy = false;
                    match result {
                        Ok(report) => {
                            self.notice = Some((
                                format!(
                                    "已导出 {}（{} 字节，宏数据 {} 字节）",
                                    report.path.display(),
                                    report.file_bytes,
                                    report.payload_bytes
                                ),
                                false,
                            ));
                        }
                        Err(message) => {
                            self.notice = Some((format!("导出失败：{message}"), true));
                        }
                    }
                }
            }
            Command::Shutdown => {}
        }
    }

    fn handle_action(&mut self, action: &str) {
        match action {
            actions::START_CLICKER => self.start_clicker(),
            actions::STOP_TASK => self.stop_all(),
            actions::START_RECORD => {
                debug_log("start_recording 来源 = 界面动作");
                self.start_recording(false)
            }
            actions::STOP_RECORD => self.stop_recording(),
            actions::START_PLAY => self.start_play(),
            actions::CHOOSE_TARGET => {
                self.choose_target_deadline = Some(Instant::now() + Duration::from_secs(3));
                self.notice = Some((
                    "3 秒内把目标窗口切到前台，到时自动读取当前前台窗口".to_string(),
                    false,
                ));
            }
            _ => {}
        }
    }

    fn handle_hotkey(&mut self, action: HotkeyAction) {
        debug_log(&format!("热键 {action:?} 当前状态 {:?}", self.state));
        // 不做时间窗口去重：连点/录制的启停是同一个热键，去重会吞掉“刚启动就停止”
        // 这类合法操作，紧急停止更不能被过滤。长按重复由注册时的 MOD_NOREPEAT 抑制。
        match action {
            HotkeyAction::ToggleClicker => match self.state {
                TaskState::Clicking | TaskState::Arming(TaskKind::Clicker) => self.stop_all(),
                TaskState::Idle => self.start_clicker_immediate(),
                _ => {
                    self.notice = Some((
                        format!("{}正在运行，连点热键已忽略", self.state.chinese()),
                        true,
                    ));
                }
            },
            HotkeyAction::ToggleRecord => match self.state {
                TaskState::Recording => self.stop_recording(),
                TaskState::Idle => self.start_recording(true),
                _ => {
                    self.notice = Some((
                        format!("{}正在运行，录制热键已忽略", self.state.chinese()),
                        true,
                    ));
                }
            },
            HotkeyAction::TogglePlayback => match self.state {
                TaskState::Playing => self.stop_all(),
                TaskState::Idle => self.start_play(),
                _ => {
                    self.notice = Some((
                        format!("{}正在运行，播放热键已忽略", self.state.chinese()),
                        true,
                    ));
                }
            },
            HotkeyAction::EmergencyStop => {
                debug_log("EMERGENCY_RECEIVED");
                if self.recorder.is_some() {
                    self.stop_recording();
                }
                self.stop_all();
                debug_log("CLEANUP_DONE");
                debug_log(&format!("EMERGENCY_DELTA_US {}", mka_win::monotonic_us()));
                self.notice = Some(("紧急停止：任务已停止并清理".to_string(), false));
            }
        }
    }

    // ── 连点 ──
    fn click_params(&self) -> Result<ClickParams, String> {
        let interval_ms = match self.click.mode {
            0 => 100,
            1 => 10,
            _ => {
                if !self.click.custom_valid {
                    return Err("自定义间隔无效，无法启动".to_string());
                }
                self.click.custom_ms
            }
        };
        let button = match self.click.button {
            1 => MouseButton::Middle,
            2 => MouseButton::Right,
            _ => MouseButton::Left,
        };
        let params = ClickParams {
            button,
            interval_ms,
        };
        params
            .validate()
            .map_err(|err| err.to_string())
            .map(|_| params)
    }

    fn start_clicker(&mut self) {
        if !self.require_emergency() {
            return;
        }
        if self.state != TaskState::Idle {
            self.notice = Some(("已有任务在运行".to_string(), true));
            return;
        }
        if let Err(message) = self.click_params() {
            self.notice = Some((message, true));
            return;
        }
        self.state = TaskState::Arming(TaskKind::Clicker);
        self.arming = Some((TaskKind::Clicker, Instant::now() + Duration::from_secs(2)));
        self.notice = Some((
            "2 秒后开始连点：请把指针移到目标位置（按“停止”可取消）".to_string(),
            false,
        ));
    }

    fn start_clicker_immediate(&mut self) {
        if !self.require_emergency() {
            return;
        }
        if self.state != TaskState::Idle {
            return;
        }
        match self.click_params() {
            Ok(params) => self.spawn_clicker(params),
            Err(message) => self.notice = Some((message, true)),
        }
    }

    fn spawn_clicker(&mut self, params: ClickParams) {
        if self.worker.is_some() {
            self.notice = Some(("上一个任务还在退出，请稍后重试".to_string(), true));
            self.state = TaskState::Idle;
            return;
        }
        let run = self.next_run();
        let cancel = CancelToken::new();
        self.cancel = Some(cancel.clone());
        self.state = TaskState::Clicking;
        {
            let mut view = self.view.lock().unwrap_or_else(|e| e.into_inner());
            view.clicker_count = 0;
            view.clicker_elapsed_us = 0;
        }
        let view = Arc::clone(&self.view);
        let tx = self.tx.clone();
        let start = Instant::now();
        self.worker = std::thread::Builder::new()
            .name("mka-clicker".to_string())
            .spawn(move || {
                let result = match WinEnv::new() {
                    Ok(env) => {
                        env.attach(&cancel);
                        let mut sink = WinInputSink::new((0, 0));
                        let guard = CursorGuard;
                        mka_core::run_clicker(
                            &env,
                            &mut sink,
                            &guard,
                            &params,
                            &cancel,
                            |progress| {
                                let elapsed = start.elapsed().as_micros() as u64;
                                if let Ok(mut view) = view.lock() {
                                    view.clicker_count = progress.clicks;
                                    view.clicker_elapsed_us = elapsed;
                                }
                            },
                        )
                    }
                    Err(err) => Err(TaskError::BadParams(err.to_string())),
                };
                match &result {
                    Ok(report) => debug_log(&format!(
                        "连点结束 clicks={} skipped_self={} dropped={} elapsed={}us",
                        report.clicks, report.skipped_self, report.dropped_ticks, report.elapsed_us
                    )),
                    Err(err) => debug_log(&format!("连点失败 {err}")),
                }
                let _ = tx.send(Command::ClickerDone { run, result });
            })
            .ok();
    }

    // ── 回放 ──
    fn play_params(&self) -> Result<PlaybackParams, String> {
        let rounds = if !self.play.loop_enabled {
            Rounds::Finite(1)
        } else if self.play.infinite {
            Rounds::Infinite
        } else {
            Rounds::Finite(self.play.play_count)
        };
        let params = PlaybackParams {
            speed_p: self.play.speed_p,
            speed_q: self.play.speed_q,
            rounds,
        };
        params
            .validate()
            .map_err(|err| err.to_string())
            .map(|_| params)
    }

    fn start_play(&mut self) {
        if !self.require_emergency() {
            return;
        }
        if self.state != TaskState::Idle {
            self.notice = Some(("已有任务在运行".to_string(), true));
            return;
        }
        let Some(hwnd) = self.target_hwnd else {
            self.notice = Some(("请先选择目标窗口".to_string(), true));
            return;
        };
        if self.doc.events.is_empty() {
            self.notice = Some(("空文档不能播放".to_string(), true));
            return;
        }
        if self.doc.duration_us == 0 {
            self.notice = Some(("零时长文档不能播放".to_string(), true));
            return;
        }
        let params = match self.play_params() {
            Ok(params) => params,
            Err(message) => {
                self.notice = Some((message, true));
                return;
            }
        };
        let Some(client) = mka_win::client_metrics(hwnd) else {
            self.notice = Some(("目标窗口已关闭".to_string(), true));
            return;
        };
        if client.width != self.doc.client.width_px || client.height != self.doc.client.height_px {
            self.notice = Some((
                format!(
                    "目标客户区已从 {}×{} 变为 {}×{}：为安全起见拒绝回放，请恢复窗口尺寸或重新录制",
                    self.doc.client.width_px,
                    self.doc.client.height_px,
                    client.width,
                    client.height
                ),
                true,
            ));
            return;
        }
        #[cfg(feature = "test-hooks")]
        let skip_target_check = std::env::var_os("MKA_SKIP_TARGET_CHECK").is_some();
        #[cfg(not(feature = "test-hooks"))]
        let skip_target_check = false;

        if mka_win::window::foreground_raw() != hwnd && !skip_target_check {
            self.notice = Some(("请先把目标窗口切到前台再开始播放".to_string(), true));
            return;
        }

        if self.worker.is_some() {
            self.notice = Some(("上一个任务还在退出，请稍后重试".to_string(), true));
            return;
        }
        debug_log(&format!(
            "开始回放 target={hwnd} origin=({},{}) client={}x{} fg={} speed={}/{} rounds={:?}",
            client.origin_x,
            client.origin_y,
            client.width,
            client.height,
            mka_win::window::foreground_raw(),
            params.speed_p,
            params.speed_q,
            params.rounds
        ));
        let run = self.next_run();
        let cancel = CancelToken::new();
        self.cancel = Some(cancel.clone());
        self.state = TaskState::Playing;
        let view = Arc::clone(&self.view);
        let tx = self.tx.clone();
        let doc = Arc::clone(&self.doc);
        self.worker = std::thread::Builder::new()
            .name("mka-player".to_string())
            .spawn(move || {
                let result = match WinEnv::new() {
                    Ok(env) => {
                        env.attach(&cancel);
                        let mut sink = WinInputSink::new((client.origin_x, client.origin_y));
                        let target = WinTarget::new(hwnd, client);
                        debug_log("回放工作线程启动");
                        mka_core::run_playback(
                            &env,
                            &mut sink,
                            &target,
                            doc.as_ref(),
                            &params,
                            &cancel,
                            |progress| {
                                if let Ok(mut view) = view.lock() {
                                    view.playing = true;
                                    view.round_progress = if progress.event_total > 0 {
                                        (progress.event_index + 1) as f32
                                            / progress.event_total as f32
                                    } else {
                                        0.0
                                    };
                                    view.progress_text = match progress.total_rounds {
                                        Some(total) => format!(
                                            "第 {} / {} 轮",
                                            progress.round_index + 1,
                                            total
                                        ),
                                        None => {
                                            format!("第 {} 轮 / ∞", progress.round_index + 1)
                                        }
                                    };
                                }
                            },
                        )
                    }
                    Err(err) => Err(TaskError::BadParams(err.to_string())),
                };
                match &result {
                    Ok(report) => debug_log(&format!(
                        "回放结束 sent={} rounds={} planned={}us actual={}us",
                        report.events_sent,
                        report.rounds_completed,
                        report.planned_us,
                        report.actual_us
                    )),
                    Err(err) => debug_log(&format!("回放失败 {err}")),
                }
                let _ = tx.send(Command::PlaybackDone { run, result });
            })
            .ok();
    }

    // ── 录制 ──
    fn start_recording(&mut self, from_hotkey: bool) {
        debug_log(&format!("start_recording 来源 hotkey={from_hotkey}"));
        if !self.require_emergency() {
            return;
        }
        if self.state != TaskState::Idle {
            self.notice = Some(("已有任务在运行".to_string(), true));
            return;
        }
        if from_hotkey {
            let Some(info) = mka_win::foreground_window() else {
                self.notice = Some(("没有可录制的前台窗口".to_string(), true));
                return;
            };
            if info.pid == std::process::id() {
                self.notice = Some(("不能录制本程序自己的窗口".to_string(), true));
                return;
            }
            self.target_hwnd = Some(info.hwnd);
            self.target_name = info.title.clone();
        }
        let Some(hwnd) = self.target_hwnd else {
            self.notice = Some(("请先选择目标窗口再录制".to_string(), true));
            return;
        };
        if mka_win::window_info(hwnd).is_none() {
            self.notice = Some(("目标窗口已关闭，请重新选择".to_string(), true));
            return;
        }
        self.state = TaskState::Arming(TaskKind::Recorder);
        self.arming = Some((
            TaskKind::Recorder,
            Instant::now() + Duration::from_millis(120),
        ));
        self.notice = Some((
            "等待目标窗口获得焦点，目标就绪后开始计时录制".to_string(),
            false,
        ));
    }

    fn begin_recording(&mut self) {
        let Some(hwnd) = self.target_hwnd else {
            self.state = TaskState::Idle;
            return;
        };
        if mka_win::window::foreground_raw() != hwnd {
            // 目标还没获得焦点：继续等待，不进入录制状态。
            self.arming = Some((
                TaskKind::Recorder,
                Instant::now() + Duration::from_millis(120),
            ));
            return;
        }
        let Some(client) = mka_win::client_metrics(hwnd) else {
            self.notice = Some(("目标窗口已关闭".to_string(), true));
            self.state = TaskState::Idle;
            return;
        };
        let excluded: Vec<(u16, bool)> = self
            .hotkeys
            .as_ref()
            .map(|manager| {
                manager
                    .current()
                    .blocked_keys()
                    .iter()
                    .map(|k| (k.scan_code, k.extended))
                    .collect()
            })
            .unwrap_or_default();
        debug_log(&format!(
            "开始录制 target={hwnd} client={}x{} dpi={} excluded={excluded:?}",
            client.width, client.height, client.dpi
        ));
        match mka_win::hook::start(hwnd, excluded) {
            Ok(recorder) => {
                let (dx, dy, dw, dh) = mka_win::desktop_bounds();
                let desktop = DesktopGeom {
                    x: dx,
                    y: dy,
                    width_px: dw,
                    height_px: dh,
                };
                self.session = Some(mka_core::RecordSession::new(
                    now_us(),
                    ClientGeom {
                        width_px: client.width,
                        height_px: client.height,
                        dpi: client.dpi,
                    },
                    desktop,
                    mka_core::RecordLimits::default(),
                ));
                self.recorder = Some(recorder);
                self.dropped_out_of_bounds = 0;
                self.state = TaskState::Recording;
                self.notice = Some((format!("正在录制 → {}", self.target_name), false));
            }
            Err(err) => {
                self.state = TaskState::Idle;
                self.notice = Some((format!("无法开始录制：{err}"), true));
            }
        }
    }

    fn pump_recording(&mut self) {
        let Some(recorder) = &self.recorder else {
            return;
        };
        let mut batch: Vec<RawEvent> = Vec::new();
        {
            let events = recorder.events();
            while let Ok(event) = events.try_recv() {
                batch.push(event);
                if batch.len() >= 512 {
                    break;
                }
            }
        }
        if batch.is_empty() {
            return;
        }
        let client = self.target_hwnd.and_then(mka_win::client_metrics);
        let mut stop_reason: Option<mka_win::hook::StopReason> = None;
        for event in batch {
            match event {
                RawEvent::Stopped(reason) => {
                    stop_reason = Some(reason);
                    break;
                }
                other => {
                    debug_log(&format!("收到原始事件 {other:?}"));
                    if raw_to_kind(&other, client).is_none() {
                        // 只有“带坐标的按键/滚轮”越界才算忽略；移动已经夹紧不会丢弃。
                        if !matches!(other, RawEvent::Move { .. } | RawEvent::Stopped(_)) {
                            self.dropped_out_of_bounds =
                                self.dropped_out_of_bounds.saturating_add(1);
                        }
                    }
                    // 时间戳来自钩子线程，不受这里抽包延迟影响。
                    let at_us = raw_event_time_us(&other);
                    if let Some(session) = &mut self.session
                        && let Some(kind) = raw_to_kind(&other, client)
                        && let Err(err) = session.push(at_us, kind)
                    {
                        self.notice = Some((err.to_string(), true));
                        stop_reason = Some(mka_win::hook::StopReason::Stopped);
                        break;
                    }
                }
            }
        }
        if let Some(reason) = stop_reason {
            self.pending_stop_reason = Some(reason);
            self.stop_recording();
        }
    }

    fn stop_recording(&mut self) {
        debug_log(&format!(
            "停止录制：recorder={} session={}",
            self.recorder.is_some(),
            self.session.as_ref().map(|s| s.event_count()).unwrap_or(0)
        ));
        let Some(recorder) = self.recorder.take() else {
            return;
        };
        let reason = recorder.stop();
        let Some(session) = self.session.take() else {
            self.state = TaskState::Idle;
            return;
        };
        let (doc, appended) = session.finish(now_us());
        if doc.events.is_empty() {
            self.notice = Some((
                "这次录制没有任何有效事件，当前文档保持不变".to_string(),
                true,
            ));
            self.state = TaskState::Idle;
            return;
        }
        self.doc = Arc::new(doc);
        self.doc_version += 1;
        self.dirty = true;
        if self.doc_name.is_empty() {
            self.doc_name = "未命名".to_string();
        }
        self.state = TaskState::Idle;
        let external = self.pending_stop_reason.take();
        let dropped = self.dropped_out_of_bounds;
        if dropped > 0 {
            // 越界事件没有被“夹”到边缘，直接丢弃，避免回放点到目标窗口边缘的其他控件。
            self.notice = Some((
                format!(
                    "录制完成：有 {dropped} 个操作发生在目标客户区之外，已忽略（不会在回放时点到窗口边缘）{}",
                    if appended {
                        "；停止时仍按下的按键已在文档尾部补齐释放"
                    } else {
                        ""
                    }
                ),
                false,
            ));
        } else if appended {
            self.notice = Some((
                "录制停止时仍有按下的按键：已在文档尾部补齐释放事件（不会额外发送按键）"
                    .to_string(),
                false,
            ));
        } else if let Some(reason) = external {
            if reason != mka_win::hook::StopReason::Stopped {
                self.notice = Some((reason.message(), true));
            }
        } else if reason != mka_win::hook::StopReason::Stopped {
            self.notice = Some((reason.message(), true));
        } else {
            self.notice = Some(("录制完成，尚未保存".to_string(), false));
        }
    }

    // ── 目标窗口 ──
    fn confirm_target_from_foreground(&mut self) {
        let Some(info) = mka_win::foreground_window() else {
            self.notice = Some(("没有检测到前台窗口".to_string(), true));
            return;
        };
        if info.pid == std::process::id() {
            self.notice = Some(("不能选择本程序自己的窗口".to_string(), true));
            return;
        }
        self.target_hwnd = Some(info.hwnd);
        self.target_name = info.title;
        self.notice = Some((format!("已选择目标窗口：{}", self.target_name), false));
    }

    // ── 文件 ──
    fn open_file(&mut self, path: PathBuf) {
        if !self.ensure_idle_for_documents("打开文件") {
            return;
        }
        let blocked = self
            .hotkeys
            .as_ref()
            .map(|manager| manager.current().blocked_keys())
            .unwrap_or_default();
        match mka_format::load_path(&path, &blocked) {
            Ok(doc) => {
                self.doc = Arc::new(doc);
                self.doc_version += 1;
                self.doc_name = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "未命名".to_string());
                self.doc_path = Some(path.clone());
                self.dirty = false;
                self.notice = Some((format!("已打开 {}", path.display()), false));
            }
            Err(err) => {
                self.notice = Some((format!("打开失败：{err}（当前文档保持不变）"), true));
            }
        }
    }

    fn save_file(&mut self, path: Option<PathBuf>) {
        if !self.ensure_idle_for_documents("保存") {
            return;
        }
        let target = path.or_else(|| self.doc_path.clone());
        let Some(path) = target else {
            self.notice = Some(("请选择保存位置".to_string(), true));
            return;
        };
        let text = match mka_format::to_json_pretty(&self.doc) {
            Ok(text) => text,
            Err(err) => {
                self.notice = Some((format!("序列化失败：{err}"), true));
                return;
            }
        };
        match mka_format::write_atomic(&path, text.as_bytes()) {
            Ok(()) => {
                self.doc_name = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "未命名".to_string());
                self.doc_path = Some(path.clone());
                self.dirty = false;
                self.notice = Some((format!("已保存 {}", path.display()), false));
            }
            Err(err) => {
                self.notice = Some((format!("保存失败：{err}（当前文档未丢失）"), true));
            }
        }
    }

    // ── 设置 ──
    fn apply_settings(&mut self, applied: AppliedSettings) {
        let current = self
            .hotkeys
            .as_ref()
            .map(|manager| manager.current())
            .unwrap_or(self.subscriber_hotkeys);
        if applied.hotkeys != current {
            let mut applied_ok = false;
            if let Some(manager) = &mut self.hotkeys {
                match manager.apply(applied.hotkeys) {
                    Ok(()) => {
                        applied_ok = true;
                        self.subscriber_hotkeys = applied.hotkeys;
                        self.notice = Some(("热键已更新".to_string(), false));
                    }
                    Err(err) => {
                        self.notice = Some((format!("热键未生效（已回滚）：{err}"), true));
                    }
                }
            }
            if applied_ok {
                self.settings.hotkeys = applied.hotkeys.into();
            }
        }
        self.settings.theme = applied.theme.min(2);
        self.settings.click_button = applied.click_button;
        self.settings.click_mode = applied.click_mode;
        self.settings.custom_interval_ms = applied.custom_interval_ms;
        self.click.button = applied.click_button;
        self.click.mode = applied.click_mode;
        self.click.custom_ms = applied.custom_interval_ms;
        self.click.custom_valid = true;
        if let Some(hwnd) = applied.target
            && let Some(info) = mka_win::window_info(hwnd)
        {
            self.target_hwnd = Some(hwnd);
            self.target_name = info.title;
        }
        self.settings.normalize();
        if let Err(err) = self.settings.save() {
            self.notice = Some((err, true));
        }
    }

    fn apply_play_to_settings(&mut self) {
        self.settings.speed_p = self.play.speed_p;
        self.settings.speed_q = self.play.speed_q;
        self.settings.loop_enabled = self.play.loop_enabled;
        self.settings.play_count = self.play.play_count;
        self.settings.infinite = self.play.infinite;
    }

    // ── 导出 ──
    fn start_export(&mut self, request: ExportRequest) {
        if self.export_busy {
            return;
        }
        if !self.ensure_idle_for_documents("导出") {
            return;
        }
        if self.doc.events.is_empty() {
            self.notice = Some(("空文档不能编译".to_string(), true));
            return;
        }
        if let Some(hwnd) = self.target_hwnd
            && let Some(client) = mka_win::client_metrics(hwnd)
            && (client.width != self.doc.client.width_px
                || client.height != self.doc.client.height_px)
        {
            self.notice = Some((
                "目标窗口尺寸与录制时不同：导出的播放器无法安全回放，请恢复窗口尺寸".to_string(),
                true,
            ));
            return;
        }
        let package = mka_format::PlayerPackage {
            config: mka_format::PlaybackConfig {
                speed_p: request.speed_p,
                speed_q: request.speed_q,
                play_count: request.play_count,
                infinite: request.infinite,
                play_hotkey: request.play_hotkey,
                stop_hotkey: request.stop_hotkey,
            },
            doc: (*self.doc).clone(),
        };
        if let Err(err) = package.config.validate() {
            self.notice = Some((err.to_string(), true));
            return;
        }
        self.export_busy = true;
        let run = self.next_run();
        let tx = self.tx.clone();
        let path = request.path;
        let _ = std::thread::Builder::new()
            .name("mka-export".to_string())
            .spawn(move || {
                let result =
                    mka_export::export_package(&package, &path).map_err(|err| err.to_string());
                let _ = tx.send(Command::ExportDone { run, result });
            });
    }

    // ── 任务收尾 ──
    fn next_run(&mut self) -> u64 {
        self.run_id = self.run_id.wrapping_add(1);
        self.run_id
    }

    fn stop_all(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.cancel();
        }
        if let Some(worker) = self.worker.take() {
            let deadline = Instant::now() + Duration::from_millis(2000);
            while !worker.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            if worker.is_finished() {
                let _ = worker.join();
            } else {
                // 线程还没退出：保留句柄并进入 Stopping，由 pump_worker 收尾；
                // 只要 worker 还在，就不允许启动新任务。
                self.worker = Some(worker);
                self.cancel = None;
                self.arming = None;
                self.state = TaskState::Stopping;
                return;
            }
        }
        self.cancel = None;
        self.arming = None;
        self.state = TaskState::Idle;
    }

    /// 是否有任务占用（包括正在退出的线程）。
    fn is_busy(&self) -> bool {
        self.state != TaskState::Idle || self.worker.is_some()
    }

    /// 文档类操作（打开/保存/导出）的统一忙检查。
    fn ensure_idle_for_documents(&mut self, what: &str) -> bool {
        if self.is_busy() {
            self.notice = Some((
                format!("{what}被拒绝：请先停止当前任务（文档操作不能与运行中的任务同时进行）"),
                true,
            ));
            return false;
        }
        true
    }

    fn finish_task(&mut self, result: Result<(), TaskError>) {
        self.cancel = None;
        self.worker = None;
        self.arming = None;
        self.state = TaskState::Idle;
        match result {
            Ok(()) => {}
            Err(TaskError::Cancelled) => {}
            Err(TaskError::Cleanup(message)) => {
                self.notice = Some((format!("清理失败：{message}"), true));
            }
            Err(err) => {
                self.notice = Some((format!("任务结束：{err}"), true));
            }
        }
    }

    fn pump_worker(&mut self) {
        let finished = self.worker.as_ref().is_some_and(|w| w.is_finished());
        if finished && let Some(worker) = self.worker.take() {
            let _ = worker.join();
            if self.state == TaskState::Stopping {
                self.state = TaskState::Idle;
            }
        }
    }

    fn pump_arming(&mut self) {
        let Some((kind, deadline)) = self.arming else {
            return;
        };
        if Instant::now() < deadline {
            return;
        }
        self.arming = None;
        match kind {
            TaskKind::Clicker => match self.click_params() {
                Ok(params) => self.spawn_clicker(params),
                Err(message) => {
                    self.state = TaskState::Idle;
                    self.notice = Some((message, true));
                }
            },
            TaskKind::Recorder => self.begin_recording(),
            TaskKind::Playback => {}
        }
    }

    fn pump_choose_target(&mut self) {
        let Some(deadline) = self.choose_target_deadline else {
            return;
        };
        if Instant::now() < deadline {
            return;
        }
        self.choose_target_deadline = None;
        self.confirm_target_from_foreground();
    }

    fn publish(&mut self) {
        {
            // 调试：每秒记录一次引擎线程看到的前台句柄，用于定位“前台句柄为 0”。
            static LAST_LOG: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let now = mka_win::monotonic_us();
            let last = LAST_LOG.load(std::sync::atomic::Ordering::Relaxed);
            if now.saturating_sub(last) > 1_000_000 {
                LAST_LOG.store(now, std::sync::atomic::Ordering::Relaxed);
                debug_log(&format!(
                    "前台句柄(引擎线程)={} 状态={:?}",
                    mka_win::window::foreground_raw(),
                    self.state
                ));
            }
        }
        let click_error = if self.click.mode == 2 && !self.click.custom_valid {
            "间隔无效：请填 0.001–3600.000 之间、最多三位小数的秒数".to_string()
        } else {
            String::new()
        };
        let interval_ms = match self.click.mode {
            0 => 100,
            1 => 10,
            _ => self.click.custom_ms,
        };
        let rate = if interval_ms > 0 {
            trim3(1000.0 / interval_ms as f64)
        } else {
            "—".to_string()
        };
        let interval_hint = format!("{} 秒", format_seconds(interval_ms));
        let rate_hint = format!("{rate} 次/秒");

        let speed_text = if self.play.speed_p == 0 || self.play.speed_q == 0 {
            "—".to_string()
        } else {
            let ratio = f64::from(self.play.speed_p) / f64::from(self.play.speed_q);
            if (ratio - ratio.round()).abs() < 1e-9 {
                format!("{}×", ratio as i64)
            } else {
                let text = format!("{ratio:.3}");
                format!("{}×", text.trim_end_matches('0').trim_end_matches('.'))
            }
        };
        let count_error = if self.play.loop_enabled
            && !self.play.infinite
            && !(1..=999_999).contains(&self.play.play_count)
        {
            "总播放次数必须在 1–999999 之间".to_string()
        } else {
            String::new()
        };

        let (notice_text, notice_error) = self.notice.clone().unwrap_or_default();
        let notice_warn = self
            .notice_warn_until
            .is_some_and(|deadline| Instant::now() < deadline);
        let notice_level = if notice_error {
            2
        } else if notice_warn {
            1
        } else {
            0
        };
        let doc = Arc::clone(&self.doc);
        let emergency_text = self.subscriber_hotkeys.emergency.display();
        let (clicker_hotkey, hotkey_summary) = if self.hotkeys_full {
            match &self.hotkeys {
                Some(manager) => {
                    let set = manager.current();
                    (
                        set.clicker.display(),
                        format!(
                            "连点 {} · 录制 {} · 播放 {} · 急停 {}",
                            set.clicker.display(),
                            set.record.display(),
                            set.playback.display(),
                            set.emergency.display()
                        ),
                    )
                }
                None => (
                    emergency_text.clone(),
                    format!("只有急停 {emergency_text} 可用"),
                ),
            }
        } else if self.emergency_ok {
            (
                emergency_text.clone(),
                format!("只有急停 {emergency_text} 可用（任务请用按钮启动）"),
            )
        } else {
            (
                emergency_text,
                "热键不可用：没有急停键，禁止启动任务".to_string(),
            )
        };
        let template = mka_export::template_info();
        let export_note = if template.available {
            format!(
                "模板已就绪（{} 字节）。数据写入后会回读校验；导出的 EXE 不会继承模板的数字签名。",
                template.bytes
            )
        } else {
            "当前是开发构建，没有嵌入播放器模板，无法“编译”。请用 tools/release.ps1 构建正式版。"
                .to_string()
        };

        let doc_name = if self.doc_name.is_empty() {
            "未命名".to_string()
        } else {
            self.doc_name.clone()
        };
        let file_name = format!("{doc_name}.mka");
        let doc_summary = doc.summary_text();
        let has_document = !doc.events.is_empty();
        let target_name = if self.target_name.is_empty() {
            "未选择".to_string()
        } else {
            self.target_name.clone()
        };
        let state = self.state;
        let dirty = self.dirty;
        let doc_version = self.doc_version;
        let doc_path = self
            .doc_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let target_set = self.target_hwnd.is_some();
        let export_busy = self.export_busy;
        let record_info = self.session.as_ref().map(|session| {
            let elapsed = session.elapsed_us(now_us());
            (
                format!(
                    "{:02}:{:02}.{}",
                    elapsed / 60_000_000,
                    (elapsed / 1_000_000) % 60,
                    (elapsed / 100_000) % 10
                ),
                session.event_count(),
            )
        });

        let mut view = match self.view.lock() {
            Ok(view) => view,
            Err(poisoned) => poisoned.into_inner(),
        };
        view.status = state.chinese().to_string();
        view.busy = state != TaskState::Idle;
        view.notice = notice_text;
        view.notice_error = notice_error;
        view.notice_level = notice_level;
        // 状态点只反映**任务状态**：0 就绪 / 1 运行中。
        // 提示的严重程度由 notice_level 单独表达，两者互不覆盖，
        // 否则会出现“底栏写着就绪却配红色状态点”这种自相矛盾的画面。
        view.status_level = if state != TaskState::Idle { 1 } else { 0 };
        view.task_kind = match state {
            TaskState::Clicking | TaskState::Arming(TaskKind::Clicker) => 1,
            TaskState::Recording | TaskState::Arming(TaskKind::Recorder) => 2,
            TaskState::Playing => 3,
            _ => 0,
        };
        view.current_task_hotkey = match view.task_kind {
            1 => format!("连点 {clicker_hotkey}"),
            2 => format!("录制 {}", self.settings.hotkeys.record.display()),
            3 => format!("播放 {}", self.settings.hotkeys.playback.display()),
            _ => String::new(),
        };
        view.version_text = format!("v{}", env!("CARGO_PKG_VERSION"));
        view.theme_mode = i32::from(self.settings.theme);
        view.interval_hint = interval_hint;
        view.rate_hint = rate_hint;
        view.custom_error = click_error;
        view.clicker_running = state == TaskState::Clicking;
        view.clicker_arming = state == TaskState::Arming(TaskKind::Clicker);
        view.clicker_hotkey = clicker_hotkey.clone();
        view.clicker_button_label = if view.clicker_running {
            "停止连点".to_string()
        } else if view.clicker_arming {
            "取消启动".to_string()
        } else if self.hotkeys_full {
            format!("开始连点 · {clicker_hotkey}")
        } else {
            "开始连点".to_string()
        };
        view.clicker_note = if !self.emergency_ok {
            "没有可用的紧急停止热键，任务已被禁止启动".to_string()
        } else {
            String::new()
        };
        view.file_name = file_name;
        view.doc_path = doc_path;
        view.dirty = dirty;
        view.has_document = has_document;
        view.doc_summary = doc_summary.clone();
        view.doc_meta = format!(
            "客户区 {}×{} @ {} DPI",
            doc.client.width_px, doc.client.height_px, doc.client.dpi
        );
        view.first_action_hint = if has_document {
            String::new()
        } else if self.target_hwnd.is_some() {
            "已选择目标窗口：点“录制”开始录制，或“打开”已有文件".to_string()
        } else {
            "先选择目标窗口再录制，或打开已有文件".to_string()
        };
        view.doc_version = doc_version;
        view.doc = doc;
        view.target_name = target_name;
        view.has_target = target_set;
        view.target_invalid = target_set && self.target_hwnd.is_none();
        view.can_play = has_document && state == TaskState::Idle && self.emergency_ok;
        view.playing = state == TaskState::Playing;
        view.current_speed = speed_text.clone();
        view.speed_error = String::new();
        view.count_error = count_error;
        view.playback_button_label = if view.playing {
            "停止播放".to_string()
        } else {
            "播放".to_string()
        };
        view.recording = state == TaskState::Recording;
        view.record_button_label = if view.recording {
            "停止录制".to_string()
        } else {
            "录制".to_string()
        };
        if let Some((timer, count)) = record_info {
            view.record_timer = timer;
            view.record_count_text = format!("{count} 个事件");
        } else {
            view.record_timer = "00:00.0".to_string();
            view.record_count_text = "0 个事件".to_string();
        }
        view.progress_visible = view.playing;
        if !view.playing {
            view.progress_text = "未播放".to_string();
            view.round_progress = 0.0;
        }
        view.hotkey_summary = hotkey_summary;
        view.hk_clicker_text = self.settings.hotkeys.clicker.display();
        view.hk_record_text = self.settings.hotkeys.record.display();
        view.hk_playback_text = self.settings.hotkeys.playback.display();
        view.hk_emergency_text = self.settings.hotkeys.emergency.display();
        view.template_bytes = template.bytes;
        view.export_enabled = template.available && has_document;
        view.export_note = export_note.clone();
        view.export_template_info = if template.available {
            format!(
                "播放器已就绪 · 约 {:.1} MiB",
                template.bytes as f64 / (1024.0 * 1024.0)
            )
        } else {
            "当前构建没有嵌入播放器模板：无法“编译”，请用 tools/release.ps1 构建正式版".to_string()
        };
        view.export_detail = export_note;
        view.export_busy = export_busy;
        view.export_speed_now = speed_text;
        view.export_summary = doc_summary;
    }
}

struct CursorGuard;

impl mka_core::TaskTarget for CursorGuard {
    fn verify(&self) -> Result<(), mka_core::TargetLost> {
        Ok(())
    }

    fn cursor_over_self(&self) -> bool {
        let (x, y) = mka_win::window::cursor_pos();
        mka_win::window::point_in_own_process(x, y)
    }
}

/// 调试日志（仅当环境变量 `MKA_DEBUG_LOG` 指向文件时写入）。
fn debug_log(message: &str) {
    #[cfg(feature = "test-hooks")]
    {
        use std::io::Write;
        use std::sync::OnceLock;
        static LOG_PATH: OnceLock<Option<std::ffi::OsString>> = OnceLock::new();
        let cached = LOG_PATH.get_or_init(|| std::env::var_os("MKA_DEBUG_LOG"));
        if let Some(path) = cached
            && let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
        {
            let _ = writeln!(file, "[app {}] {message}", mka_win::monotonic_us());
        }
    }
    #[cfg(not(feature = "test-hooks"))]
    {
        let _ = message;
    }
}

/// 与录制钩子共用的单调时钟：录制会话起点与事件时间戳必须同一时基。
fn now_us() -> u64 {
    mka_win::monotonic_us()
}

/// 钩子事件的时间戳；`Stopped` 没有时间戳（用 0 占位）。
fn raw_event_time_us(event: &RawEvent) -> u64 {
    match event {
        RawEvent::Move { at_us, .. }
        | RawEvent::Button { at_us, .. }
        | RawEvent::Wheel { at_us, .. }
        | RawEvent::Key { at_us, .. } => *at_us,
        RawEvent::Stopped(_) => now_us(),
    }
}

/// 保留最多三位小数并去掉末尾的 0。
fn trim3(value: f64) -> String {
    if !value.is_finite() {
        return "—".to_string();
    }
    let text = format!("{value:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn raw_to_kind(
    event: &RawEvent,
    client: Option<mka_win::window::ClientMetrics>,
) -> Option<EventKind> {
    // 坐标策略分两种，避免“越界被夹到边缘 → 回放点到边缘上的其他控件”：
    // - 移动：夹到客户区内（只是轨迹贴边，不会产生点击）；
    // - 按键/滚轮：严格判定，越界一律丢弃（并由调用方计数、在停止时提示）。
    let clamp_move = |x: i32, y: i32| -> Option<(i32, i32)> {
        let metrics = client?;
        let (w, h) = (metrics.width as i32, metrics.height as i32);
        if w <= 0 || h <= 0 {
            return None;
        }
        Some((x.clamp(0, w - 1), y.clamp(0, h - 1)))
    };
    let strict = |x: i32, y: i32| -> Option<(i32, i32)> {
        let metrics = client?;
        let (w, h) = (metrics.width as i32, metrics.height as i32);
        if x < 0 || y < 0 || x >= w || y >= h {
            None
        } else {
            Some((x, y))
        }
    };
    match event {
        // 移动事件夹到客户区内：拖动时指针可能短暂越界，
        // 直接丢弃会让拖动轨迹断掉；夹紧后回放仍不会点到目标窗口之外。
        RawEvent::Move { x, y, .. } => clamp_move(*x, *y).map(|(x, y)| EventKind::Move { x, y }),
        RawEvent::Button {
            button, down, x, y, ..
        } => {
            let (x, y) = strict(*x, *y)?;
            Some(if *down {
                EventKind::ButtonDown {
                    button: *button,
                    x,
                    y,
                }
            } else {
                EventKind::ButtonUp {
                    button: *button,
                    x,
                    y,
                }
            })
        }
        RawEvent::Wheel {
            axis, delta, x, y, ..
        } => {
            let (x, y) = strict(*x, *y)?;
            Some(EventKind::Wheel {
                axis: *axis,
                delta: *delta,
                x,
                y,
            })
        }
        RawEvent::Key {
            scan_code,
            extended,
            down,
            repeat,
            ..
        } => Some(if *down {
            EventKind::KeyDown {
                scan_code: *scan_code,
                extended: *extended,
                repeat: *repeat,
            }
        } else {
            EventKind::KeyUp {
                scan_code: *scan_code,
                extended: *extended,
            }
        }),
        RawEvent::Stopped(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_parsing() {
        assert_eq!(parse_interval_ms("0.1"), Ok(100));
        assert_eq!(parse_interval_ms("0.100"), Ok(100));
        assert_eq!(parse_interval_ms("0.2"), Ok(200));
        assert_eq!(parse_interval_ms("1"), Ok(1000));
        assert_eq!(parse_interval_ms("0.001"), Ok(1));
        assert_eq!(parse_interval_ms("3600"), Ok(3_600_000));
        assert_eq!(parse_interval_ms(" 0.05 "), Ok(50));
        assert!(parse_interval_ms("").is_err());
        assert!(parse_interval_ms("0").is_err());
        assert!(parse_interval_ms("0.000").is_err());
        assert!(parse_interval_ms("-1").is_err());
        assert!(parse_interval_ms("0.0001").is_err());
        assert!(parse_interval_ms("3600.001").is_err());
        assert!(parse_interval_ms("abc").is_err());
        assert!(parse_interval_ms("1e3").is_err());
    }

    #[test]
    fn speed_and_count_parsing() {
        assert_eq!(parse_speed("3"), Ok(3));
        assert!(parse_speed("0").is_err());
        assert!(parse_speed("101").is_err());
        assert!(parse_speed("3.5").is_err());
        assert_eq!(parse_count("1"), Ok(1));
        assert_eq!(parse_count("999999"), Ok(999_999));
        assert!(parse_count("0").is_err());
        assert!(parse_count("1000000").is_err());
    }

    #[test]
    fn seconds_formatting() {
        assert_eq!(format_seconds(100), "0.100");
        assert_eq!(format_seconds(1_500), "1.500");
        assert_eq!(format_seconds(3_600_000), "3600.000");
    }

    #[test]
    fn raw_event_timestamps_come_from_the_hook() {
        // 回归：事件时间必须取钩子侧时间戳，而不是上层抽包的时刻，
        // 否则录制时序会被抽包间隔系统性地压缩。
        let event = RawEvent::Button {
            at_us: 1_234_567,
            button: mka_format::MouseButton::Left,
            down: true,
            x: 10,
            y: 20,
        };
        assert_eq!(raw_event_time_us(&event), 1_234_567);

        let event = RawEvent::Key {
            at_us: 42,
            scan_code: 30,
            extended: false,
            down: false,
            repeat: false,
        };
        assert_eq!(raw_event_time_us(&event), 42);
    }
}
