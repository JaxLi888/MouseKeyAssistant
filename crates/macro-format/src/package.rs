//! 独立播放器用的数据包封装：固定魔数 + 版本 + 长度 + 校验和 + JSON 载荷。
//!
//! 校验和只能发现损坏，不是可信签名；播放器不得把校验通过当作安全承诺。

use crate::doc::MacroDoc;
use crate::validate::{BlockedKeys, MacroError, validate_doc};
use serde::{Deserialize, Serialize};

/// 数据包魔数。
pub const PACKAGE_MAGIC: [u8; 6] = *b"MKAPKG";
/// 数据包版本。
pub const PACKAGE_VERSION: u32 = 1;
/// 播放器从自身 PE 资源读取数据时使用的资源名。
pub const PLAYER_RESOURCE_NAME: &str = "MKA_PLAYER_DATA";
/// 数据包体积上限（与 `.mka` 同量级，额外留给播放配置）。
pub const MAX_PACKAGE_BYTES: usize = 64 * 1024 * 1024;

/// 导出时随数据一起封装的播放配置。它不会改变原始录制。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackConfig {
    /// 倍率分子。
    pub speed_p: u32,
    /// 倍率分母。
    pub speed_q: u32,
    /// 总播放次数（含首轮）。`infinite` 为真时被忽略。
    pub play_count: u32,
    /// 是否无限循环。
    pub infinite: bool,
    /// 播放/停止热键。
    pub play_hotkey: crate::hotkey::HotkeySpec,
    pub stop_hotkey: crate::hotkey::HotkeySpec,
}

impl Default for PlaybackConfig {
    fn default() -> Self {
        Self {
            speed_p: 1,
            speed_q: 1,
            play_count: 1,
            infinite: false,
            play_hotkey: crate::hotkey::HotkeySpec::new(0x78, 0),
            stop_hotkey: crate::hotkey::HotkeySpec::new(0x7B, 0),
        }
    }
}

impl PlaybackConfig {
    /// 校验倍率与次数是否在允许范围内。
    pub fn validate(&self) -> Result<(), PackageError> {
        if self.speed_p == 0 || self.speed_q == 0 {
            return Err(PackageError::BadConfig("倍率分子或分母为 0".to_string()));
        }
        if !self.infinite && !(1..=999_999).contains(&self.play_count) {
            return Err(PackageError::BadConfig(format!(
                "总播放次数 {} 超出 1..=999999",
                self.play_count
            )));
        }
        if let Some(speed) = self.speed_label() {
            if speed <= 0.0 || !speed.is_finite() {
                return Err(PackageError::BadConfig("倍率必须是有限正数".to_string()));
            }
        }
        Ok(())
    }

    /// 倍率的展示文本，例如 `1×`、`0.5×`、`3×`、`100×`。
    pub fn speed_label(&self) -> Option<f64> {
        if self.speed_p == 0 || self.speed_q == 0 {
            return None;
        }
        Some(f64::from(self.speed_p) / f64::from(self.speed_q))
    }

    pub fn speed_text(&self) -> String {
        match self.speed_label() {
            None => "—".to_string(),
            Some(v) => format_short_float(v),
        }
    }

    pub fn count_text(&self) -> String {
        if self.infinite {
            "无限循环".to_string()
        } else {
            format!("共 {} 次", self.play_count)
        }
    }
}

fn format_short_float(v: f64) -> String {
    if (v - v.round()).abs() < f64::EPSILON {
        format!("{}×", v as i64)
    } else {
        let s = format!("{v:.3}");
        let s = s.trim_end_matches('0').trim_end_matches('.').to_string();
        format!("{s}×")
    }
}

/// 播放器数据包。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerPackage {
    pub config: PlaybackConfig,
    pub doc: MacroDoc,
}

impl PlayerPackage {
    pub fn summary_text(&self) -> String {
        self.doc.summary_text()
    }
}

