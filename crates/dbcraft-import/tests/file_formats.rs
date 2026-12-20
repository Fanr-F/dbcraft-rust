mod common;

use common::qr;
use dbcraft_core::DbValue;
use dbcraft_export::to_xlsx;
use dbcraft_import::{LogicalType, parse_csv, parse_json, parse_xlsx};
use rust_xlsxwriter::Workbook;

#[test]
fn csv_01_parses_bom_crlf_quotes_and_embedded_newlines() {
    let csv = "\u{feff}id,note\r\n1,\"a,b\"\r\n2,\"say \"\"hi\"\"\"\r\n3,\"line1\nline2\"\r\n";
    let data = parse_csv(csv.as_bytes(), true).unwrap();
    assert_eq!(data.columns, vec!["id", "note"]);
    assert_eq!(data.types, vec![LogicalType::Integer, LogicalType::Text]);
    assert_eq!(
        data.rows,
        vec![
            vec![DbValue::Integer(1), DbValue::Text("a,b".into())],
            vec![DbValue::Integer(2), DbValue::Text("say \"hi\"".into())],
            vec![DbValue::Integer(3), DbValue::Text("line1\nline2".into())],
        ]
    );
}

#[test]
fn csv_02_distinguishes_null_and_empty_string() {
    let csv = "id,note\n1,\n2,\"\"\n3,";
    let as_null = parse_csv(csv.as_bytes(), true).unwrap();
    assert_eq!(as_null.types, vec![LogicalType::Integer, LogicalType::Text]);
    assert_eq!(
        as_null.rows,
        vec![
            vec![DbValue::Integer(1), DbValue::Null],
            vec![DbValue::Integer(2), DbValue::Text(String::new())],
            vec![DbValue::Integer(3), DbValue::Null],
        ]
    );

    let kept = parse_csv(csv.as_bytes(), false).unwrap();
    assert_eq!(kept.types, vec![LogicalType::Integer, LogicalType::Text]);
    assert_eq!(
        kept.rows,
        vec![
            vec![DbValue::Integer(1), DbValue::Text(String::new())],
            vec![DbValue::Integer(2), DbValue::Text(String::new())],
            vec![DbValue::Integer(3), DbValue::Text(String::new())],
        ]
    );
}

#[test]
fn csv_03_infers_types_and_protects_leading_zeros() {
    let csv = "\
a,b,c,d,e,f
-5,1.5,001,1,x,
10,2.25,002,2,y,
";
    let data = parse_csv(csv.as_bytes(), true).unwrap();
    assert_eq!(
        data.columns,
        vec!["a", "b", "c", "d", "e", "f"]
    );
    assert_eq!(
        data.types,
        vec![
            LogicalType::Integer,
            LogicalType::Real,
            LogicalType::Text,
            LogicalType::Integer,
            LogicalType::Text,
            LogicalType::Text,
        ]
    );
    assert_eq!(
        data.rows[0],
        vec![
            DbValue::Integer(-5),
            DbValue::Real(1.5),
            DbValue::Text("001".into()),
            DbValue::Integer(1),
            DbValue::Text("x".into()),
            DbValue::Null,
        ]
    );

    let mixed = parse_csv(b"v\n1\n1.5\n", true).unwrap();
    assert_eq!(mixed.types, vec![LogicalType::Real]);
    assert_eq!(mixed.rows[0][0], DbValue::Real(1.0));
    assert_eq!(mixed.rows[1][0], DbValue::Real(1.5));

    let text_mixed = parse_csv(b"v\n1\nx\n", true).unwrap();
    assert_eq!(text_mixed.types, vec![LogicalType::Text]);
    assert_eq!(text_mixed.rows[0][0], DbValue::Text("1".into()));

    let booleans = parse_csv(b"v\ntrue\nfalse\n", true).unwrap();
    assert_eq!(booleans.types, vec![LogicalType::Text]);
    assert_eq!(booleans.rows[0][0], DbValue::Text("true".into()));
}

#[test]
fn csv_04_rejects_bad_input_with_location() {
    assert!(parse_csv(b"", true).unwrap_err().contains("CSV 为空"));
    let duplicate = parse_csv(b"id,id\n1,2\n", true).unwrap_err();
    assert!(duplicate.contains("重复") && duplicate.contains("id"), "{duplicate}");
    let empty_header = parse_csv(b"id,\n1,2\n", true).unwrap_err();
    assert!(empty_header.contains("表头"), "{empty_header}");
    let mismatch = parse_csv(b"a,b\n1\n", true).unwrap_err();
    assert!(mismatch.contains("第 2 行"), "{mismatch}");
    let unclosed = parse_csv(b"a,b\n1,\"oops\n", true).unwrap_err();
    assert!(unclosed.contains("引号"), "{unclosed}");
    let trailing = parse_csv(b"a,b\n1,\"x\"y\n", true).unwrap_err();
    assert!(trailing.contains("引号"), "{trailing}");
    let bare_quote = parse_csv(b"a,b\n1,x\"y\n", true).unwrap_err();
    assert!(bare_quote.contains("引号"), "{bare_quote}");
    let invalid_utf8 = parse_csv(&[0xff, 0xfe, b'\n'], true).unwrap_err();
    assert!(invalid_utf8.contains("UTF-8"), "{invalid_utf8}");
}

