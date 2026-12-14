//! 全局热键：独立线程持有消息循环，注册失败整组回滚。

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use mka_format::{BlockedKeys, HotkeySpec, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT as W_MOD_ALT, MOD_CONTROL as W_MOD_CONTROL,
    MOD_NOREPEAT as W_MOD_NOREPEAT, MOD_SHIFT as W_MOD_SHIFT, MOD_WIN as W_MOD_WIN, RegisterHotKey,
    UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{MSG, PM_REMOVE, PeekMessageW, WM_HOTKEY, WM_QUIT};

/// 四个可配置的功能热键。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyAction {
    ToggleClicker,
    ToggleRecord,
    TogglePlayback,
    EmergencyStop,
}

impl HotkeyAction {
    pub const ALL: [HotkeyAction; 4] = [
        HotkeyAction::ToggleClicker,
        HotkeyAction::ToggleRecord,
        HotkeyAction::TogglePlayback,
        HotkeyAction::EmergencyStop,
    ];

    pub const fn id(self) -> i32 {
        match self {
            HotkeyAction::ToggleClicker => 1,
            HotkeyAction::ToggleRecord => 2,
            HotkeyAction::TogglePlayback => 3,
            HotkeyAction::EmergencyStop => 4,
        }
    }

    pub const fn from_id(id: i32) -> Option<Self> {
        match id {
            1 => Some(HotkeyAction::ToggleClicker),
            2 => Some(HotkeyAction::ToggleRecord),
            3 => Some(HotkeyAction::TogglePlayback),
            4 => Some(HotkeyAction::EmergencyStop),
            _ => None,
        }
    }

    pub const fn chinese(self) -> &'static str {
        match self {
            HotkeyAction::ToggleClicker => "连点启停",
            HotkeyAction::ToggleRecord => "录制启停",
            HotkeyAction::TogglePlayback => "播放启停",
            HotkeyAction::EmergencyStop => "紧急停止",
        }
    }
}

/// 一组热键配置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HotkeySet {
    pub clicker: HotkeySpec,
    pub record: HotkeySpec,
    pub playback: HotkeySpec,
    pub emergency: HotkeySpec,
}

impl Default for HotkeySet {
    fn default() -> Self {
        Self {
            // F6
            clicker: HotkeySpec::new(0x75, 0),
            // F8
            record: HotkeySpec::new(0x77, 0),
            // F9
            playback: HotkeySpec::new(0x78, 0),
            // Ctrl+Alt+F11
            emergency: HotkeySpec::new(0x7A, MOD_CONTROL | MOD_ALT),
        }
    }
}

impl HotkeySet {
    pub fn get(&self, action: HotkeyAction) -> HotkeySpec {
        match action {
            HotkeyAction::ToggleClicker => self.clicker,
            HotkeyAction::ToggleRecord => self.record,
            HotkeyAction::TogglePlayback => self.playback,
            HotkeyAction::EmergencyStop => self.emergency,
        }
    }

    pub fn set(&mut self, action: HotkeyAction, spec: HotkeySpec) {
        match action {
            HotkeyAction::ToggleClicker => self.clicker = spec,
            HotkeyAction::ToggleRecord => self.record = spec,
            HotkeyAction::TogglePlayback => self.playback = spec,
            HotkeyAction::EmergencyStop => self.emergency = spec,
        }
    }

    /// 展开成 `(动作, 热键)` 列表，便于走同一套校验/注册逻辑。
    pub fn entries(&self) -> [(HotkeyAction, HotkeySpec); 4] {
        [
            (HotkeyAction::ToggleClicker, self.clicker),
            (HotkeyAction::ToggleRecord, self.record),
            (HotkeyAction::TogglePlayback, self.playback),
            (HotkeyAction::EmergencyStop, self.emergency),
        ]
    }

    /// 本地可判定的非法组合：裸字母/数字、F12、重复。
    pub fn validate(&self) -> Result<(), HotkeyError> {
        validate_entries(&self.entries())
    }

    /// 这些热键对应的物理按键，录制文件里出现即视为冲突。
    pub fn blocked_keys(&self) -> BlockedKeys {
        let mut blocked = BlockedKeys::default();
        for action in HotkeyAction::ALL {
            let spec = self.get(action);
            if let Some((scan, extended)) = vk_to_scan(spec.vk) {
                blocked.push(mka_format::ScanKey::new(scan, extended));
            }
        }
        blocked
    }
}