/// 数据包相关错误。
#[derive(Debug, thiserror::Error)]
pub enum PackageError {
    #[error("数据包过大：{actual} 字节，上限 {limit} 字节")]
    TooLarge { actual: usize, limit: usize },
    #[error("数据包不完整：只读到 {0} 字节")]
    Truncated(usize),
    #[error("数据包魔数不匹配，可能不是本程序导出的文件")]
    BadMagic,
    #[error("数据包版本不支持：{0}")]
    BadVersion(u32),
    #[error("数据包长度字段与实际不符：声明 {declared} 字节，实际 {actual} 字节")]
    LengthMismatch { declared: usize, actual: usize },
    #[error("数据包校验和不符（内容已损坏）")]
    BadChecksum,
    #[error("播放配置非法：{0}")]
    BadConfig(String),
    #[error("载荷 JSON 解析失败：{0}")]
    Json(String),
    #[error("宏数据校验失败：{0}")]
    Macro(#[from] MacroError),
}

/// CRC32（IEEE 802.3，反射多项式 0xEDB88320）。只用于发现损坏。
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// 编码为可写入 PE 资源的字节。
pub fn encode_package(package: &PlayerPackage) -> Result<Vec<u8>, PackageError> {
    package.config.validate()?;
    let payload =
        serde_json::to_vec(package).map_err(|e| PackageError::Json(format!("序列化失败：{e}")))?;
    if payload.len() > MAX_PACKAGE_BYTES {
        return Err(PackageError::TooLarge {
            actual: payload.len(),
            limit: MAX_PACKAGE_BYTES,
        });
    }
    let mut out = Vec::with_capacity(payload.len() + 20);
    out.extend_from_slice(&PACKAGE_MAGIC);
    out.extend_from_slice(&PACKAGE_VERSION.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&crc32(&payload).to_le_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// 解码并校验；`blocked` 用于检查宏里是否使用了播放器自己的热键。
pub fn decode_package(bytes: &[u8], blocked: &BlockedKeys) -> Result<PlayerPackage, PackageError> {
    if bytes.len() > MAX_PACKAGE_BYTES {
        return Err(PackageError::TooLarge {
            actual: bytes.len(),
            limit: MAX_PACKAGE_BYTES,
        });
    }
    const HEADER: usize = 6 + 4 + 4 + 4;
    if bytes.len() < HEADER {
        return Err(PackageError::Truncated(bytes.len()));
    }
    if bytes[0..6] != PACKAGE_MAGIC {
        return Err(PackageError::BadMagic);
    }
    let version = u32::from_le_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]);
    if version != PACKAGE_VERSION {
        return Err(PackageError::BadVersion(version));
    }
    let declared = u32::from_le_bytes([bytes[10], bytes[11], bytes[12], bytes[13]]) as usize;
    let checksum = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
    let payload = &bytes[HEADER..];
    if payload.len() != declared {
        return Err(PackageError::LengthMismatch {
            declared,
            actual: payload.len(),
        });
    }
    if crc32(payload) != checksum {
        return Err(PackageError::BadChecksum);
    }
    let package: PlayerPackage =
        serde_json::from_slice(payload).map_err(|e| PackageError::Json(format!("{e}")))?;
    package.config.validate()?;
    validate_doc(&package.doc, blocked)?;
    Ok(package)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{ClientGeom, DesktopGeom};
    use crate::event::{Event, EventKind, MouseButton};

    fn sample() -> PlayerPackage {
        PlayerPackage {
            config: PlaybackConfig::default(),
            doc: MacroDoc {
                version: 1,
                name: "示例".into(),
                duration_us: 1_000_000,
                client: ClientGeom {
                    width_px: 800,
                    height_px: 600,
                    dpi: 96,
                },
                desktop: DesktopGeom::default(),
                events: vec![
                    Event::new(0, EventKind::Move { x: 240, y: 160 }),
                    Event::new(
                        120_000,
                        EventKind::ButtonDown {
                            button: MouseButton::Left,
                            x: 240,
                            y: 160,
                        },
                    ),
                    Event::new(
                        200_000,
                        EventKind::ButtonUp {
                            button: MouseButton::Left,
                            x: 240,
                            y: 160,
                        },
                    ),
                ],
            },
        }
    }

    #[test]
    fn crc32_known_vector() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn roundtrip() {
        let package = sample();
        let bytes = encode_package(&package).expect("encode");
        let decoded = decode_package(&bytes, &BlockedKeys::default()).expect("decode");
        assert_eq!(decoded, package);
    }

    #[test]
    fn detects_corruption() {
        let mut bytes = encode_package(&sample()).expect("encode");
        let last = bytes.len() - 1;
        bytes[last] ^= 0xFF;
        match decode_package(&bytes, &BlockedKeys::default()) {
            Err(PackageError::BadChecksum) => {}
            other => panic!("期望校验和错误，实际 {other:?}"),
        }
    }

    #[test]
    fn rejects_bad_magic() {
        let mut bytes = encode_package(&sample()).expect("encode");
        bytes[0] = b'X';
        assert!(matches!(
            decode_package(&bytes, &BlockedKeys::default()),
            Err(PackageError::BadMagic)
        ));
    }
}
