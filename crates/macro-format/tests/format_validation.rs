//! 覆盖任务书 A05 的合法与非法夹具。

use mka_format::{BlockedKeys, MacroError, ScanKey, from_slice, parse_json};

const SAMPLE: &str = r#"{
  "version": 1,
  "name": "左键测试",
  "duration_us": 1000000,
  "client": {"width_px": 800, "height_px": 600, "dpi": 96},
  "desktop": {"x": 0, "y": 0, "width_px": 1920, "height_px": 1080},
  "events": [
    {"t_us": 0, "kind": "move", "x": 240, "y": 160},
    {"t_us": 120000, "kind": "button_down", "button": "left", "x": 240, "y": 160},
    {"t_us": 200000, "kind": "button_up", "button": "left", "x": 240, "y": 160}
  ]
}"#;

fn parse(text: &str) -> Result<mka_format::MacroDoc, MacroError> {
    parse_json(text, &BlockedKeys::default())
}

#[test]
fn sample_parses_and_roundtrips() {
    let doc = parse(SAMPLE).expect("示例应合法");
    assert_eq!(doc.duration_us, 1_000_000);
    assert_eq!(doc.event_count(), 3);
    assert_eq!(doc.client.width_px, 800);

    let json = mka_format::to_json_pretty(&doc).expect("序列化");
    let again = parse(&json).expect("往返后仍合法");
    assert_eq!(doc, again);
}

#[test]
fn rejects_unknown_version() {
    let text = SAMPLE.replace("\"version\": 1", "\"version\": 2");
    assert!(matches!(
        parse(&text),
        Err(MacroError::UnsupportedVersion(2))
    ));
}

#[test]
fn rejects_unknown_field() {
    let text = SAMPLE.replace(
        "\"version\": 1,",
        "\"version\": 1, \"script\": \"calc.exe\",",
    );
    assert!(matches!(parse(&text), Err(MacroError::Field { .. })));
}

#[test]
fn rejects_unknown_event_kind() {
    let text = SAMPLE.replace("\"kind\": \"move\"", "\"kind\": \"shell_exec\"");
    match parse(&text) {
        Err(MacroError::Event { index, .. }) => assert_eq!(index, 0),
        other => panic!("期望事件错误，实际 {other:?}"),
    }
}

#[test]
fn rejects_time_regression() {
    let text = SAMPLE.replace("\"t_us\": 200000", "\"t_us\": 1000");
    match parse(&text) {
        Err(MacroError::Event { index, message }) => {
            assert_eq!(index, 2);
            assert!(message.contains("时间逆序"), "{message}");
        }
        other => panic!("期望时间逆序错误，实际 {other:?}"),
    }
}

#[test]
fn rejects_time_beyond_duration() {
    let text = SAMPLE.replace("\"t_us\": 200000", "\"t_us\": 2000000");
    match parse(&text) {
        Err(MacroError::Event { message, .. }) => {
            assert!(message.contains("超出总时长"), "{message}")
        }
        other => panic!("期望超出总时长错误，实际 {other:?}"),
    }
}

#[test]
fn rejects_out_of_client_coordinates() {
    let text = SAMPLE.replace("\"x\": 240, \"y\": 160}", "\"x\": 9000, \"y\": 160}");
    assert!(matches!(parse(&text), Err(MacroError::Event { .. })));
}

#[test]
fn rejects_unbalanced_button() {
    let text = SAMPLE.replace(
        r#"{"t_us": 200000, "kind": "button_up", "button": "left", "x": 240, "y": 160}"#,
        r#"{"t_us": 200000, "kind": "wheel", "axis": "vertical", "delta": 120, "x": 240, "y": 160}"#,
    );
    match parse(&text) {
        Err(MacroError::Event { message, .. }) => {
            assert!(message.contains("未释放"), "{message}");
        }
        other => panic!("期望未释放错误，实际 {other:?}"),
    }
}

#[test]
fn rejects_button_up_without_down() {
    let text = SAMPLE.replace("\"kind\": \"button_down\"", "\"kind\": \"button_up\"");
    assert!(matches!(parse(&text), Err(MacroError::Event { .. })));
}

#[test]
fn rejects_repeat_without_down() {
    let text = SAMPLE.replace(
        r#"{"t_us": 0, "kind": "move", "x": 240, "y": 160}"#,
        r#"{"t_us": 0, "kind": "key_down", "scan_code": 30, "extended": false, "repeat": true}"#,
    );
    match parse(&text) {
        Err(MacroError::Event { index, message }) => {
            assert_eq!(index, 0);
            assert!(message.contains("自动重复"), "{message}");
        }
        other => panic!("期望重复键错误，实际 {other:?}"),
    }
}

#[test]
fn rejects_balanced_key_sequence_with_wrong_order() {
    let text = SAMPLE.replace(
        r#"{"t_us": 0, "kind": "move", "x": 240, "y": 160}"#,
        r#"{"t_us": 0, "kind": "key_up", "scan_code": 30, "extended": false}"#,
    );
    assert!(matches!(parse(&text), Err(MacroError::Event { .. })));
}

#[test]
fn rejects_hotkey_collision() {
    let text = SAMPLE.replace(
        r#"{"t_us": 0, "kind": "move", "x": 240, "y": 160}"#,
        r#"{"t_us": 0, "kind": "key_down", "scan_code": 64, "extended": false, "repeat": false}"#,
    )
    .replace(
        r#"{"t_us": 200000, "kind": "button_up", "button": "left", "x": 240, "y": 160}"#,
        r#"{"t_us": 200000, "kind": "key_up", "scan_code": 64, "extended": false}"#,
    );
    let blocked = BlockedKeys::new(vec![ScanKey::new(64, false)]);
    match parse_json(&text, &blocked) {
        Err(MacroError::HotkeyCollision { index, .. }) => assert_eq!(index, 0),
        other => panic!("期望热键冲突，实际 {other:?}"),
    }
}

#[test]
fn rejects_too_many_events_by_header_check() {
    let events = vec![r#"{"t_us":0,"kind":"move","x":0,"y":0}"#; 500_001].join(",");
    let body = format!(
        "{{\"version\":1,\"name\":\"\",\"duration_us\":10,\"client\":{{\"width_px\":10,\"height_px\":10,\"dpi\":96}},\"desktop\":{{\"x\":0,\"y\":0,\"width_px\":10,\"height_px\":10}},\"events\":[{events}]}}"
    );
    assert!(matches!(
        parse(&body),
        Err(MacroError::TooManyEvents { .. })
    ));
}

#[test]
fn rejects_oversized_file_before_parsing() {
    let big = vec![b' '; (mka_format::MAX_FILE_BYTES + 1) as usize];
    assert!(matches!(
        from_slice(&big, &BlockedKeys::default()),
        Err(MacroError::TooLarge { .. })
    ));
}

#[test]
fn rejects_non_utf8() {
    let bytes = vec![0xFF, 0xFE, 0x00, 0x41];
    assert!(matches!(
        from_slice(&bytes, &BlockedKeys::default()),
        Err(MacroError::Json(_))
    ));
}
