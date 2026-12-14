//! 键鼠精灵主程序入口。
//!
//! 界面线程只做三件事：显示快照、把界面动作转成命令、弹原生文件对话框。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod controller;
mod event_model;
mod settings;

use controller::{Command, Controller, ExportRequest, PlayUi, View, actions};
use mka_format::{HotkeySpec, MOD_ALT, MOD_CONTROL};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, Weak};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

slint::include_modules!();

/// 可选热键列表：功能键与常见组合键。F12 保留给调试器，不列入。
fn hotkey_options() -> Vec<(&'static str, HotkeySpec)> {
    const PLAIN: [(&str, u32); 11] = [
        ("F1", 0x70),
        ("F2", 0x71),
        ("F3", 0x72),
        ("F4", 0x73),
        ("F5", 0x74),
        ("F6", 0x75),
        ("F7", 0x76),
        ("F8", 0x77),
        ("F9", 0x78),
        ("F10", 0x79),
        ("F11", 0x7A),
    ];
    const CTRL_ALT: [(&str, u32); 12] = [
        ("Ctrl+Alt+F1", 0x70),
        ("Ctrl+Alt+F2", 0x71),
        ("Ctrl+Alt+F3", 0x72),
        ("Ctrl+Alt+F4", 0x73),
        ("Ctrl+Alt+F5", 0x74),
        ("Ctrl+Alt+F6", 0x75),
        ("Ctrl+Alt+F7", 0x76),
        ("Ctrl+Alt+F8", 0x77),
        ("Ctrl+Alt+F9", 0x78),
        ("Ctrl+Alt+F10", 0x79),
        ("Ctrl+Alt+F11", 0x7A),
        ("Ctrl+Alt+F12", 0x7B),
    ];
    let mut options = Vec::with_capacity(PLAIN.len() + CTRL_ALT.len());
    for (label, vk) in PLAIN {
        options.push((label, HotkeySpec::new(vk, 0)));
    }
    for (label, vk) in CTRL_ALT {
        options.push((label, HotkeySpec::new(vk, MOD_CONTROL | MOD_ALT)));
    }
    options
}