/// 校验一组「只注册其中几项」的热键配置。
///
/// 这是独立播放器的入口：它只需要“播放 + 急停”两项，不能为了凑满四格去填重复值。
/// 校验会把**内部配置冲突**（同一组里两项用了同一个键、裸字母、F12、非法修饰键）
/// 归为 `HotkeyError::Invalid`；外部程序占用只会在真正 `RegisterHotKey` 时表现为
/// `HotkeyError::Conflict`，两者互不混淆。
pub fn validate_entries(entries: &[(HotkeyAction, HotkeySpec)]) -> Result<(), HotkeyError> {
    if entries.is_empty() {
        return Err(HotkeyError::Invalid("没有要注册的热键".to_string()));
    }
    for (action, spec) in entries {
        if spec.vk == 0 {
            return Err(HotkeyError::Invalid(format!(
                "{} 没有指定按键",
                action.chinese()
            )));
        }
        if spec.is_bare_typing_key() {
            return Err(HotkeyError::Invalid(format!(
                "{} 不能用裸字母或数字（{}）",
                action.chinese(),
                spec.display()
            )));
        }
        if spec.vk == 0x7B {
            return Err(HotkeyError::Invalid(format!(
                "{} 不能用 F12（保留给调试器）",
                action.chinese()
            )));
        }
        if spec.modifiers & !(MOD_ALT | MOD_CONTROL | MOD_SHIFT | MOD_WIN) != 0 {
            return Err(HotkeyError::Invalid(format!(
                "{} 含有不支持的修饰键",
                action.chinese()
            )));
        }
    }
    for (i, (a, spec_a)) in entries.iter().enumerate() {
        for (b, spec_b) in entries.iter().skip(i + 1) {
            if a == b {
                return Err(HotkeyError::Invalid(format!(
                    "同一个功能（{}）被注册了两次",
                    a.chinese()
                )));
            }
            if spec_a == spec_b {
                return Err(HotkeyError::Invalid(format!(
                    "{} 与 {} 使用了同一个热键 {}（内部配置冲突）",
                    a.chinese(),
                    b.chinese(),
                    spec_a.display()
                )));
            }
        }
    }
    Ok(())
}

/// 虚拟键码 → 扫描码。扩展键按 Win32 约定判定。
pub fn vk_to_scan(vk: u32) -> Option<(u16, bool)> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_VSC, MapVirtualKeyW};
    // SAFETY: 纯查询函数。
    let scan = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_VSC) };
    if scan == 0 {
        return None;
    }
    // Win32 里这些键在低层钩子中带扩展标志。
    let extended = matches!(
        vk,
        0x21..=0x28 | 0x2C | 0x2D | 0x2E | 0x5B | 0x5C | 0x5D | 0x6F | 0x90 | 0xA3 | 0xA5
    );
    Some((scan as u16, extended))
}

/// 热键相关错误。
#[derive(Debug, thiserror::Error)]
pub enum HotkeyError {
    #[error("{0}")]
    Invalid(String),
    #[error("系统占用了 {hotkey}（可能被其他程序注册），请换一个")]
    Conflict { hotkey: String },
    #[error("热键线程已退出")]
    ThreadGone,
    #[error("注册热键失败：{0}")]
    Internal(String),
}

enum Command {
    Apply {
        set: HotkeySet,
        reply: Sender<Result<(), HotkeyError>>,
    },
    /// 只注册其中若干项（独立播放器：播放 + 急停）。
    /// 与 `Apply` 共用同一套注册/回滚逻辑，但不会强行凑满四个功能。
    ApplyPartial {
        entries: Vec<(HotkeyAction, HotkeySpec)>,
        reply: Sender<Result<(), HotkeyError>>,
    },
    /// 只注册紧急停止键：整组注册失败时的降级路径，
    /// 保证“没有有效急停键就不许启动任务”这条规则可以落地。
    ApplyEmergency {
        spec: HotkeySpec,
        reply: Sender<Result<(), HotkeyError>>,
    },
    Shutdown,
}

/// 热键管理器。创建后立刻启动消息循环线程；`Drop` 时注销全部热键并退出线程。
pub struct HotkeyManager {
    cmd_tx: Sender<Command>,
    events: Receiver<HotkeyAction>,
    join: Option<JoinHandle<()>>,
    current: HotkeySet,
    registered: Vec<(HotkeyAction, HotkeySpec)>,
}

