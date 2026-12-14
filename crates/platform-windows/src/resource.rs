//! PE 资源（RCDATA）读写：播放器读取自己的数据包，导出器把它写进模板副本。

use crate::WinError;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::Win32::Foundation::{HMODULE, HRSRC};
use windows::core::PCWSTR;

/// `RT_RCDATA` 的资源类型值（Win32 里用整数 `10` 表示，避免依赖额外特性开关）。
fn rcdata_type() -> PCWSTR {
    PCWSTR(10usize as _)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_path(path: &Path) -> Vec<u16> {
    OsStr::new(path.as_os_str())
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn find(module: HMODULE, name: &str) -> Option<HRSRC> {
    use windows::Win32::System::LibraryLoader::FindResourceW;
    let name_w = wide(name);
    // SAFETY: 字符串以 NUL 结尾并在调用期间有效；模块句柄来自本次加载。
    let resource = unsafe { FindResourceW(Some(module), PCWSTR(name_w.as_ptr()), rcdata_type()) };
    if resource.0.is_null() {
        None
    } else {
        Some(resource)
    }
}

fn read_from_module(module: HMODULE, name: &str) -> Result<Option<Vec<u8>>, WinError> {
    use windows::Win32::System::LibraryLoader::{LoadResource, LockResource, SizeofResource};

    let Some(resource) = find(module, name) else {
        return Ok(None);
    };
    // SAFETY: 资源句柄刚由 FindResourceW 取得。
    let size = unsafe { SizeofResource(Some(module), resource) };
    if size == 0 {
        return Ok(None);
    }
    // SAFETY: 同上；LoadResource 返回的句柄不需要释放。
    let loaded =
        unsafe { LoadResource(Some(module), resource) }.map_err(|_| WinError::new("加载资源"))?;
    // SAFETY: 锁定资源内存，指针在模块卸载前有效。
    let data = unsafe { LockResource(loaded) };
    if data.is_null() {
        return Err(WinError::with_code("锁定资源", 0));
    }
    // SAFETY: 长度来自 SizeofResource，指针由系统给出。
    let bytes = unsafe { std::slice::from_raw_parts(data as *const u8, size as usize) };
    Ok(Some(bytes.to_vec()))
}

/// 从“当前进程映像”读取一个 RCDATA 资源。不存在返回 `Ok(None)`。
pub fn read_own_resource(name: &str) -> Result<Option<Vec<u8>>, WinError> {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    // SAFETY: 传 None 取当前进程主模块句柄。
    let module = unsafe { GetModuleHandleW(None) }.map_err(|_| WinError::new("取模块句柄"))?;
    read_from_module(module, name)
}

/// 从磁盘上的 PE 文件读取一个 RCDATA 资源（导出后校验用）。
pub fn read_resource_from_file(path: &Path, name: &str) -> Result<Option<Vec<u8>>, WinError> {
    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_AS_DATAFILE, LoadLibraryExW};

    let path_w = wide_path(path);
    // SAFETY: 路径以 NUL 结尾；以数据文件方式加载只读资源，不会执行其中代码。
    let module = unsafe { LoadLibraryExW(PCWSTR(path_w.as_ptr()), None, LOAD_LIBRARY_AS_DATAFILE) }
        .map_err(|_| WinError::new("以数据文件方式加载 PE"))?;
    let result = read_from_module(module, name);
    // SAFETY: module 由本次 LoadLibraryExW 取得，只释放一次。
    unsafe {
        let _ = FreeLibrary(module);
    }
    result
}

/// 把资源写进目标文件（覆盖同名 RCDATA 资源）。
///
/// 调用方必须先准备好一份临时副本，本函数只负责写资源。
pub fn write_resource(path: &Path, name: &str, data: &[u8]) -> Result<(), WinError> {
    use windows::Win32::System::LibraryLoader::{
        BeginUpdateResourceW, EndUpdateResourceW, UpdateResourceW,
    };

    let path_w = wide_path(path);
    // SAFETY: 路径以 NUL 结尾且文件存在可写；bdeleteexistingresources = false 保留其它资源。
    let handle = unsafe { BeginUpdateResourceW(PCWSTR(path_w.as_ptr()), false) }
        .map_err(|_| WinError::new("打开 PE 资源段"))?;

    let name_w = wide(name);
    // SAFETY: 句柄有效；数据指针与长度匹配；语言使用中性 0。
    let updated = unsafe {
        UpdateResourceW(
            handle,
            rcdata_type(),
            PCWSTR(name_w.as_ptr()),
            0,
            Some(data.as_ptr() as *const core::ffi::c_void),
            data.len() as u32,
        )
    };
    if updated.is_err() {
        // SAFETY: 丢弃未提交的资源更新。
        unsafe {
            let _ = EndUpdateResourceW(handle, true);
        }
        return Err(WinError::new("写入 PE 资源"));
    }
    // SAFETY: 提交更新（fdiscard = false）。
    unsafe { EndUpdateResourceW(handle, false) }.map_err(|_| WinError::new("提交 PE 资源"))
}
