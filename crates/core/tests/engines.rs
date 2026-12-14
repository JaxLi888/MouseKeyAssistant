//! 核心引擎测试：虚拟时钟 + 内存接收器，不触碰真实桌面。

use mka_core::env::{TaskTarget, VirtualClock};
use mka_core::{
    CancelToken, ClickParams, InjectedInput, InputError, InputSink, PlaybackParams, RecordLimits,
    RecordSession, Rounds, TargetLost, TaskError, run_clicker, run_playback, scaled_deadline_us,
};
use mka_format::{ClientGeom, DesktopGeom, Event, EventKind, MacroDoc, MouseButton, WheelAxis};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Default)]
struct CountingSink {
    sent: Vec<InjectedInput>,
    release_calls: usize,
}

impl InputSink for CountingSink {
    fn send(&mut self, input: InjectedInput) -> Result<(), InputError> {
        self.sent.push(input);
        Ok(())
    }

    fn release_all(&mut self) -> Result<(), InputError> {
        self.release_calls += 1;
        Ok(())
    }
}

struct PlainTarget {
    over_self: AtomicBool,
    fail_at: AtomicUsize,
    checks: AtomicUsize,
}

impl PlainTarget {
    fn new() -> Self {
        Self {
            over_self: AtomicBool::new(false),
            fail_at: AtomicUsize::new(usize::MAX),
            checks: AtomicUsize::new(0),
        }
    }
}

impl TaskTarget for PlainTarget {
    fn verify(&self) -> Result<(), TargetLost> {
        let n = self.checks.fetch_add(1, Ordering::SeqCst);
        if n >= self.fail_at.load(Ordering::SeqCst) {
            return Err(TargetLost::FocusLost);
        }
        Ok(())
    }

    fn cursor_over_self(&self) -> bool {
        self.over_self.load(Ordering::SeqCst)
    }
}

fn sample_doc(duration_us: u64) -> MacroDoc {
    MacroDoc {
        version: 1,
        name: "左键测试".into(),
        duration_us,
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
    }
}

#[test]
fn clicker_counts_complete_pairs_for_all_buttons() {
    for button in MouseButton::ALL {
        let clock = VirtualClock::new();
        let mut sink = CountingSink::default();
        let target = PlainTarget::new();
        let cancel = CancelToken::new();
        let cancel2 = cancel.clone();
        let report = run_clicker(
            &clock,
            &mut sink,
            &target,
            &ClickParams {
                button,
                interval_ms: 100,
            },
            &cancel,
            |progress| {
                if progress.clicks >= 5 {
                    cancel2.cancel();
                }
            },
        )
        .expect("连点应当正常结束");
        assert_eq!(report.clicks, 5, "{button:?}");
        assert!(report.cancelled);
        assert_eq!(sink.sent.len(), 10, "每次点击一按一放");
        assert!(matches!(sink.sent[0], InjectedInput::ButtonDown(b) if b == button));
        assert_eq!(sink.release_calls, 1, "收尾必须释放一次");
    }
}

#[test]
fn clicker_rejects_bad_intervals() {
    let clock = VirtualClock::new();
    let mut sink = CountingSink::default();
    let target = PlainTarget::new();
    let cancel = CancelToken::new();
    for interval_ms in [0u64, 3_600_001] {
        let err = run_clicker(
            &clock,
            &mut sink,
            &target,
            &ClickParams {
                button: MouseButton::Left,
                interval_ms,
            },
            &cancel,
            |_| {},
        )
        .unwrap_err();
        assert!(matches!(err, TaskError::BadParams(_)), "{interval_ms}");
    }
    assert!(sink.sent.is_empty());
}

#[test]
fn clicker_skips_ticks_when_lagging() {
    let clock = VirtualClock::with_lag(2_500);
    let mut sink = CountingSink::default();
    let target = PlainTarget::new();
    let cancel = CancelToken::new();
    let cancel2 = cancel.clone();
    let report = run_clicker(
        &clock,
        &mut sink,
        &target,
        &ClickParams {
            button: MouseButton::Left,
            interval_ms: 1,
        },
        &cancel,
        |progress| {
            if progress.clicks >= 2 {
                cancel2.cancel();
            }
        },
    )
    .expect("连点应当正常结束");
    assert!(report.dropped_ticks > 0, "落后时必须跳过节拍而不是补点");
    assert!(report.clicks >= 1);
}

#[test]
fn clicker_does_not_click_own_window() {
    let clock = VirtualClock::new();
    let mut sink = CountingSink::default();
    let target = PlainTarget::new();
    target.over_self.store(true, Ordering::SeqCst);
    let cancel = CancelToken::new();
    let cancel2 = cancel.clone();
    let report = run_clicker(
        &clock,
        &mut sink,
        &target,
        &ClickParams {
            button: MouseButton::Left,
            interval_ms: 10,
        },
        &cancel,
        |progress| {
            if progress.skipped_self >= 3 {
                cancel2.cancel();
            }
        },
    )
    .expect("连点应当正常结束");
    assert_eq!(report.clicks, 0);
    assert!(report.skipped_self >= 3);
    assert!(sink.sent.is_empty());
}