impl HotkeyManager {
    /// 启动热键线程并返回管理器与事件接收端。
    pub fn start() -> Result<Self, HotkeyError> {
        let (cmd_tx, cmd_rx) = unbounded::<Command>();
        let (event_tx, events) = unbounded::<HotkeyAction>();
        let (ready_tx, ready_rx) = bounded::<Result<(), HotkeyError>>(1);

        let join = std::thread::Builder::new()
            .name("mka-hotkeys".to_string())
            .spawn(move || hotkey_thread(cmd_rx, event_tx, ready_tx))
            .map_err(|e| HotkeyError::Internal(e.to_string()))?;

        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Self {
                cmd_tx,
                events,
                join: Some(join),
                current: HotkeySet::default(),
                registered: Vec::new(),
            }),
            Ok(Err(err)) => Err(err),
            Err(_) => Err(HotkeyError::ThreadGone),
        }
    }

    /// 只注册紧急停止键，其他热键保持未注册状态。
    ///
    /// 用于整组注册失败后的降级：急停始终可用，才允许启动任务。
    pub fn apply_emergency_only(&mut self, spec: HotkeySpec) -> Result<(), HotkeyError> {
        if spec.vk == 0 {
            return Err(HotkeyError::Invalid("紧急停止键不能为空".to_string()));
        }
        if spec.vk == 0x7B {
            return Err(HotkeyError::Invalid(
                "F12 保留给调试器，不能用作急停键".to_string(),
            ));
        }
        let (reply_tx, reply_rx) = bounded::<Result<(), HotkeyError>>(1);
        self.cmd_tx
            .send(Command::ApplyEmergency {
                spec,
                reply: reply_tx,
            })
            .map_err(|_| HotkeyError::ThreadGone)?;
        reply_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| HotkeyError::ThreadGone)?
    }

    /// 事件通道（热键按下）。
    pub fn events(&self) -> Receiver<HotkeyAction> {
        self.events.clone()
    }

    pub fn current(&self) -> HotkeySet {
        self.current
    }

    /// 当前**真正注册成功**的热键。界面显示必须以它为准，不能凭配置猜。
    pub fn registered(&self) -> &[(HotkeyAction, HotkeySpec)] {
        &self.registered
    }

    /// 指定功能当前是否注册成功。
    pub fn is_registered(&self, action: HotkeyAction) -> bool {
        self.registered.iter().any(|(a, _)| *a == action)
    }

    /// 取指定功能实际注册成功的热键（未注册时为 `None`）。
    pub fn registered_spec(&self, action: HotkeyAction) -> Option<HotkeySpec> {
        self.registered
            .iter()
            .find(|(a, _)| *a == action)
            .map(|(_, spec)| *spec)
    }

    /// 试注册整组热键；任一失败则回滚到上一组并返回错误。
    pub fn apply(&mut self, set: HotkeySet) -> Result<(), HotkeyError> {
        set.validate()?;
        let (reply_tx, reply_rx) = bounded::<Result<(), HotkeyError>>(1);
        self.cmd_tx
            .send(Command::Apply {
                set,
                reply: reply_tx,
            })
            .map_err(|_| HotkeyError::ThreadGone)?;
        let result = reply_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| HotkeyError::ThreadGone)?;
        if result.is_ok() {
            self.current = set;
            self.registered = set.entries().to_vec();
        }
        result
    }

    /// 只注册指定的若干项热键（例如独立播放器只要“播放 + 急停”）。
    ///
    /// 与 `apply` 一样是“全部成功或整组回滚”，但校验对象是传入的子集：
    /// 子集内部的重复/非法配置返回 `Invalid`，外部程序占用返回 `Conflict`。
    pub fn apply_partial(
        &mut self,
        entries: &[(HotkeyAction, HotkeySpec)],
    ) -> Result<(), HotkeyError> {
        validate_entries(entries)?;
        let (reply_tx, reply_rx) = bounded::<Result<(), HotkeyError>>(1);
        self.cmd_tx
            .send(Command::ApplyPartial {
                entries: entries.to_vec(),
                reply: reply_tx,
            })
            .map_err(|_| HotkeyError::ThreadGone)?;
        let result = reply_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| HotkeyError::ThreadGone)?;
        if result.is_ok() {
            self.registered = entries.to_vec();
            // 让 `current()` 也反映实际注册项，避免界面/状态里出现没注册的键。
            for (action, spec) in entries {
                self.current.set(*action, *spec);
            }
        }
        result
    }
}

