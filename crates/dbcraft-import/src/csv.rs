use dbcraft_core::DbValue;

use crate::{LogicalType, TableData};

#[derive(Clone, Debug)]
struct Field {
    value: String,
    quoted: bool,
}

#[derive(Clone, Debug)]
struct Record {
    fields: Vec<Field>,
    line: usize,
}

/// Parses utf-8 CSV with a header row and infers column types.
pub fn parse_csv(bytes: &[u8], empty_as_null: bool) -> Result<TableData, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "CSV 不是有效的 UTF-8 文本".to_string())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.trim().is_empty() {
        return Err("CSV 为空".into());
    }
    let records = parse_records(text)?;
    let mut records = records.into_iter();
    let header = records.next().ok_or_else(|| "CSV 为空".to_string())?;

    let columns: Vec<String> = header
        .fields
        .iter()
        .map(|field| field.value.trim().to_string())
        .collect();
    if columns.iter().any(|name| name.is_empty()) {
        return Err(format!("第 {} 行表头存在空列名", header.line));
    }
    for (index, name) in columns.iter().enumerate() {
        if let Some(previous) = columns[..index]
            .iter()
            .find(|existing| existing.eq_ignore_ascii_case(name))
        {
            return Err(format!("第 {} 行表头列名重复：{name}（与 {previous}）", header.line));
        }
    }

    let mut raw_rows = Vec::new();
    for record in records {
        if record.fields.len() != columns.len() {
            return Err(format!(
                "第 {} 行有 {} 列，表头有 {} 列",
                record.line,
                record.fields.len(),
                columns.len()
            ));
        }
        raw_rows.push(record);
    }

    let mut types = Vec::with_capacity(columns.len());
    for column_index in 0..columns.len() {
        let values: Vec<&str> = raw_rows
            .iter()
            .filter(|record| !is_null(&record.fields[column_index], empty_as_null))
            .map(|record| record.fields[column_index].value.as_str())
            .collect();
        types.push(infer_column_type(&values));
    }

    let mut rows = Vec::with_capacity(raw_rows.len());
    for record in &raw_rows {
        let mut row = Vec::with_capacity(columns.len());
        for (column_index, field) in record.fields.iter().enumerate() {
            if is_null(field, empty_as_null) {
                row.push(DbValue::Null);
                continue;
            }
            let value = match types[column_index] {
                LogicalType::Integer => field
                    .value
                    .parse::<i64>()
                    .map(DbValue::Integer)
                    .unwrap_or_else(|_| DbValue::Text(field.value.clone())),
                LogicalType::Real => field
                    .value
                    .parse::<f64>()
                    .map(DbValue::Real)
                    .unwrap_or_else(|_| DbValue::Text(field.value.clone())),
                LogicalType::Text | LogicalType::Boolean => DbValue::Text(field.value.clone()),
            };
            row.push(value);
        }
        rows.push(row);
    }

    Ok(TableData {
        columns,
        types,
        rows,
    })
}

fn is_null(field: &Field, empty_as_null: bool) -> bool {
    empty_as_null && field.value.is_empty() && !field.quoted
}

fn infer_column_type(values: &[&str]) -> LogicalType {
    if values.is_empty() {
        return LogicalType::Text;
    }
    if values.iter().all(|value| canonical_int(value).is_some()) {
        return LogicalType::Integer;
    }
    if values.iter().all(|value| canonical_real(value).is_some()) {
        return LogicalType::Real;
    }
    LogicalType::Text
}

fn canonical_int(value: &str) -> Option<i64> {
    let bytes = value.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let digits = if bytes[0] == b'-' {
        &bytes[1..]
    } else {
        bytes
    };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    if digits.len() > 1 && digits[0] == b'0' {
        return None;
    }
    value.parse::<i64>().ok()
}

fn canonical_real(value: &str) -> Option<f64> {
    let bytes = value.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let unsigned = match bytes[0] {
        b'-' | b'+' => &bytes[1..],
        _ => bytes,
    };
    if unsigned.is_empty() {
        return None;
    }
    if unsigned.len() > 1 && unsigned[0] == b'0' && unsigned[1].is_ascii_digit() {
        return None;
    }
    if !unsigned
        .iter()
        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'.' | b'e' | b'E' | b'+' | b'-'))
    {
        return None;
    }
    let parsed = value.parse::<f64>().ok()?;
    if parsed.is_finite() {
        Some(parsed)
    } else {
        None
    }
}

fn parse_records(text: &str) -> Result<Vec<Record>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut records = Vec::new();
    let mut index = 0usize;
    let mut line = 1usize;

    while index < chars.len() {
        // Completely blank lines are ignored.
        if chars[index] == '\n' {
            index += 1;
            line += 1;
            continue;
        }
        if chars[index] == '\r' {
            index += 1;
            if index < chars.len() && chars[index] == '\n' {
                index += 1;
            }
            line += 1;
            continue;
        }

        let record_line = line;
        let mut fields = Vec::new();
        loop {
            let field_line = line;
            let mut value = String::new();
            let quoted;
            if index < chars.len() && chars[index] == '"' {
                quoted = true;
                index += 1;
                let mut closed = false;
                while index < chars.len() {
                    let character = chars[index];
                    if character == '"' {
                        if index + 1 < chars.len() && chars[index + 1] == '"' {
                            value.push('"');
                            index += 2;
                            continue;
                        }
                        index += 1;
                        closed = true;
                        break;
                    }
                    if character == '\n' {
                        line += 1;
                    }
                    value.push(character);
                    index += 1;
                }
                if !closed {
                    return Err(format!("第 {field_line} 行引号未闭合"));
                }
                if index < chars.len()
                    && chars[index] != ','
                    && chars[index] != '\n'
                    && chars[index] != '\r'
                {
                    return Err(format!("第 {field_line} 行引号字段后存在多余字符"));
                }
            } else {
                quoted = false;
                while index < chars.len() {
                    let character = chars[index];
                    if character == ',' || character == '\n' || character == '\r' {
                        break;
                    }
                    if character == '"' {
                        return Err(format!("第 {line} 行字段中包含未转义的引号"));
                    }
                    value.push(character);
                    index += 1;
                }
            }
            fields.push(Field { value, quoted });

            if index >= chars.len() {
                break;
            }
            match chars[index] {
                ',' => {
                    index += 1;
                }
                '\n' => {
                    index += 1;
                    line += 1;
                    break;
                }
                '\r' => {
                    index += 1;
                    if index < chars.len() && chars[index] == '\n' {
                        index += 1;
                    }
                    line += 1;
                    break;
                }
                _ => {
                    return Err(format!("第 {line} 行 CSV 记录分隔异常"));
                }
            }
        }
        records.push(Record {
            fields,
            line: record_line,
        });
    }

    Ok(records)
}