#[test]
fn scaled_deadline_uses_floor_math() {
    assert_eq!(scaled_deadline_us(10_000_000, 1, 2), 20_000_000);
    assert_eq!(scaled_deadline_us(10_000_000, 1, 1), 10_000_000);
    assert_eq!(scaled_deadline_us(10_000_000, 2, 1), 5_000_000);
    assert_eq!(scaled_deadline_us(10_000_000, 3, 1), 3_333_333);
    assert_eq!(scaled_deadline_us(10_000_000, 100, 1), 100_000);
}

#[test]
fn playback_planned_durations_match_acceptance_a06() {
    let doc = sample_doc(10_000_000);
    // (p, q, 期望计划微秒)
    let cases = [
        (1u32, 2u32, 20_000_000u64),
        (1, 1, 10_000_000),
        (2, 1, 5_000_000),
        (3, 1, 3_333_333),
        (100, 1, 100_000),
    ];
    for (p, q, expected) in cases {
        let clock = VirtualClock::new();
        let mut sink = CountingSink::default();
        let target = PlainTarget::new();
        let cancel = CancelToken::new();
        let report = run_playback(
            &clock,
            &mut sink,
            &target,
            &doc,
            &PlaybackParams {
                speed_p: p,
                speed_q: q,
                rounds: Rounds::Finite(1),
            },
            &cancel,
            |_| {},
        )
        .expect("回放应当成功");
        assert_eq!(report.planned_us, expected, "{p}/{q}");
        assert_eq!(report.actual_us, expected, "虚拟时钟下实际=计划 {p}/{q}");
        assert_eq!(report.events_sent, 3);
        assert_eq!(report.rounds_completed, 1);
    }
}

#[test]
fn playback_three_rounds_at_double_speed_matches_a07() {
    let doc = sample_doc(1_000_000);
    let clock = VirtualClock::new();
    let mut sink = CountingSink::default();
    let target = PlainTarget::new();
    let cancel = CancelToken::new();
    let report = run_playback(
        &clock,
        &mut sink,
        &target,
        &doc,
        &PlaybackParams {
            speed_p: 2,
            speed_q: 1,
            rounds: Rounds::Finite(3),
        },
        &cancel,
        |_| {},
    )
    .expect("回放应当成功");
    assert_eq!(report.planned_us, 1_500_000, "总计划 1.5 秒");
    assert_eq!(report.events_sent, 9, "9 个事件");
    assert_eq!(report.rounds_completed, 3);
    let clicks = sink
        .sent
        .iter()
        .filter(|i| matches!(i, InjectedInput::ButtonDown(_)))
        .count();
    assert_eq!(clicks, 3, "3 次左键按下");
    assert_eq!(sink.release_calls, 1);
}

#[test]
fn playback_cancel_mid_run_still_releases() {
    let doc = sample_doc(10_000_000);
    let clock = VirtualClock::new();
    let mut sink = CountingSink::default();
    let target = PlainTarget::new();
    let cancel = CancelToken::new();
    let cancel2 = cancel.clone();
    let report = run_playback(
        &clock,
        &mut sink,
        &target,
        &doc,
        &PlaybackParams {
            speed_p: 1,
            speed_q: 1,
            rounds: Rounds::Infinite,
        },
        &cancel,
        |progress| {
            if progress.event_index == 1 {
                cancel2.cancel();
            }
        },
    )
    .expect("取消是正常路径");
    assert!(report.cancelled);
    assert_eq!(sink.release_calls, 1, "取消后必须释放");
    assert!(report.events_sent >= 1);
}

#[test]
fn playback_rejects_empty_and_zero_duration() {
    let clock = VirtualClock::new();
    let mut sink = CountingSink::default();
    let target = PlainTarget::new();
    let cancel = CancelToken::new();
    let empty = MacroDoc::empty();
    let err = run_playback(
        &clock,
        &mut sink,
        &target,
        &empty,
        &PlaybackParams {
            speed_p: 1,
            speed_q: 1,
            rounds: Rounds::Finite(1),
        },
        &cancel,
        |_| {},
    )
    .unwrap_err();
    assert!(matches!(err, TaskError::BadParams(_)));
}

