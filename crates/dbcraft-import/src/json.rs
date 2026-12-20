use dbcraft_core::DbValue;
use serde_json::Value;

use crate::{LogicalType, TableData};

#[derive(Clone, Debug)]
enum JsonCell {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Text(String),
}

impl JsonCell {
    fn from_value(value: &Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(value) => Self::Bool(*value),
            Value::Number(number) => {
                if let Some(value) = number.as_i64() {
                    Self::Int(value)
                } else if let Some(value) = number.as_u64() {
                    if let Ok(value) = i64::try_from(value) {
                        Self::Int(value)
                    } else {
                        Self::Real(value as f64)
                    }
                } else {
                    Self::Real(number.as_f64().unwrap_or(0.0))
                }
            }
            Value::String(value) => Self::Text(value.clone()),
            Value::Array(_) | Value::Object(_) => {
                Self::Text(serde_json::to_string(value).unwrap_or_default())
            }
        }
    }

    fn to_text(&self) -> DbValue {
        match self {
            Self::Null => DbValue::Null,
            Self::Bool(value) => DbValue::Text(if *value { "true" } else { "false" }.into()),
            Self::Int(value) => DbValue::Text(value.to_string()),
            Self::Real(value) => DbValue::Text(value.to_string()),
            Self::Text(value) => DbValue::Text(value.clone()),
        }
    }
}

/// Parses a JSON array of objects and infers column types.
pub fn parse_json(bytes: &[u8]) -> Result<TableData, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "JSON 不是有效的 UTF-8 文本".to_string())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let value: Value = serde_json::from_str(text).map_err(|error| format!("JSON 解析失败：{error}"))?;
    let array = value
        .as_array()
        .ok_or_else(|| "JSON 顶层必须是对象数组".to_string())?;
    if array.is_empty() {
        return Err("JSON 数组为空，无法确定列".into());
    }

    let mut columns: Vec<String> = Vec::new();
    for (index, item) in array.iter().enumerate() {
        let object = item
            .as_object()
            .ok_or_else(|| format!("第 {} 项不是对象", index + 1))?;
        for key in object.keys() {
            if let Some(existing) = columns
                .iter()
                .find(|column| column.eq_ignore_ascii_case(key))
            {
                if existing != key {
                    return Err(format!(
                        "JSON 字段名大小写冲突：{key} 与 {existing}"
                    ));
                }
                continue;
            }
            columns.push(key.clone());
        }
    }
    if columns.is_empty() {
        return Err("JSON 对象没有任何列".into());
    }

    let mut matrix: Vec<Vec<JsonCell>> = Vec::with_capacity(array.len());
    for item in array {
        let object = item.as_object().expect("validated object");
        let mut row = Vec::with_capacity(columns.len());
        for column in &columns {
            row.push(
                object
                    .get(column)
                    .map(JsonCell::from_value)
                    .unwrap_or(JsonCell::Null),
            );
        }
        matrix.push(row);
    }

    let mut types = Vec::with_capacity(columns.len());
    for column_index in 0..columns.len() {
        let cells: Vec<&JsonCell> = matrix.iter().map(|row| &row[column_index]).collect();
        let mut has_text = false;
        let mut has_bool = false;
        let mut has_int = false;
        let mut has_real = false;
        for cell in &cells {
            match cell {
                JsonCell::Null => {}
                JsonCell::Bool(_) => has_bool = true,
                JsonCell::Int(_) => has_int = true,
                JsonCell::Real(_) => has_real = true,
                JsonCell::Text(_) => has_text = true,
            }
        }
        let logical = if has_text || (has_bool && (has_int || has_real)) {
            LogicalType::Text
        } else if has_bool {
            LogicalType::Boolean
        } else if has_real {
            LogicalType::Real
        } else if has_int {
            LogicalType::Integer
        } else {
            LogicalType::Text
        };
        types.push(logical);
    }

    let mut rows = Vec::with_capacity(matrix.len());
    for row in &matrix {
        let mut values = Vec::with_capacity(columns.len());
        for (column_index, cell) in row.iter().enumerate() {
            let value = match types[column_index] {
                LogicalType::Text => cell.to_text(),
                LogicalType::Boolean => match cell {
                    JsonCell::Null => DbValue::Null,
                    JsonCell::Bool(value) => DbValue::Integer(i64::from(*value)),
                    _ => cell.to_text(),
                },
                LogicalType::Integer => match cell {
                    JsonCell::Null => DbValue::Null,
                    JsonCell::Int(value) => DbValue::Integer(*value),
                    _ => cell.to_text(),
                },
                LogicalType::Real => match cell {
                    JsonCell::Null => DbValue::Null,
                    JsonCell::Int(value) => DbValue::Real(*value as f64),
                    JsonCell::Real(value) => DbValue::Real(*value),
                    _ => cell.to_text(),
                },
            };
            values.push(value);
        }
        rows.push(values);
    }

    Ok(TableData {
        columns,
        types,
        rows,
    })
}
