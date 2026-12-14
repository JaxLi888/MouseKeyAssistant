//! 导出器：只处理固定模板、数据封装和导出校验。
//!
//! 不接受任何用户提供的 EXE 作为模板，也不执行模板里的代码：
//! 模板是编译期嵌入的字节，数据通过 PE 资源段写入副本。

use mka_format::{PLAYER_RESOURCE_NAME, PackageError, PlayerPackage, encode_package};
use std::path::{Path, PathBuf};

/// 编译期嵌入的播放器模板（开发构建下可能为空）。
static TEMPLATE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/player_template.bin"));

/// 模板摘要信息（构建时算出，用于显示和校验）。
pub fn template_info() -> TemplateInfo {
    TemplateInfo {
        bytes: TEMPLATE.len(),
        available: !TEMPLATE.is_empty(),
    }
}

/// 模板信息。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TemplateInfo {
    pub bytes: usize,
    pub available: bool,
}

/// 导出结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportReport {
    pub path: PathBuf,
    pub file_bytes: u64,
    pub payload_bytes: usize,
}

/// 导出错误。所有变体都带可展示的中文说明。
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    #[error("当前构建没有嵌入播放器模板：请用 tools/release.ps1 生成正式版，开发期无法导出")]
    NoTemplate,
    #[error("数据封装失败：{0}")]
    Package(#[from] PackageError),
    #[error("输出路径无效：{0}")]
    BadPath(String),
    #[error("写入临时副本失败：{0}")]
    Io(String),
    #[error("写入 PE 资源失败：{0}")]
    Resource(String),
    #[error("导出后回读校验失败：{0}")]
    Verify(String),
}

