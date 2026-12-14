//! 实机调度测量（A02 的“计划时间 / 实际调度时间”部分）。
//!
//! 默认忽略：需要真实系统定时器，且会占用几秒 CPU。
//! 运行：`cargo test -p mka-win --release --test timing -- --ignored --nocapture`

use mka_core::{CancelToken, TaskEnv, WaitOutcome};
use mka_win::WinEnv;

#[allow(clippy::type_complexity)]
fn measure(interval_us: u64, total_us: u64) -> (usize, f64, f64, f64, f64) {
    let env = WinEnv::new().expect("创建等待环境");
    let cancel = CancelToken::new();
    env.attach(&cancel);
    let origin = env.now_us();
    let ticks = (total_us / interval_us).max(1);
    let mut deltas: Vec<f64> = Vec::with_capacity(ticks as usize);
    let mut last = origin;
    for k in 1..=ticks {
        let deadline = origin + k * interval_us;
        match env.wait_until(deadline, &cancel) {
            WaitOutcome::Reached => {}
            WaitOutcome::Cancelled => break,
        }
        let now = env.now_us();
        deltas.push((now - last) as f64);
        last = now;
    }
    let count = deltas.len();
    if count == 0 {
        return (0, 0.0, 0.0, 0.0, 0.0);
    }
    let mean = deltas.iter().sum::<f64>() / count as f64;
    let min = deltas.iter().cloned().fold(f64::MAX, f64::min);
    let max = deltas.iter().cloned().fold(f64::MIN, f64::max);
    let mut sorted = deltas;
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p95 = sorted[((count as f64 * 0.95) as usize).min(count - 1)];
    (count, mean, min, max, p95)
}

#[test]
#[ignore = "实机调度测量，需要真实系统定时器"]
fn schedule_accuracy() {
    let env = WinEnv::new().expect("创建等待环境");
    println!(
        "高精度可等待定时器：{}",
        if env.is_high_resolution() {
            "可用"
        } else {
            "不可用（已降级）"
        }
    );
    drop(env);
    for (interval_us, total_us, rounds) in [(100_000u64, 3_000_000u64, 3), (10_000, 3_000_000, 3)] {
        for round in 1..=rounds {
            let (count, mean, min, max, p95) = measure(interval_us, total_us);
            println!(
                "间隔 {interval_us} µs 第 {round} 轮：{count} 个节拍，平均 {mean:.1} µs，最小 {min:.1} µs，最大 {max:.1} µs，P95 {p95:.1} µs"
            );
        }
    }
}
