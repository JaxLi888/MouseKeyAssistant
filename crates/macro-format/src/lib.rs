//! `.mka` 文件格式、事件模型、校验、原子读写，以及独立播放器的数据封装。
//!
//! 本 crate 不依赖 Slint 与 Win32，可单独测试。

mod atomic;
mod doc;
mod event;
mod hotkey;
mod package;
mod validate;

pub use atomic::{AtomicWriteError, write_atomic};
pub use doc::{ClientGeom, DesktopGeom, MacroDoc, ScreenPoint};
pub use event::{
    Event, EventKind, MouseButton, WheelAxis, format_elapsed_hms, format_relative_time,
};
pub use hotkey::{HotkeySpec, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, vk_name};
pub use package::{
    PACKAGE_MAGIC, PACKAGE_VERSION, PLAYER_RESOURCE_NAME, PackageError, PlaybackConfig,
    PlayerPackage, decode_package, encode_package,
};
pub use validate::{
    BlockedKeys, MacroError, ScanKey, from_slice, load_path, parse_json, to_json_pretty,
    validate_doc,
};

/// 当前文件格式版本。只有白名单内的版本能被读取。
pub const FORMAT_VERSION: u32 = 1;

/// 单个 `.mka` 文件字节上限（64 MiB）。
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// 单个文件的事件数上限。
pub const MAX_EVENTS: usize = 500_000;

/// 单次录制/回放的总时长上限（24 小时）。
pub const MAX_DURATION_US: u64 = 24 * 60 * 60 * 1_000_000;

/// 客户区逻辑尺寸的合理上限（像素）。
pub const MAX_DIMENSION_PX: u32 = 200_000;

/// 扩展名。
pub const FILE_EXTENSION: &str = "mka";