#[test]
fn playback_infinite_throttles_zero_wait_loops() {
    // 1 微秒的文档在 100× 下几乎零等待，必须节流避免空转。
    let mut doc = sample_doc(1);
    doc.events = vec![
        Event::new(0, EventKind::Move { x: 1, y: 1 }),
        Event::new(0, EventKind::Move { x: 2, y: 2 }),
    ];
    let clock = VirtualClock::new();
    let mut sink = CountingSink::default();
    let target = PlainTarget::new();
    let cancel = CancelToken::new();
    let cancel2 = cancel.clone();
    let rounds = Arc::new(AtomicUsize::new(0));
    let report = run_playback(
        &clock,
        &mut sink,
        &target,
        &doc,
        &PlaybackParams {
            speed_p: 100,
            speed_q: 1,
            rounds: Rounds::Infinite,
        },
        &cancel,
        |progress| {
            if progress.event_index == 1 {
                rounds.fetch_add(1, Ordering::SeqCst);
                if rounds.load(Ordering::SeqCst) >= 3 {
                    cancel2.cancel();
                }
            }
        },
    )
    .expect("取消是正常路径");
    assert!(report.throttled, "零等待无限循环必须被节流");
    assert!(report.cancelled);
}

#[test]
fn playback_layer_changes_fail_with_target_lost() {
    let doc = sample_doc(1_000_000);
    let clock = VirtualClock::new();
    let mut sink = CountingSink::default();
    let target = PlainTarget::new();
    target.fail_at.store(1, Ordering::SeqCst);
    let cancel = CancelToken::new();
    let err = run_playback(
        &clock,
        &mut sink,
        &target,
        &doc,
        &PlaybackParams {
            speed_p: 1,
            speed_q: 1,
            rounds: Rounds::Finite(1),
        },
        &cancel,
        |_| {},
    )
    .unwrap_err();
    assert!(matches!(err, TaskError::TargetLost(TargetLost::FocusLost)));
    assert_eq!(sink.release_calls, 1);
}

#[test]
fn playback_rejects_out_of_range_params() {
    let doc = sample_doc(1_000_000);
    let clock = VirtualClock::new();
    let mut sink = CountingSink::default();
    let target = PlainTarget::new();
    let cancel = CancelToken::new();
    for (p, q, rounds) in [
        (0u32, 1u32, Rounds::Finite(1)),
        (1, 0, Rounds::Finite(1)),
        (101, 1, Rounds::Finite(1)),
        (1, 1, Rounds::Finite(0)),
        (1, 1, Rounds::Finite(1_000_000)),
    ] {
        let err = run_playback(
            &clock,
            &mut sink,
            &target,
            &doc,
            &PlaybackParams {
                speed_p: p,
                speed_q: q,
                rounds,
            },
            &cancel,
            |_| {},
        )
        .unwrap_err();
        assert!(matches!(err, TaskError::BadParams(_)), "{p}/{q} {rounds:?}");
    }
}

#[test]
fn record_session_appends_missing_release_events() {
    let mut session = RecordSession::new(
        1_000,
        ClientGeom {
            width_px: 800,
            height_px: 600,
            dpi: 96,
        },
        DesktopGeom::default(),
        RecordLimits::default(),
    );
    session
        .push(1_000, EventKind::Move { x: 10, y: 20 })
        .unwrap();
    session
        .push(
            2_000,
            EventKind::ButtonDown {
                button: MouseButton::Left,
                x: 10,
                y: 20,
            },
        )
        .unwrap();
    session
        .push(
            3_000,
            EventKind::KeyDown {
                scan_code: 30,
                extended: false,
                repeat: false,
            },
        )
        .unwrap();
    let (doc, appended) = session.finish(11_000);
    assert!(appended, "长按中停止必须补齐释放事件");
    assert_eq!(doc.events.len(), 5);
    assert_eq!(doc.duration_us, 10_000);
    assert!(matches!(
        doc.events[3].kind,
        EventKind::ButtonUp {
            button: MouseButton::Left,
            ..
        }
    ));
    assert!(matches!(
        doc.events[4].kind,
        EventKind::KeyUp { scan_code: 30, .. }
    ));
    // 补齐后的文档必须能通过格式校验
    mka_format::validate_doc(&doc, &mka_format::BlockedKeys::default()).expect("补齐后应合法");
}

#[test]
fn record_session_times_are_monotonic_and_capped() {
    let limits = RecordLimits {
        max_events: 2,
        max_duration_us: 1_000_000,
    };
    let mut session = RecordSession::new(
        0,
        ClientGeom {
            width_px: 100,
            height_px: 100,
            dpi: 96,
        },
        DesktopGeom::default(),
        limits,
    );
    session
        .push(
            5_000,
            EventKind::Wheel {
                axis: WheelAxis::Vertical,
                delta: 120,
                x: 1,
                y: 1,
            },
        )
        .unwrap();
    // 时间回退会被校正为单调
    session
        .push(
            1_000,
            EventKind::Wheel {
                axis: WheelAxis::Horizontal,
                delta: -120,
                x: 1,
                y: 1,
            },
        )
        .unwrap();
    let err = session
        .push(9_000, EventKind::Move { x: 2, y: 2 })
        .unwrap_err();
    assert!(matches!(err, mka_core::RecordError::EventLimit(2)));
    assert!(session.is_truncated());
}
