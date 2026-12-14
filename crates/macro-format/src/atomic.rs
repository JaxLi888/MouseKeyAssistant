use std::path::{Path, PathBuf};

/// 原子写失败的原因。
#[derive(Debug, thiserror::Error)]
pub enum AtomicWriteError {
    #[error("无法创建临时文件：{0}")]
    Temp(std::io::Error),
    #[error("写入失败：{0}")]
    Write(std::io::Error),
    #[error("替换目标文件失败：{0}（原文件保持不变）")]
    Replace(std::io::Error),
}

fn temp_path(target: &Path) -> PathBuf {
    let mut name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "mka".to_string());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    name.push_str(&format!(".tmp-{}-{nanos}", std::process::id()));
    target.with_file_name(name)
}

/// 同目录临时文件写完并刷盘后才替换目标；任一步失败都保留原文件。
///
/// 同一目录保证 `.rename` 不跨卷；Windows 上 `std::fs::rename` 会替换已存在的目标。
pub fn write_atomic(target: &Path, bytes: &[u8]) -> Result<(), AtomicWriteError> {
    let tmp = temp_path(target);
    let result = (|| -> Result<(), AtomicWriteError> {
        {
            use std::io::Write;
            let mut file = std::fs::File::create(&tmp).map_err(AtomicWriteError::Temp)?;
            file.write_all(bytes).map_err(AtomicWriteError::Write)?;
            file.sync_all().map_err(AtomicWriteError::Write)?;
        }
        std::fs::rename(&tmp, target).map_err(AtomicWriteError::Replace)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}