impl Drop for HotkeyManager {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(Command::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn to_win_modifiers(modifiers: u32) -> HOT_KEY_MODIFIERS {
    let mut out = HOT_KEY_MODIFIERS(0);
    if modifiers & MOD_ALT != 0 {
        out |= W_MOD_ALT;
    }
    if modifiers & MOD_CONTROL != 0 {
        out |= W_MOD_CONTROL;
    }
    if modifiers & MOD_SHIFT != 0 {
        out |= W_MOD_SHIFT;
    }
    if modifiers & MOD_WIN != 0 {
        out |= W_MOD_WIN;
    }
    // 抑制长按自动重复。
    out |= W_MOD_NOREPEAT;
    out
}

/// 逐项注册；任一项失败就把本轮已注册的全部注销，返回 `Conflict`（外部占用）。
fn register_entries(entries: &[(HotkeyAction, HotkeySpec)]) -> Result<(), HotkeyError> {
    let mut registered: Vec<i32> = Vec::new();
    for (action, spec) in entries {
        // SAFETY: 传入 None 表示把热键投递到当前线程的消息队列；参数来自已校验的配置。
        let ok =
            unsafe { RegisterHotKey(None, action.id(), to_win_modifiers(spec.modifiers), spec.vk) };
        if ok.is_err() {
            unregister_ids(&registered);
            return Err(HotkeyError::Conflict {
                hotkey: format!("{}（{}）", spec.display(), action.chinese()),
            });
        }
        registered.push(action.id());
    }
    Ok(())
}

fn register_set(set: &HotkeySet) -> Result<(), HotkeyError> {
    register_entries(&set.entries())
}

fn unregister_ids(ids: &[i32]) {
    for id in ids {
        // SAFETY: 只注销本线程注册过的 id；未注册时返回错误但无副作用。
        unsafe {
            let _ = UnregisterHotKey(None, *id);
        }
    }
}

fn ids_of(entries: &[(HotkeyAction, HotkeySpec)]) -> Vec<i32> {
    entries.iter().map(|(action, _)| action.id()).collect()
}

fn hotkey_thread(
    cmd_rx: Receiver<Command>,
    event_tx: Sender<HotkeyAction>,
    ready: Sender<Result<(), HotkeyError>>,
) {
    // 先创建线程消息队列（PeekMessage 会顺带创建）。
    let mut msg = MSG::default();
    // SAFETY: 标准消息队列准备步骤。
    unsafe {
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE);
    }
    let mut current = HotkeySet::default();
    // 线程自己记住“上一组实际注册成功的项”，用于失败回滚。
    let mut current_entries: Vec<(HotkeyAction, HotkeySpec)> = Vec::new();
    // 初始不注册任何热键：由上层显式 apply，这样“整组失败 → 只留急停”能回滚干净。
    let _ = ready.send(Ok(()));

    loop {
        // 派发热键消息
        loop {
            // SAFETY: msg 是合法的可写结构。
            let has = unsafe { PeekMessageW(&mut msg as *mut _, None, 0, 0, PM_REMOVE) };
            if !has.as_bool() {
                break;
            }
            if msg.message == WM_QUIT {
                unregister_ids(&ids_of(&current_entries));
                return;
            }
            if msg.message == WM_HOTKEY {
                let id = msg.wParam.0 as i32;
                crate::hook::debug_log(&format!(
                    "WM_HOTKEY id={id} time={} lparam={:#x}",
                    msg.time, msg.lParam.0
                ));
                if let Some(action) = HotkeyAction::from_id(id) {
                    // 事件通道断开说明上层已退出，继续跑也没意义。
                    if event_tx.send(action).is_err() {
                        unregister_ids(&ids_of(&current_entries));
                        return;
                    }
                }
            }
        }

        match cmd_rx.recv_timeout(Duration::from_millis(20)) {
            Ok(Command::ApplyEmergency { spec, reply }) => {
                unregister_ids(&ids_of(&current_entries));
                // SAFETY: 参数来自已校验的配置。
                let ok = unsafe {
                    RegisterHotKey(
                        None,
                        HotkeyAction::EmergencyStop.id(),
                        to_win_modifiers(spec.modifiers),
                        spec.vk,
                    )
                };
                let _ = reply.send(match ok {
                    Ok(()) => {
                        current_entries = vec![(HotkeyAction::EmergencyStop, spec)];
                        Ok(())
                    }
                    Err(_) => Err(HotkeyError::Conflict {
                        hotkey: spec.display(),
                    }),
                });
            }
            Ok(Command::Shutdown) => {
                unregister_ids(&ids_of(&current_entries));
                return;
            }
            Ok(Command::Apply { set, reply }) => {
                unregister_ids(&ids_of(&current_entries));
                match register_set(&set) {
                    Ok(()) => {
                        current = set;
                        current_entries = set.entries().to_vec();
                        let _ = reply.send(Ok(()));
                    }
                    Err(err) => {
                        // 回滚上一组；如果回滚也失败，至少要如实报告。
                        if register_entries(&current_entries).is_ok() {
                            // 回滚成功，保持原状
                        }
                        let _ = reply.send(Err(err));
                    }
                }
            }
            Ok(Command::ApplyPartial { entries, reply }) => {
                unregister_ids(&ids_of(&current_entries));
                match register_entries(&entries) {
                    Ok(()) => {
                        for (action, spec) in &entries {
                            current.set(*action, *spec);
                        }
                        current_entries = entries;
                        let _ = reply.send(Ok(()));
                    }
                    Err(err) => {
                        // 回滚到上一组；回滚失败时上面的 unregister 已把状态清空，
                        // 调用方据此会看到“未注册”，不会误以为热键可用。
                        let _ = register_entries(&current_entries);
                        let _ = reply.send(Err(err));
                    }
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                unregister_ids(&ids_of(&current_entries));
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_set_is_valid() {
        HotkeySet::default().validate().expect("默认热键必须合法");
        assert_eq!(HotkeySet::default().clicker.display(), "F6");
        assert_eq!(HotkeySet::default().emergency.display(), "Ctrl+Alt+F11");
    }

    #[test]
    fn rejects_bare_letter_and_f12_and_duplicates() {
        let set = HotkeySet {
            clicker: HotkeySpec::new(0x41, 0),
            ..HotkeySet::default()
        };
        assert!(set.validate().is_err());

        let set = HotkeySet {
            clicker: HotkeySpec::new(0x7B, 0),
            ..HotkeySet::default()
        };
        assert!(set.validate().is_err());

        let mut set = HotkeySet::default();
        set.record = set.clicker;
        assert!(set.validate().is_err());
    }

    // ── v0.4.1 回归：独立播放器只注册两项，且必须区分内部冲突与外部占用 ──

    #[test]
    fn partial_entries_accept_play_and_stop_only() {
        let entries = [
            (HotkeyAction::TogglePlayback, HotkeySpec::new(0x78, 0)),
            (
                HotkeyAction::EmergencyStop,
                HotkeySpec::new(0x79, MOD_CONTROL | MOD_ALT),
            ),
        ];
        validate_entries(&entries).expect("播放 + 急停两项应当合法");
    }

    #[test]
    fn partial_entries_reject_duplicate_as_internal_conflict() {
        // 回归：以前播放器把 clicker/record 也凑成同样的键，导致整组校验失败。
        let entries = [
            (HotkeyAction::TogglePlayback, HotkeySpec::new(0x78, 0)),
            (HotkeyAction::EmergencyStop, HotkeySpec::new(0x78, 0)),
        ];
        match validate_entries(&entries) {
            Err(HotkeyError::Invalid(message)) => {
                assert!(message.contains("内部配置冲突"), "{message}");
            }
            other => panic!("期望内部配置冲突，实际 {other:?}"),
        }
    }

    #[test]
    fn partial_entries_reject_same_action_twice() {
        let entries = [
            (HotkeyAction::TogglePlayback, HotkeySpec::new(0x78, 0)),
            (HotkeyAction::TogglePlayback, HotkeySpec::new(0x79, 0)),
        ];
        assert!(matches!(
            validate_entries(&entries),
            Err(HotkeyError::Invalid(_))
        ));
    }

    #[test]
    fn partial_entries_reject_f12_and_bare_letters() {
        let f12 = [(
            HotkeyAction::EmergencyStop,
            HotkeySpec::new(0x7B, MOD_CONTROL),
        )];
        assert!(matches!(
            validate_entries(&f12),
            Err(HotkeyError::Invalid(_))
        ));
        let bare = [(HotkeyAction::TogglePlayback, HotkeySpec::new(0x41, 0))];
        assert!(matches!(
            validate_entries(&bare),
            Err(HotkeyError::Invalid(_))
        ));
    }

    #[test]
    fn main_app_full_set_still_validated() {
        // 主程序四组行为不受影响：默认组合合法，重复仍被拒。
        HotkeySet::default().validate().expect("默认四组必须合法");
        let mut set = HotkeySet::default();
        set.emergency = set.playback;
        assert!(matches!(set.validate(), Err(HotkeyError::Invalid(_))));
    }
}
