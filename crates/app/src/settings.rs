//! 用户设置：`%LOCALAPPDATA%/MouseKeyAssistant/settings.json`，版本化、原子写。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const SETTINGS_VERSION: u32 = 1;

/// 四个热键的持久化形式。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeySettings {
    pub clicker: mka_format::HotkeySpec,
    pub record: mka_format::HotkeySpec,
    pub playback: mka_format::HotkeySpec,
    pub emergency: mka_format::HotkeySpec,
}

impl Default for HotkeySettings {
    fn default() -> Self {
        let set = mka_win::HotkeySet::default();
        Self {
            clicker: set.clicker,
            record: set.record,
            playback: set.playback,
            emergency: set.emergency,
        }
    }
}

impl From<HotkeySettings> for mka_win::HotkeySet {
    fn from(value: HotkeySettings) -> Self {
        Self {
            clicker: value.clicker,
            record: value.record,
            playback: value.playback,
            emergency: value.emergency,
        }
    }
}

impl From<mka_win::HotkeySet> for HotkeySettings {
    fn from(value: mka_win::HotkeySet) -> Self {
        Self {
            clicker: value.clicker,
            record: value.record,
            playback: value.playback,
            emergency: value.emergency,
        }
    }
}

/// 全部可持久化设置。运行态与录制内容不在这里。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub version: u32,
    /// 0 左键 / 1 中键 / 2 右键
    pub click_button: u8,
    /// 0 高效 / 1 极速 / 2 自定义
    pub click_mode: u8,
    /// 上次自定义间隔（毫秒），默认 100。
    pub custom_interval_ms: u64,
    pub hotkeys: HotkeySettings,
    pub speed_p: u32,
    pub speed_q: u32,
    pub loop_enabled: bool,
    pub play_count: u32,
    pub infinite: bool,
    /// 界面主题：0 跟随系统 / 1 浅色 / 2 深色
    pub theme: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            click_button: 0,
            click_mode: 0,
            custom_interval_ms: 100,
            hotkeys: HotkeySettings::default(),
            speed_p: 1,
            speed_q: 1,
            loop_enabled: false,
            play_count: 1,
            infinite: false,
            theme: 0,
        }
    }
}

impl Settings {
    /// 设置文件路径。
    pub fn path() -> PathBuf {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("MouseKeyAssistant").join("settings.json")
    }

    /// 读取设置。失败时返回默认值与一条可展示的提示；损坏的原件会被另存一份。
    pub fn load() -> (Self, Option<String>) {
        let path = Self::path();
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return (Self::default(), None);
            }
            Err(err) => {
                return (
                    Self::default(),
                    Some(format!("读取设置失败：{err}（已使用默认值）")),
                );
            }
        };
        match serde_json::from_slice::<Settings>(&bytes) {
            Ok(mut settings) => {
                if settings.version != SETTINGS_VERSION {
                    let backup = backup_corrupt(&path);
                    settings = Self::default();
                    return (
                        settings,
                        Some(format!(
                            "设置版本不受支持，已加载默认值；原件保存在 {}",
                            backup
                        )),
                    );
                }
                settings.normalize();
                (settings, None)
            }
            Err(err) => {
                let backup = backup_corrupt(&path);
                (
                    Self::default(),
                    Some(format!(
                        "设置文件损坏，已加载默认值；原件保存在 {}（{err}）",
                        backup
                    )),
                )
            }
        }
    }

    /// 保存设置。写入同目录临时文件并校验后才替换。
    pub fn save(&self) -> Result<(), String> {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败：{e}"))?;
        }
        let text =
            serde_json::to_string_pretty(self).map_err(|e| format!("序列化设置失败：{e}"))?;
        // 写前自校验：能重新解析才允许落盘。
        serde_json::from_str::<Settings>(&text).map_err(|e| format!("设置自校验失败：{e}"))?;
        mka_format::write_atomic(&path, text.as_bytes()).map_err(|e| format!("保存设置失败：{e}"))
    }

    /// 把越界值拉回合法范围，避免损坏的配置让程序无法启动。
    pub fn normalize(&mut self) {
        if self.click_button > 2 {
            self.click_button = 0;
        }
        if self.click_mode > 2 {
            self.click_mode = 0;
        }
        if !(1..=3_600_000).contains(&self.custom_interval_ms) {
            self.custom_interval_ms = 100;
        }
        if self.speed_p == 0 || self.speed_q == 0 {
            self.speed_p = 1;
            self.speed_q = 1;
        }
        let ratio = f64::from(self.speed_p) / f64::from(self.speed_q);
        if !ratio.is_finite() || ratio <= 0.0 || ratio > 100.0 {
            self.speed_p = 1;
            self.speed_q = 1;
        }
        if !(1..=999_999).contains(&self.play_count) {
            self.play_count = 1;
        }
        if self.theme > 2 {
            self.theme = 0;
        }
        self.version = SETTINGS_VERSION;
    }
}

fn backup_corrupt(path: &std::path::Path) -> String {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(format!(".corrupt-{stamp}"));
    let backup = path.with_file_name(name);
    match std::fs::copy(path, &backup) {
        Ok(_) => backup.display().to_string(),
        Err(err) => format!("（另存失败：{err}）{}", path.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_spec() {
        let settings = Settings::default();
        assert_eq!(settings.custom_interval_ms, 100);
        assert_eq!(settings.click_button, 0);
        assert_eq!(settings.click_mode, 0);
        assert!(!settings.loop_enabled);
        assert_eq!(settings.play_count, 1);
        assert!(!settings.infinite);
        assert_eq!(settings.hotkeys.clicker.display(), "F6");
        assert_eq!(settings.hotkeys.emergency.display(), "Ctrl+Alt+F11");
    }

    #[test]
    fn json_roundtrip() {
        let mut settings = Settings {
            custom_interval_ms: 200,
            ..Settings::default()
        };
        settings.hotkeys.record = mka_format::HotkeySpec::new(0x76, 0);
        let text = serde_json::to_string_pretty(&settings).unwrap();
        let parsed: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed, settings);
    }

    #[test]
    fn normalize_clamps_bad_values() {
        let mut settings = Settings {
            custom_interval_ms: 0,
            speed_p: 0,
            play_count: 0,
            click_button: 9,
            ..Settings::default()
        };
        settings.normalize();
        assert_eq!(settings.custom_interval_ms, 100);
        assert_eq!(settings.speed_p, 1);
        assert_eq!(settings.play_count, 1);
        assert_eq!(settings.click_button, 0);
    }
}
