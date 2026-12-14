//! 把固定播放器模板作为构建输入嵌入 mka-export。
//!
//! - 普通开发构建：没有 `MKA_PLAYER_TEMPLATE` 时嵌入一个 0 长度占位，
//!   主程序据此禁用“编译”并说明原因；
//! - 正式发布（tools/release.ps1）：先构建播放器，再通过该环境变量传入路径，
//!   模板变化会触发重新构建；缺失模板时发布脚本直接失败。
//!
//! 注意：这里绝不调用 cargo（避免 build.rs 递归调用 Cargo）。

use std::path::PathBuf;

fn main() {
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let target = out_dir.join("player_template.bin");
    let meta = out_dir.join("player_template.meta");

    println!("cargo:rerun-if-env-changed=MKA_PLAYER_TEMPLATE");
    println!("cargo:rerun-if-env-changed=MKA_PLAYER_TEMPLATE_REQUIRED");

    let template = std::env::var_os("MKA_PLAYER_TEMPLATE").map(PathBuf::from);
    match template {
        Some(path) if path.is_file() => {
            println!("cargo:rerun-if-changed={}", path.display());
            let bytes = std::fs::read(&path).expect("读取播放器模板失败");
            std::fs::write(&target, &bytes).expect("写入模板副本失败");
            let checksum = fnv1a64(&bytes);
            std::fs::write(
                &meta,
                format!("bytes={}\nfnv1a64={checksum:016x}\n", bytes.len()),
            )
            .expect("写入模板元数据失败");
            println!(
                "cargo:warning=已嵌入播放器模板 {}（{} 字节）",
                path.display(),
                bytes.len()
            );
        }
        _ => {
            std::fs::write(&target, []).expect("写入空模板失败");
            std::fs::write(&meta, "bytes=0\nfnv1a64=0000000000000000\n").expect("写入元数据失败");
            if std::env::var_os("MKA_PLAYER_TEMPLATE_REQUIRED").is_some() {
                panic!("正式发布必须提供 MKA_PLAYER_TEMPLATE（播放器模板），当前缺失");
            }
        }
    }
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