#[test]
fn csv_05_ignores_blank_lines_and_handles_header_only() {
    let csv = "\na,b\n\n1,2\n\n\n";
    let data = parse_csv(csv.as_bytes(), true).unwrap();
    assert_eq!(data.rows, vec![vec![DbValue::Integer(1), DbValue::Integer(2)]]);

    let header_only = parse_csv(b"a,b\n", true).unwrap();
    assert_eq!(header_only.columns, vec!["a", "b"]);
    assert_eq!(header_only.types, vec![LogicalType::Text, LogicalType::Text]);
    assert!(header_only.rows.is_empty());
}

#[test]
fn json_01_parses_object_arrays_with_union_columns() {
    let json = r#"[
        {"id": 1, "name": "a", "price": 1.5, "ok": true, "meta": {"x": 1}, "tags": ["x", "y"]},
        {"id": 2, "name": null, "price": 2.5, "ok": false}
    ]"#;
    let data = parse_json(json.as_bytes()).unwrap();
    assert_eq!(
        data.columns,
        vec!["id", "name", "price", "ok", "meta", "tags"]
    );
    assert_eq!(
        data.types,
        vec![
            LogicalType::Integer,
            LogicalType::Text,
            LogicalType::Real,
            LogicalType::Boolean,
            LogicalType::Text,
            LogicalType::Text,
        ]
    );
    assert_eq!(data.rows[0][0], DbValue::Integer(1));
    assert_eq!(data.rows[0][1], DbValue::Text("a".into()));
    assert_eq!(data.rows[0][2], DbValue::Real(1.5));
    assert_eq!(data.rows[0][3], DbValue::Integer(1));
    assert_eq!(data.rows[0][4], DbValue::Text("{\"x\":1}".into()));
    assert_eq!(data.rows[0][5], DbValue::Text("[\"x\",\"y\"]".into()));
    assert_eq!(data.rows[1][1], DbValue::Null);
    assert_eq!(data.rows[1][3], DbValue::Integer(0));
    assert_eq!(data.rows[1][4], DbValue::Null);
    assert_eq!(data.rows[1][5], DbValue::Null);
}

