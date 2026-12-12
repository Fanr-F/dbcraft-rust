use craftdb_core::DbValue;

/// CSV with a header row and CRLF line endings, as spreadsheet tools expect.
pub fn to_csv(columns: &[String], rows: &[Vec<DbValue>]) -> String {
    let mut out = String::new();
    write_csv_row(&mut out, columns.iter().map(String::as_str));
    for row in rows {
        write_csv_row(
            &mut out,
            row.iter()
                .map(DbValue::display)
                .map(|s| s)
                .collect::<Vec<_>>()
                .iter()
                .map(String::as_str),
        );
    }
    out
}

fn write_csv_row<'a>(out: &mut String, cells: impl Iterator<Item = &'a str>) {
    let mut first = true;
    for cell in cells {
        if !first {
            out.push(',');
        }
        first = false;
        if cell.contains([',', '"', '\n', '\r']) {
            out.push('"');
            out.push_str(&cell.replace('"', "\"\""));
            out.push('"');
        } else {
            out.push_str(cell);
        }
    }
    out.push_str("\r\n");
}

/// A JSON array of objects, one per row.
pub fn to_json(columns: &[String], rows: &[Vec<DbValue>]) -> String {
    let values: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            let mut object = serde_json::Map::new();
            for (index, column) in columns.iter().enumerate() {
                let value = row.get(index).cloned().unwrap_or(DbValue::Null);
                object.insert(column.clone(), db_value_to_json(value));
            }
            serde_json::Value::Object(object)
        })
        .collect();
    serde_json::to_string_pretty(&values).unwrap_or_else(|_| "[]".to_string())
}

fn db_value_to_json(value: DbValue) -> serde_json::Value {
    match value {
        DbValue::Null => serde_json::Value::Null,
        DbValue::Integer(value) => value.into(),
        DbValue::Real(value) => serde_json::Number::from_f64(value)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        DbValue::Text(value) => value.into(),
        DbValue::Blob(bytes) => {
            let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
            format!("0x{hex}").into()
        }
    }
}

/// INSERT statements for the given table, one statement per row.
pub fn to_insert_sql(table: &str, columns: &[String], rows: &[Vec<DbValue>]) -> String {
    let quoted_columns = columns
        .iter()
        .map(|column| quote_identifier(column))
        .collect::<Vec<_>>()
        .join(", ");
    let mut out = String::new();
    for row in rows {
        let values = row.iter().map(sql_literal).collect::<Vec<_>>().join(", ");
        out.push_str(&format!(
            "INSERT INTO {} ({}) VALUES ({});\n",
            quote_identifier(table),
            quoted_columns,
            values
        ));
    }
    out
}

fn quote_identifier(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn sql_literal(value: &DbValue) -> String {
    match value {
        DbValue::Null => "NULL".to_string(),
        DbValue::Integer(value) => value.to_string(),
        DbValue::Real(value) => {
            if value.is_finite() {
                value.to_string()
            } else {
                "NULL".to_string()
            }
        }
        DbValue::Text(value) => format!("'{}'", value.replace('\'', "''")),
        DbValue::Blob(bytes) => {
            let hex: String = bytes.iter().map(|byte| format!("{byte:02X}")).collect();
            format!("X'{hex}'")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (Vec<String>, Vec<Vec<DbValue>>) {
        (
            vec!["id".into(), "note".into()],
            vec![
                vec![DbValue::Integer(1), DbValue::Text("a,b".into())],
                vec![DbValue::Null, DbValue::Text("say \"hi\"".into())],
            ],
        )
    }

    #[test]
    fn csv_escapes_quotes_and_commas() {
        let (columns, rows) = sample();
        let csv = to_csv(&columns, &rows);
        assert!(csv.starts_with("id,note\r\n"));
        assert!(csv.contains("\"a,b\""));
        assert!(csv.contains("\"say \"\"hi\"\"\""));
    }

    #[test]
    fn json_keeps_nulls_and_types() {
        let (columns, rows) = sample();
        let json = to_json(&columns, &rows);
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(parsed[1]["id"].is_null());
        assert_eq!(parsed[0]["id"], 1);
        assert_eq!(parsed[1]["note"], "say \"hi\"");
    }

    #[test]
    fn insert_sql_quotes_literals() {
        let (columns, rows) = sample();
        let sql = to_insert_sql("t", &columns, &rows);
        assert_eq!(sql.lines().count(), 2);
        assert!(sql.contains("'a,b'"));
        assert!(sql.contains("'say \"hi\"'"));
        assert!(sql.contains("NULL"));
    }
}