/// 把数据包写进模板副本，并替换到 `out_path`。
///
/// 顺序：临时副本 → 写资源 → 回读校验 → 替换目标。任何一步失败都不会破坏已有文件。
pub fn export_package(
    package: &PlayerPackage,
    out_path: &Path,
) -> Result<ExportReport, ExportError> {
    if TEMPLATE.is_empty() {
        return Err(ExportError::NoTemplate);
    }
    let payload = encode_package(package)?;
    let parent = out_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    if !parent.is_dir() {
        return Err(ExportError::BadPath(format!(
            "输出目录不存在：{}",
            parent.display()
        )));
    }
    let tmp = temp_path(out_path);
    let result = (|| -> Result<(), ExportError> {
        std::fs::write(&tmp, TEMPLATE).map_err(|e| ExportError::Io(e.to_string()))?;
        write_rcdata(&tmp, PLAYER_RESOURCE_NAME, &payload)
            .map_err(|e| ExportError::Resource(e.to_string()))?;
        // 回读校验：内容必须完全一致，并且能通过解码校验。
        let readback = read_rcdata(&tmp, PLAYER_RESOURCE_NAME)
            .map_err(|e| ExportError::Verify(e.to_string()))?
            .ok_or_else(|| ExportError::Verify("导出文件中找不到数据资源".to_string()))?;
        if readback != payload {
            return Err(ExportError::Verify(format!(
                "回读内容不一致：期望 {} 字节，实际 {} 字节",
                payload.len(),
                readback.len()
            )));
        }
        let blocked = mka_format::BlockedKeys::default();
        mka_format::decode_package(&readback, &blocked)
            .map_err(|e| ExportError::Verify(format!("数据校验失败：{e}")))?;
        std::fs::rename(&tmp, out_path).map_err(|e| ExportError::Io(e.to_string()))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result?;
    let file_bytes = std::fs::metadata(out_path)
        .map(|m| m.len())
        .map_err(|e| ExportError::Io(e.to_string()))?;
    Ok(ExportReport {
        path: out_path.to_path_buf(),
        file_bytes,
        payload_bytes: payload.len(),
    })
}

fn temp_path(target: &Path) -> PathBuf {
    let mut name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "mka-export.exe".to_string());
    name.push_str(&format!(".tmp-{}", std::process::id()));
    target.with_file_name(name)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    std::ffi::OsStr::new(path.as_os_str())
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn rcdata_type() -> windows::core::PCWSTR {
    windows::core::PCWSTR(10usize as _)
}

fn write_rcdata(path: &Path, name: &str, data: &[u8]) -> Result<(), String> {
    use windows::Win32::System::LibraryLoader::{
        BeginUpdateResourceW, EndUpdateResourceW, UpdateResourceW,
    };
    let path_w = wide_path(path);
    // SAFETY: 路径以 NUL 结尾且文件是我们刚创建的临时副本。
    let handle = unsafe { BeginUpdateResourceW(windows::core::PCWSTR(path_w.as_ptr()), false) }
        .map_err(|e| format!("BeginUpdateResource 失败（{}）", e.code().0))?;
    let name_w = wide(name);
    // SAFETY: 句柄有效；数据指针与长度匹配。
    let updated = unsafe {
        UpdateResourceW(
            handle,
            rcdata_type(),
            windows::core::PCWSTR(name_w.as_ptr()),
            0,
            Some(data.as_ptr() as *const core::ffi::c_void),
            data.len() as u32,
        )
    };
    if updated.is_err() {
        // SAFETY: 丢弃更新。
        unsafe {
            let _ = EndUpdateResourceW(handle, true);
        }
        return Err("UpdateResource 失败".to_string());
    }
    // SAFETY: 提交更新。
    unsafe { EndUpdateResourceW(handle, false) }
        .map_err(|e| format!("EndUpdateResource 失败（{}）", e.code().0))
}

fn read_rcdata(path: &Path, name: &str) -> Result<Option<Vec<u8>>, String> {
    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::{
        FindResourceW, LOAD_LIBRARY_AS_DATAFILE, LoadLibraryExW, LoadResource, LockResource,
        SizeofResource,
    };
    let path_w = wide_path(path);
    // SAFETY: 以数据文件方式加载，不执行其中代码。
    let module = unsafe {
        LoadLibraryExW(
            windows::core::PCWSTR(path_w.as_ptr()),
            None,
            LOAD_LIBRARY_AS_DATAFILE,
        )
    }
    .map_err(|e| format!("LoadLibraryEx 失败（{}）", e.code().0))?;
    let name_w = wide(name);
    // SAFETY: 字符串以 NUL 结尾；模块句柄来自本次加载。
    let resource = unsafe {
        FindResourceW(
            Some(module),
            windows::core::PCWSTR(name_w.as_ptr()),
            rcdata_type(),
        )
    };
    let result = if resource.0.is_null() {
        Ok(None)
    } else {
        // SAFETY: 资源句柄有效。
        let size = unsafe { SizeofResource(Some(module), resource) };
        if size == 0 {
            Ok(None)
        } else {
            // SAFETY: 资源数据在模块卸载前有效。
            let loaded = unsafe { LoadResource(Some(module), resource) }
                .map_err(|e| format!("LoadResource 失败（{}）", e.code().0))?;
            let data = unsafe { LockResource(loaded) };
            if data.is_null() {
                Err("LockResource 返回空指针".to_string())
            } else {
                // SAFETY: 长度来自 SizeofResource。
                let bytes = unsafe { std::slice::from_raw_parts(data as *const u8, size as usize) };
                Ok(Some(bytes.to_vec()))
            }
        }
    };
    // SAFETY: 模块由本次加载取得，只释放一次。
    unsafe {
        let _ = FreeLibrary(module);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_absent_in_plain_dev_build() {
        // 没有 MKA_PLAYER_TEMPLATE 时应当明确报告“不可用”，而不是假装能导出。
        let info = template_info();
        if info.bytes == 0 {
            assert!(!info.available);
            let package = PlayerPackage {
                config: Default::default(),
                doc: mka_format::MacroDoc::empty(),
            };
            let err = export_package(&package, Path::new("never-created.exe")).unwrap_err();
            assert!(matches!(err, ExportError::NoTemplate));
        }
    }
}