#[test]
fn json_02_handles_mixed_columns_and_large_numbers() {
    let real_mix = parse_json(br#"[{"x": 1}, {"x": 2.5}]"#).unwrap();
    assert_eq!(real_mix.types, vec![LogicalType::Real]);
    assert_eq!(real_mix.rows[0][0], DbValue::Real(1.0));
    assert_eq!(real_mix.rows[1][0], DbValue::Real(2.5));

    let text_mix = parse_json(br#"[{"x": 1}, {"x": "a"}]"#).unwrap();
    assert_eq!(text_mix.types, vec![LogicalType::Text]);
    assert_eq!(text_mix.rows[0][0], DbValue::Text("1".into()));
    assert_eq!(text_mix.rows[1][0], DbValue::Text("a".into()));

    let bool_number = parse_json(br#"[{"x": true}, {"x": 1}]"#).unwrap();
    assert_eq!(bool_number.types, vec![LogicalType::Text]);
    assert_eq!(bool_number.rows[0][0], DbValue::Text("true".into()));
    assert_eq!(bool_number.rows[1][0], DbValue::Text("1".into()));

    let all_null = parse_json(br#"[{"x": null}, {"x": null}]"#).unwrap();
    assert_eq!(all_null.types, vec![LogicalType::Text]);
    assert_eq!(all_null.rows[0][0], DbValue::Null);

    let big = parse_json(br#"[{"x": 18446744073709551615}]"#).unwrap();
    assert_eq!(big.types, vec![LogicalType::Real]);
    matches!(big.rows[0][0], DbValue::Real(_));
}

#[test]
fn json_03_rejects_invalid_documents() {
    let bad = parse_json(b"{").unwrap_err();
    assert!(bad.contains("JSON"), "{bad}");
    let root_object = parse_json(br#"{"a": 1}"#).unwrap_err();
    assert!(root_object.contains("对象数组"), "{root_object}");
    let empty = parse_json(b"[]").unwrap_err();
    assert!(empty.contains("空"), "{empty}");
    let not_object = parse_json(br#"[{"a": 1}, 2]"#).unwrap_err();
    assert!(not_object.contains("第 2 项"), "{not_object}");
}

#[test]
fn xlsx_01_roundtrips_exported_workbook() {
    let columns = vec![
        "id".to_string(),
        "name".to_string(),
        "amount".to_string(),
        "note".to_string(),
    ];
    let rows = vec![
        vec![
            DbValue::Integer(1),
            DbValue::Text("中文".into()),
            DbValue::Real(1.5),
            DbValue::Null,
        ],
        vec![
            DbValue::Integer(2),
            DbValue::Text("a,b".into()),
            DbValue::Real(2.25),
            DbValue::Text("x".into()),
        ],
    ];
    let bytes = to_xlsx(&columns, &rows).unwrap();
    let data = parse_xlsx(&bytes).unwrap();
    assert_eq!(data.columns, columns);
    assert_eq!(
        data.types,
        vec![
            LogicalType::Integer,
            LogicalType::Text,
            LogicalType::Real,
            LogicalType::Text,
        ]
    );
    assert_eq!(data.rows, rows);
}

#[test]
fn xlsx_02_reads_booleans_and_mixed_numbers() {
    let mut workbook = Workbook::new();
    let sheet = workbook.add_worksheet();
    sheet.write_string(0, 0, "flag").unwrap();
    sheet.write_string(0, 1, "num").unwrap();
    sheet.write_string(0, 2, "mixed").unwrap();
    sheet.write_string(0, 3, "text").unwrap();
    sheet.write_boolean(1, 0, true).unwrap();
    sheet.write_number(1, 1, 10.0).unwrap();
    sheet.write_number(1, 2, 1.0).unwrap();
    sheet.write_string(1, 3, "hello").unwrap();
    sheet.write_boolean(2, 0, false).unwrap();
    sheet.write_number(2, 1, 20.0).unwrap();
    sheet.write_number(2, 2, 2.5).unwrap();
    sheet.write_string(2, 3, "世界").unwrap();
    let bytes = workbook.save_to_buffer().unwrap();

    let data = parse_xlsx(&bytes).unwrap();
    assert_eq!(data.columns, vec!["flag", "num", "mixed", "text"]);
    assert_eq!(
        data.types,
        vec![
            LogicalType::Boolean,
            LogicalType::Integer,
            LogicalType::Real,
            LogicalType::Text,
        ]
    );
    assert_eq!(data.rows[0][0], DbValue::Integer(1));
    assert_eq!(data.rows[1][0], DbValue::Integer(0));
    assert_eq!(data.rows[0][1], DbValue::Integer(10));
    assert_eq!(data.rows[0][2], DbValue::Real(1.0));
    assert_eq!(data.rows[1][2], DbValue::Real(2.5));
    assert_eq!(data.rows[0][3], DbValue::Text("hello".into()));
    assert_eq!(data.rows[1][3], DbValue::Text("世界".into()));
}

#[test]
fn xlsx_03_rejects_invalid_workbooks() {
    let error = parse_xlsx(b"not a zip file").unwrap_err();
    assert!(error.contains("XLSX"), "{error}");
    let error = parse_xlsx(&[0x50, 0x4b, 0x03, 0x04, 0, 0]).unwrap_err();
    assert!(error.contains("XLSX"), "{error}");
}

#[test]
fn xlsx_04_rejects_empty_or_invalid_headers() {
    let mut empty = Workbook::new();
    empty.add_worksheet();
    let bytes = empty.save_to_buffer().unwrap();
    let error = parse_xlsx(&bytes).unwrap_err();
    assert!(error.contains("表头") || error.contains("为空"), "{error}");

    let mut duplicate = Workbook::new();
    let sheet = duplicate.add_worksheet();
    sheet.write_string(0, 0, "a").unwrap();
    sheet.write_string(0, 1, "a").unwrap();
    sheet.write_number(1, 0, 1.0).unwrap();
    sheet.write_number(1, 1, 2.0).unwrap();
    let bytes = duplicate.save_to_buffer().unwrap();
    let error = parse_xlsx(&bytes).unwrap_err();
    assert!(error.contains("重复"), "{error}");

    let mut gap = Workbook::new();
    let sheet = gap.add_worksheet();
    sheet.write_string(0, 0, "a").unwrap();
    sheet.write_string(0, 2, "b").unwrap();
    sheet.write_number(1, 0, 1.0).unwrap();
    sheet.write_number(1, 2, 2.0).unwrap();
    let bytes = gap.save_to_buffer().unwrap();
    let error = parse_xlsx(&bytes).unwrap_err();
    assert!(error.contains("表头"), "{error}");

    let _ = qr(&[], vec![]);
}