fn option_index(options: &[(&'static str, HotkeySpec)], spec: HotkeySpec) -> i32 {
    options
        .iter()
        .position(|(_, value)| *value == spec)
        .map(|index| index as i32)
        .unwrap_or(0)
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--export") {
        return export_cli(&args);
    }
    if args.first().map(String::as_str) == Some("--inspect") {
        return inspect_cli(&args);
    }
    if args.first().map(String::as_str) == Some("--version") {
        println!("键鼠精灵 v{}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    // DPI 感知必须在创建窗口前设置；失败只降级，不阻断启动。
    let _ = mka_win::init_process();

    let (loaded_settings, settings_notice) = settings::Settings::load();
    let hotkey_choices = hotkey_options();
    let labels: Vec<SharedString> = hotkey_choices
        .iter()
        .map(|(label, _)| SharedString::from(*label))
        .collect();

    let controller = Rc::new(Controller::start(loaded_settings.clone(), settings_notice));
    let ui = MainWindow::new().map_err(|e| anyhow::anyhow!("创建主窗口失败：{e}"))?;
    ui.window()
        .set_size(slint::WindowSize::Logical(slint::LogicalSize::new(
            760.0, 560.0,
        )));
    // 初始界面状态
    {
        let glob = ui.global::<Ui>();
        glob.set_hotkey_options(ModelRc::from(Rc::new(slint::VecModel::from(
            labels.clone(),
        ))));
        glob.set_version_text(SharedString::from(format!(
            "v{}",
            env!("CARGO_PKG_VERSION")
        )));
        glob.set_tab(0);
        glob.set_click_button(i32::from(loaded_settings.click_button));
        glob.set_click_mode(i32::from(loaded_settings.click_mode));
        glob.set_custom_interval_text(SharedString::from(controller::format_seconds(
            loaded_settings.custom_interval_ms,
        )));
        glob.set_speed_preset(speed_preset_from(
            loaded_settings.speed_p,
            loaded_settings.speed_q,
        ));
        glob.set_custom_speed_text(SharedString::from(format!(
            "{}",
            loaded_settings.speed_p.max(1)
        )));
        glob.set_loop_enabled(loaded_settings.loop_enabled);
        glob.set_play_count_text(SharedString::from(format!(
            "{}",
            loaded_settings.play_count
        )));
        glob.set_infinite(loaded_settings.infinite);
        glob.set_hk_clicker(option_index(
            &hotkey_choices,
            loaded_settings.hotkeys.clicker,
        ));
        glob.set_hk_record(option_index(
            &hotkey_choices,
            loaded_settings.hotkeys.record,
        ));
        glob.set_hk_playback(option_index(
            &hotkey_choices,
            loaded_settings.hotkeys.playback,
        ));
        glob.set_hk_emergency(option_index(
            &hotkey_choices,
            loaded_settings.hotkeys.emergency,
        ));
        glob.set_theme_mode(i32::from(loaded_settings.theme));
        glob.set_settings_theme(i32::from(loaded_settings.theme));
        glob.set_export_play_hotkey(option_index(&hotkey_choices, HotkeySpec::new(0x78, 0)));
        glob.set_export_stop_hotkey(option_index(
            &hotkey_choices,
            HotkeySpec::new(0x7A, MOD_CONTROL | MOD_ALT),
        ));
        glob.set_export_path(SharedString::from(default_export_path()));
        glob.set_export_count_text(SharedString::from(format!(
            "{}",
            loaded_settings.play_count
        )));
        glob.set_export_infinite(loaded_settings.infinite);
    }
    // 主题：记录系统当前配色，再按设置应用
    apply_theme(&ui, loaded_settings.theme);

    wire_requests(&ui, &controller, &hotkey_choices);
    wire_timer(&ui, &controller);
    wire_close(&ui, &controller);

    // winit 会在屏幕左上角留下一个 14×14 的线程事件窗口（看起来像黑框），启动后隐藏它。
    let _ = mka_win::hide_winit_helper_windows();

    ui.run()?;
    drop(controller);
    Ok(())
}

/// 把主题模式写到 Slint：Slint 侧先记住系统配色，再按模式应用。
fn apply_theme(ui: &MainWindow, mode: u8) {
    let glob = ui.global::<Theme>();
    glob.invoke_capture_system();
    glob.set_mode(i32::from(mode));
}

fn speed_preset_from(p: u32, q: u32) -> i32 {
    match (p, q) {
        (1, 2) => 0,
        (1, 1) => 1,
        (2, 1) => 2,
        (100, 1) => 3,
        _ => 4,
    }
}

fn default_export_path() -> String {
    let base = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Desktop")
        .join("示例播放器.exe")
        .display()
        .to_string()
}

/// 把连点参数发给引擎。
///
/// 注意：Slint 的属性写入要到回调结束才提交，所以在回调里写 `Ui.xxx` 再立刻
/// `get_xxx()` 读到的是旧值。凡是“刚改过的值”都必须由调用方显式传进来。
fn send_clicker(ctrl: &Controller, button: u8, mode: u8, custom_text: String) {
    ctrl.send(Command::UpdateClicker {
        button,
        mode,
        custom_text,
    });
}

/// 从已提交的界面状态整体同步一次（不用于“刚改过某个值”的场景）。
fn send_clicker_params(glob: &Ui<'_>, ctrl: &Controller) {
    send_clicker(
        ctrl,
        glob.get_click_button() as u8,
        glob.get_click_mode() as u8,
        glob.get_custom_interval_text().to_string(),
    );
}

/// 把播放参数发给引擎（同样要求显式传入刚改过的值）。
fn send_play(
    ctrl: &Controller,
    preset: i32,
    custom_speed: &str,
    loop_enabled: bool,
    count_text: &str,
    infinite: bool,
) {
    let (p, q) = match preset {
        0 => (1, 2),
        1 => (1, 1),
        2 => (2, 1),
        3 => (100, 1),
        _ => match controller::parse_speed(custom_speed) {
            Ok(value) => (value, 1),
            Err(_) => (1, 1),
        },
    };
    let play_count = controller::parse_count(count_text).unwrap_or(1);
    ctrl.send(Command::UpdatePlayback(PlayUi {
        speed_p: p,
        speed_q: q,
        loop_enabled,
        play_count,
        infinite,
    }));
}

/// 从已提交的界面状态整体同步播放参数。
fn send_play_params(glob: &Ui<'_>, ctrl: &Controller) {
    send_play(
        ctrl,
        glob.get_speed_preset(),
        &glob.get_custom_speed_text(),
        glob.get_loop_enabled(),
        &glob.get_play_count_text(),
        glob.get_infinite(),
    );
}

/// 导出对话框里的倍率档位 → 分数。0/1/2/3 = 0.5/1/2/100，4 = 自定义。
fn export_speed(glob: &Ui<'_>) -> Result<(u32, u32), String> {
    match glob.get_export_speed_preset() {
        0 => Ok((1, 2)),
        1 => Ok((1, 1)),
        2 => Ok((2, 1)),
        3 => Ok((100, 1)),
        _ => controller::parse_speed(&glob.get_export_custom_speed_text()).map(|v| (v, 1)),
    }
}

fn format_speed(p: u32, q: u32) -> String {
    if p == 0 || q == 0 {
        return "—".to_string();
    }
    let ratio = f64::from(p) / f64::from(q);
    if (ratio - ratio.round()).abs() < 1e-9 {
        format!("{}×", ratio as i64)
    } else {
        let text = format!("{ratio:.3}");
        format!("{}×", text.trim_end_matches('0').trim_end_matches('.'))
    }
}

fn pick_save_path() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("保存录制文件")
        .add_filter("键鼠精灵录制", &["mka"])
        .set_file_name("未命名.mka")
        .save_file()
}

/// 刷新导出对话框里的摘要文案。
///
/// `preset_override` / `infinite_override` / `count_override` 用于“用户刚改了某个值”
/// 的场景：调用方把新值传进来，避免读到尚未提交的旧属性。
fn refresh_export_summary(
    glob: &Ui<'_>,
    ctrl: &Controller,
    preset_override: Option<i32>,
    infinite_override: Option<bool>,
    count_override: Option<&str>,
) {
    let preset = preset_override.unwrap_or_else(|| glob.get_export_speed_preset());
    let (p, q) = match preset {
        0 => (1, 2),
        1 => (1, 1),
        2 => (2, 1),
        3 => (100, 1),
        _ => (
            controller::parse_speed(&glob.get_export_custom_speed_text()).unwrap_or(1),
            1,
        ),
    };
    glob.set_export_speed_now(SharedString::from(format_speed(p, q)));
    let count_text = count_override
        .map(str::to_string)
        .unwrap_or_else(|| glob.get_export_count_text().to_string());
    let count = controller::parse_count(&count_text).unwrap_or(1);
    let infinite = infinite_override.unwrap_or_else(|| glob.get_export_infinite());
    let doc = ctrl
        .view
        .lock()
        .map(|v| v.doc_summary.clone())
        .unwrap_or_default();
    let loop_text = if infinite {
        "无限循环".to_string()
    } else {
        format!("共 {count} 次")
    };
    glob.set_export_summary(SharedString::from(format!(
        "{doc} · {} · {loop_text}",
        format_speed(p, q)
    )));
}

/// 把界面动作转成协调器命令。
fn wire_requests(
    ui: &MainWindow,
    controller: &Rc<Controller>,
    hotkeys: &[(&'static str, HotkeySpec)],
) {
    let weak = ui.as_weak();
    let ctrl = Rc::clone(controller);
    let hotkeys: Vec<HotkeySpec> = hotkeys.iter().map(|(_, spec)| *spec).collect();

    ui.global::<Ui>().on_request(move |action| {
        let Some(ui) = weak.upgrade() else { return };
        let glob = ui.global::<Ui>();
        let action = action.as_str();

        // 选项卡
        if action == "tab-0" {
            glob.set_tab(0);
            return;
        }
        if action == "tab-1" {
            glob.set_tab(1);
            return;
        }
        // 连点参数：刚改的值随命令显式传给引擎
        if let Some(rest) = action.strip_prefix("pick-button-") {
            if let Ok(index) = rest.parse::<i32>() {
                glob.set_click_button(index);
                send_clicker(
                    &ctrl,
                    index as u8,
                    glob.get_click_mode() as u8,
                    glob.get_custom_interval_text().to_string(),
                );
            }
            return;
        }
        if let Some(rest) = action.strip_prefix("pick-mode-") {
            if let Ok(index) = rest.parse::<i32>() {
                glob.set_click_mode(index);
                send_clicker(
                    &ctrl,
                    glob.get_click_button() as u8,
                    index as u8,
                    glob.get_custom_interval_text().to_string(),
                );
            }
            return;
        }
        if let Some(text) = action.strip_prefix("click-interval|") {
            glob.set_custom_interval_text(SharedString::from(text));
            send_clicker(
                &ctrl,
                glob.get_click_button() as u8,
                glob.get_click_mode() as u8,
                text.to_string(),
            );
            return;
        }
        // 倍率档位
        if let Some(rest) = action.strip_prefix("pick-speed-") {
            if let Ok(index) = rest.parse::<i32>() {
                glob.set_speed_preset(index);
                send_play(
                    &ctrl,
                    index,
                    &glob.get_custom_speed_text(),
                    glob.get_loop_enabled(),
                    &glob.get_play_count_text(),
                    glob.get_infinite(),
                );
            }
            return;
        }
        if let Some(text) = action.strip_prefix("set-count|") {
            glob.set_play_count_text(SharedString::from(text));
            send_play(
                &ctrl,
                glob.get_speed_preset(),
                &glob.get_custom_speed_text(),
                glob.get_loop_enabled(),
                text,
                glob.get_infinite(),
            );
            return;
        }
        // 主题预览
        if let Some(rest) = action.strip_prefix("theme-") {
            if let Ok(index) = rest.parse::<i32>() {
                glob.set_settings_theme(index);
                ui.global::<Theme>().invoke_apply(index);
            }
            return;
        }
        // 导出参数
        if let Some(rest) = action.strip_prefix("export-speed-") {
            if let Ok(index) = rest.parse::<i32>() {
                glob.set_export_speed_preset(index);
                refresh_export_summary(&glob, &ctrl, Some(index), None, None);
            }
            return;
        }
        if let Some(text) = action.strip_prefix("export-count-changed|") {
            glob.set_export_count_text(SharedString::from(text));
            refresh_export_summary(&glob, &ctrl, None, None, Some(text));
            return;
        }

        match action {
            actions::CLICK_PARAMS => send_clicker_params(&glob, &ctrl),
            actions::START_CLICKER => {
                send_clicker_params(&glob, &ctrl);
                ctrl.send(Command::StartClicker);
            }
            actions::STOP_TASK | actions::STOP_RECORD => ctrl.send(Command::StopTask),
            actions::EMERGENCY_STOP => ctrl.send(Command::EmergencyStop),
            actions::START_RECORD => ctrl.send(Command::Ui(actions::START_RECORD.to_string())),
            actions::START_PLAY => {
                send_play_params(&glob, &ctrl);
                ctrl.send(Command::StartPlay);
            }
            actions::CHOOSE_TARGET => ctrl.send(Command::Ui(actions::CHOOSE_TARGET.to_string())),
            "toggle-loop" => {
                let now = !glob.get_loop_enabled();
                glob.set_loop_enabled(now);
                send_play(
                    &ctrl,
                    glob.get_speed_preset(),
                    &glob.get_custom_speed_text(),
                    now,
                    &glob.get_play_count_text(),
                    glob.get_infinite(),
                );
            }
            "toggle-infinite" => {
                let now = !glob.get_infinite();
                glob.set_infinite(now);
                send_play(
                    &ctrl,
                    glob.get_speed_preset(),
                    &glob.get_custom_speed_text(),
                    glob.get_loop_enabled(),
                    &glob.get_play_count_text(),
                    now,
                );
            }
            actions::OPEN_FILE => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("键鼠精灵录制", &["mka"])
                    .set_title("打开录制文件")
                    .pick_file()
                {
                    ctrl.send(Command::OpenFile(path));
                }
            }
            actions::SAVE_FILE => {
                let view = ctrl
                    .view
                    .lock()
                    .map(|v| v.doc_path.clone())
                    .unwrap_or_default();
                if view.is_empty() {
                    if let Some(path) = pick_save_path() {
                        ctrl.send(Command::SaveTo(Some(path)));
                    }
                } else {
                    ctrl.send(Command::SaveTo(None));
                }
            }
            actions::SAVE_AS => {
                if let Some(path) = pick_save_path() {
                    ctrl.send(Command::SaveTo(Some(path)));
                }
            }
            actions::OPEN_SETTINGS => {
                glob.set_settings_open(true);
                glob.set_settings_error(SharedString::new());
                glob.set_settings_theme(glob.get_theme_mode());
                // 用引擎显示的热键文本反查下拉索引，保证下拉显示的就是当前生效值
                let (c, r, p, e) = ctrl
                    .view
                    .lock()
                    .map(|v| {
                        (
                            v.hk_clicker_text.clone(),
                            v.hk_record_text.clone(),
                            v.hk_playback_text.clone(),
                            v.hk_emergency_text.clone(),
                        )
                    })
                    .unwrap_or_default();
                glob.set_hk_clicker(index_by_text(&hotkeys, &c));
                glob.set_hk_record(index_by_text(&hotkeys, &r));
                glob.set_hk_playback(index_by_text(&hotkeys, &p));
                glob.set_hk_emergency(index_by_text(&hotkeys, &e));
            }
            actions::SETTINGS_CLOSE => {
                // 取消：主题回到已保存值
                let saved = glob.get_theme_mode();
                glob.set_settings_theme(saved);
                ui.global::<Theme>().invoke_apply(saved);
                glob.set_settings_open(false);
                glob.set_settings_error(SharedString::new());
            }
            actions::SETTINGS_RESET => {
                let defaults = mka_win::HotkeySet::default();
                glob.set_hk_clicker(option_index_of(&hotkeys, defaults.clicker));
                glob.set_hk_record(option_index_of(&hotkeys, defaults.record));
                glob.set_hk_playback(option_index_of(&hotkeys, defaults.playback));
                glob.set_hk_emergency(option_index_of(&hotkeys, defaults.emergency));
                glob.set_settings_theme(0);
                ui.global::<Theme>().invoke_apply(0);
                glob.set_settings_error(SharedString::new());
            }
            actions::SETTINGS_APPLY => {
                let pick = |index: i32| -> HotkeySpec {
                    hotkeys
                        .get(index.max(0) as usize)
                        .copied()
                        .unwrap_or(HotkeySpec::new(0x75, 0))
                };
                let set = mka_win::HotkeySet {
                    clicker: pick(glob.get_hk_clicker()),
                    record: pick(glob.get_hk_record()),
                    playback: pick(glob.get_hk_playback()),
                    emergency: pick(glob.get_hk_emergency()),
                };
                let theme = glob.get_settings_theme().clamp(0, 2);
                ctrl.send(Command::ApplySettings(Box::new(
                    controller::AppliedSettings {
                        hotkeys: set,
                        theme: theme as u8,
                        click_button: glob.get_click_button() as u8,
                        click_mode: glob.get_click_mode() as u8,
                        custom_interval_ms: controller::parse_interval_ms(
                            &glob.get_custom_interval_text(),
                        )
                        .unwrap_or(100),
                        target: None,
                    },
                )));
                glob.set_theme_mode(theme);
                ui.global::<Theme>().invoke_apply(theme);
                glob.set_settings_open(false);
            }
            actions::OPEN_EXPORT => {
                glob.set_export_open(true);
                glob.set_export_error(SharedString::new());
                if glob.get_export_path().is_empty() {
                    glob.set_export_path(SharedString::from(default_export_path()));
                }
                refresh_export_summary(&glob, &ctrl, None, None, None);
            }
            actions::EXPORT_CLOSE => glob.set_export_open(false),

            "export-path-changed" => {}
            "export-infinite-changed" => {
                let now = !glob.get_export_infinite();
                glob.set_export_infinite(now);
                refresh_export_summary(&glob, &ctrl, None, Some(now), None);
            }
            "export-play-hotkey-changed" | "export-stop-hotkey-changed" => {
                refresh_export_summary(&glob, &ctrl, None, None, None);
            }
            actions::EXPORT_BROWSE => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("选择导出的播放器位置")
                    .add_filter("Windows 可执行文件", &["exe"])
                    .set_file_name("示例播放器.exe")
                    .save_file()
                {
                    glob.set_export_path(SharedString::from(path.display().to_string()));
                }
            }
            actions::EXPORT_START => {
                let path = PathBuf::from(glob.get_export_path().to_string());
                if path.as_os_str().is_empty() {
                    glob.set_export_error(SharedString::from("请先选择输出文件位置"));
                    return;
                }
                let (p, q) = match export_speed(&glob) {
                    Ok(speed) => speed,
                    Err(message) => {
                        glob.set_export_error(SharedString::from(message));
                        return;
                    }
                };
                let count = match controller::parse_count(&glob.get_export_count_text()) {
                    Ok(value) => value,
                    Err(message) => {
                        glob.set_export_error(SharedString::from(message));
                        return;
                    }
                };
                let play = hotkeys
                    .get(glob.get_export_play_hotkey().max(0) as usize)
                    .copied()
                    .unwrap_or(HotkeySpec::new(0x78, 0));
                let stop = hotkeys
                    .get(glob.get_export_stop_hotkey().max(0) as usize)
                    .copied()
                    .unwrap_or(HotkeySpec::new(0x7A, MOD_CONTROL | MOD_ALT));
                if play == stop {
                    glob.set_export_error(SharedString::from("播放和停止不能用同一个热键"));
                    return;
                }
                glob.set_export_error(SharedString::new());
                ctrl.send(Command::ExportStart(Box::new(ExportRequest {
                    path,
                    speed_p: p,
                    speed_q: q,
                    play_count: count,
                    infinite: glob.get_export_infinite(),
                    play_hotkey: play,
                    stop_hotkey: stop,
                })));
            }
            _ => {}
        }
    });
}

/// 用显示文本反查热键下拉索引（找不到时回落到 0）。
fn index_by_text(options: &[HotkeySpec], text: &str) -> i32 {
    options
        .iter()
        .position(|spec| spec.display() == text)
        .map(|index| index as i32)
        .unwrap_or(0)
}

fn option_index_of(options: &[HotkeySpec], spec: HotkeySpec) -> i32 {
    options
        .iter()
        .position(|value| *value == spec)
        .map(|index| index as i32)
        .unwrap_or(0)
}

/// 50 ms 拉一次快照并写入界面；列表模型只在文档版本变化时重建。
fn wire_timer(ui: &MainWindow, controller: &Rc<Controller>) {
    let weak_ui: Weak<MainWindow> = ui.as_weak();
    let view = std::sync::Arc::clone(&controller.view);
    let mut last_version: u64 = u64::MAX;
    // 录制闪烁红点：每 10 个 tick（500ms）翻转一次
    let mut blink_tick: u32 = 0;
    // 提示条：同一条消息显示满 10 秒后自动收起
    let mut notice_seen: Option<(String, std::time::Instant)> = None;

    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(50), move || {
        let Some(ui) = weak_ui.upgrade() else { return };
        let snapshot: View = match view.lock() {
            Ok(view) => view.clone(),
            Err(_) => return,
        };
        let glob = ui.global::<Ui>();
        glob.set_status_text(SharedString::from(snapshot.status.clone()));
        glob.set_status_level(snapshot.status_level);
        let raw_notice = snapshot.notice.clone();
        if raw_notice.is_empty() {
            notice_seen = None;
            glob.set_notice(SharedString::default());
        } else {
            let expired = match &notice_seen {
                Some((text, at)) if *text == raw_notice => at.elapsed() >= Duration::from_secs(10),
                _ => {
                    notice_seen = Some((raw_notice.clone(), std::time::Instant::now()));
                    false
                }
            };
            glob.set_notice(SharedString::from(if expired {
                String::new()
            } else {
                raw_notice
            }));
        }
        glob.set_notice_level(snapshot.notice_level);
        glob.set_busy(snapshot.busy);
        glob.set_task_kind(snapshot.task_kind);
        glob.set_current_task_hotkey(SharedString::from(snapshot.current_task_hotkey.clone()));
        glob.set_version_text(SharedString::from(snapshot.version_text.clone()));
        glob.set_theme_mode(snapshot.theme_mode);
        glob.set_hk_clicker_text(SharedString::from(snapshot.hk_clicker_text.clone()));
        glob.set_hk_record_text(SharedString::from(snapshot.hk_record_text.clone()));
        glob.set_hk_playback_text(SharedString::from(snapshot.hk_playback_text.clone()));
        glob.set_hk_emergency_text(SharedString::from(snapshot.hk_emergency_text.clone()));
        glob.set_clicker_hotkey(SharedString::from(snapshot.clicker_hotkey.clone()));
        glob.set_clicker_running(snapshot.clicker_running);
        glob.set_clicker_arming(snapshot.clicker_arming);
        glob.set_clicker_config_locked(snapshot.busy);
        glob.set_clicker_button_label(SharedString::from(snapshot.clicker_button_label.clone()));
        glob.set_clicker_note(SharedString::from(snapshot.clicker_note.clone()));
        glob.set_clicker_count_text(SharedString::from(format!("{}", snapshot.clicker_count)));
        glob.set_clicker_elapsed_text(SharedString::from(mka_format::format_elapsed_hms(
            snapshot.clicker_elapsed_us,
        )));
        glob.set_effective_interval_text(SharedString::from(snapshot.interval_hint.clone()));
        glob.set_theoretical_rate_text(SharedString::from(snapshot.rate_hint.clone()));
        glob.set_custom_interval_error(SharedString::from(snapshot.custom_error.clone()));
        glob.set_file_name(SharedString::from(snapshot.file_name.clone()));
        glob.set_dirty(snapshot.dirty);
        glob.set_has_document(snapshot.has_document);
        glob.set_doc_summary_text(SharedString::from(snapshot.doc_summary.clone()));
        glob.set_doc_meta_text(SharedString::from(snapshot.doc_meta.clone()));
        glob.set_first_action_hint(SharedString::from(snapshot.first_action_hint.clone()));
        glob.set_target_name(SharedString::from(snapshot.target_name.clone()));
        glob.set_has_target(snapshot.has_target);
        glob.set_target_invalid(snapshot.target_invalid);
        glob.set_can_play(snapshot.can_play);
        glob.set_playing(snapshot.playing);
        glob.set_progress_visible(snapshot.progress_visible);
        glob.set_progress_text(SharedString::from(snapshot.progress_text.clone()));
        glob.set_round_progress(snapshot.round_progress);
        glob.set_current_speed_text(SharedString::from(snapshot.current_speed.clone()));
        glob.set_speed_error(SharedString::from(snapshot.speed_error.clone()));
        glob.set_count_error(SharedString::from(snapshot.count_error.clone()));
        glob.set_playback_button_label(SharedString::from(snapshot.playback_button_label.clone()));
        glob.set_recording(snapshot.recording);
        glob.set_record_timer(SharedString::from(snapshot.record_timer.clone()));
        glob.set_record_count_text(SharedString::from(snapshot.record_count_text.clone()));
        glob.set_record_button_label(SharedString::from(snapshot.record_button_label.clone()));
        glob.set_export_enabled(snapshot.export_enabled);
        glob.set_export_template_info(SharedString::from(snapshot.export_template_info.clone()));
        glob.set_export_detail(SharedString::from(snapshot.export_detail.clone()));
        glob.set_export_busy(snapshot.export_busy);
        glob.set_export_speed_now(SharedString::from(snapshot.export_speed_now.clone()));

        // 仅当设置对话框打开时同步“已选目标/主题”，避免覆盖用户正在改的值
        if glob.get_settings_open() {
            glob.set_settings_target_name(SharedString::from(snapshot.target_name.clone()));
            glob.set_settings_has_target(snapshot.has_target);
        }

        // 事件列表：只按需提供行数据
        if last_version != snapshot.doc_version {
            last_version = snapshot.doc_version;
            let model = event_model::EventModel::new(std::sync::Arc::clone(&snapshot.doc));
            glob.set_rows(ModelRc::from(model));
        }

        // 录制指示：主界面工具栏的闪烁红点（不再弹独立悬浮窗）
        blink_tick = blink_tick.wrapping_add(1);
        glob.set_record_blink(snapshot.recording && (blink_tick / 10) % 2 == 0);

        // winit 的事件窗口可能在事件循环启动后才创建，前 2 秒内反复确认隐藏
        if blink_tick < 40 {
            let _ = mka_win::hide_winit_helper_windows();
        }
    });
    std::mem::forget(timer);
}

/// 关窗前处理未保存文档。
fn wire_close(ui: &MainWindow, controller: &Rc<Controller>) {
    let ctrl = Rc::clone(controller);
    ui.window().on_close_requested(move || {
        let (dirty, has_doc) = ctrl
            .view
            .lock()
            .map(|view| (view.dirty, view.has_document))
            .unwrap_or((false, false));
        if !dirty || !has_doc {
            return slint::CloseRequestResponse::HideWindow;
        }
        let choice = rfd::MessageDialog::new()
            .set_title("还有未保存的录制")
            .set_description("当前录制尚未保存，关闭前要保存吗？")
            .set_buttons(rfd::MessageButtons::YesNoCancel)
            .show();
        match choice {
            rfd::MessageDialogResult::Yes => {
                let existing = ctrl
                    .view
                    .lock()
                    .map(|view| view.doc_path.clone())
                    .unwrap_or_default();
                if existing.is_empty() {
                    match pick_save_path() {
                        Some(path) => {
                            ctrl.send(Command::SaveTo(Some(path)));
                            slint::CloseRequestResponse::HideWindow
                        }
                        None => slint::CloseRequestResponse::KeepWindowShown,
                    }
                } else {
                    ctrl.send(Command::SaveTo(None));
                    slint::CloseRequestResponse::HideWindow
                }
            }
            rfd::MessageDialogResult::No => slint::CloseRequestResponse::HideWindow,
            _ => slint::CloseRequestResponse::KeepWindowShown,
        }
    });
}

/// 命令行导出：与界面“编译”走同一条导出路径，供发布脚本复现 `dist/示例播放器.exe`。
fn export_cli(args: &[String]) -> anyhow::Result<()> {
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut speed = (1u32, 1u32);
    let mut count = 1u32;
    let mut infinite = false;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--speed" => {
                index += 1;
                let text = args.get(index).cloned().unwrap_or_default();
                let (p, q) = text.split_once('/').unwrap_or((text.as_str(), "1"));
                speed = (
                    p.trim()
                        .parse()
                        .map_err(|_| anyhow::anyhow!("倍率分子无效"))?,
                    q.trim()
                        .parse()
                        .map_err(|_| anyhow::anyhow!("倍率分母无效"))?,
                );
            }
            "--count" => {
                index += 1;
                count = args
                    .get(index)
                    .and_then(|v| v.parse().ok())
                    .ok_or_else(|| anyhow::anyhow!("--count 需要 1–999999 的整数"))?;
            }
            "--infinite" => infinite = true,
            other => {
                if input.is_none() {
                    input = Some(PathBuf::from(other));
                } else if output.is_none() {
                    output = Some(PathBuf::from(other));
                } else {
                    return Err(anyhow::anyhow!("多余的参数：{other}"));
                }
            }
        }
        index += 1;
    }
    let input = input.ok_or_else(|| anyhow::anyhow!("缺少输入 .mka 路径"))?;
    let output = output.ok_or_else(|| anyhow::anyhow!("缺少输出 .exe 路径"))?;

    let doc = mka_format::load_path(&input, &mka_format::BlockedKeys::default())
        .map_err(|e| anyhow::anyhow!("读取录制失败：{e}"))?;
    let package = mka_format::PlayerPackage {
        config: mka_format::PlaybackConfig {
            speed_p: speed.0,
            speed_q: speed.1,
            play_count: count.max(1),
            infinite,
            play_hotkey: HotkeySpec::new(0x78, 0),
            stop_hotkey: HotkeySpec::new(0x79, MOD_CONTROL | MOD_ALT),
        },
        doc,
    };
    let report = mka_export::export_package(&package, &output)
        .map_err(|e| anyhow::anyhow!("导出失败：{e}"))?;
    println!(
        "已导出 {}（{} 字节，宏数据 {} 字节，{} 事件，{} 倍率，{}）",
        report.path.display(),
        report.file_bytes,
        report.payload_bytes,
        package.doc.events.len(),
        package.config.speed_text(),
        package.config.count_text()
    );
    Ok(())
}

/// 命令行检查一个导出文件里的宏数据（发布校验用）。
fn inspect_cli(args: &[String]) -> anyhow::Result<()> {
    let path = args
        .get(1)
        .ok_or_else(|| anyhow::anyhow!("用法：mka-app --inspect <播放器.exe>"))?;
    let path = PathBuf::from(path);
    let bytes = mka_win::resource::read_resource_from_file(&path, mka_format::PLAYER_RESOURCE_NAME)
        .map_err(|e| anyhow::anyhow!("读取资源失败：{e}"))?
        .ok_or_else(|| anyhow::anyhow!("文件里没有宏数据资源"))?;
    let package = mka_format::decode_package(&bytes, &mka_format::BlockedKeys::default())
        .map_err(|e| anyhow::anyhow!("宏数据校验失败：{e}"))?;
    println!(
        "{}：{} 个事件，原始时长 {:.3} 秒，{}，{}，播放热键 {}，停止热键 {}，数据 {} 字节",
        path.display(),
        package.doc.events.len(),
        package.doc.duration_us as f64 / 1_000_000.0,
        package.config.speed_text(),
        package.config.count_text(),
        package.config.play_hotkey.display(),
        package.config.stop_hotkey.display(),
        bytes.len()
    );
    Ok(())
}
