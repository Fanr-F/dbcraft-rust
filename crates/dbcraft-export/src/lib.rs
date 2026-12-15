use dbcraft_core::DbValue;
use rust_xlsxwriter::{Format, Workbook};

/// CSV with a header row and CRLF line endings, as spreadsheet tools expect.
pub fn to_csv(columns: &[String], rows: &[Vec<DbValue>]) -> String {
    let mut out = String::new();
    write_csv_row(&mut out, columns.iter().map(String::as_str));
    for row in rows {
        write_csv_row(
            &mut out,
            row.iter()
                .map(DbValue::display)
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

/// An `.xlsx` workbook with a header row and typed cells.
pub fn to_xlsx(columns: &[String], rows: &[Vec<DbValue>]) -> Result<Vec<u8>, String> {
    let mut workbook = Workbook::new();
    let worksheet = workbook.add_worksheet();
    worksheet
        .set_name("result")
        .map_err(|error| error.to_string())?;

    let header = Format::new().set_bold();
    for (column, name) in columns.iter().enumerate() {
        worksheet
            .write_string_with_format(0, column as u16, name, &header)
            .map_err(|error| error.to_string())?;
    }

    for (row_index, row) in rows.iter().enumerate() {
        let excel_row = (row_index + 1) as u32;
        for (column_index, value) in row.iter().enumerate() {
            let column = column_index as u16;
            match value {
                DbValue::Null => {}
                DbValue::Integer(value) => {
                    worksheet
                        .write_number(excel_row, column, *value as f64)
                        .map_err(|error| error.to_string())?;
                }
                DbValue::Real(value) => {
                    worksheet
                        .write_number(excel_row, column, *value)
                        .map_err(|error| error.to_string())?;
                }
                DbValue::Text(value) => {
                    worksheet
                        .write_string(excel_row, column, value)
                        .map_err(|error| error.to_string())?;
                }
                DbValue::Blob(bytes) => {
                    let hex: String = bytes.iter().map(|byte| format!("{byte:02X}")).collect();
                    worksheet
                        .write_string(excel_row, column, format!("0x{hex}"))
                        .map_err(|error| error.to_string())?;
                }
            }
        }
    }

    workbook.save_to_buffer().map_err(|error| error.to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertDialect {
    Sqlite,
    Mysql,
    Mssql,
}

/// INSERT statements for the given table, one statement per row.
pub fn to_insert_sql(table: &str, columns: &[String], rows: &[Vec<DbValue>]) -> String {
    to_insert_sql_dialect(table, columns, rows, InsertDialect::Sqlite)
}

pub fn to_insert_sql_dialect(
    table: &str,
    columns: &[String],
    rows: &[Vec<DbValue>],
    dialect: InsertDialect,
) -> String {
    to_insert_sql_parts(&[table], columns, rows, dialect)
}

/// Like [`to_insert_sql_dialect`], but quotes each part of a qualified table
/// name separately, e.g. `["db", "users"]` becomes `` `db`.`users` ``.
pub fn to_insert_sql_parts(
    table: &[&str],
    columns: &[String],
    rows: &[Vec<DbValue>],
    dialect: InsertDialect,
) -> String {
    let table = table
        .iter()
        .map(|part| quote_identifier(part, dialect))
        .collect::<Vec<_>>()
        .join(".");
    let quoted_columns = columns
        .iter()
        .map(|column| quote_identifier(column, dialect))
        .collect::<Vec<_>>()
        .join(", ");
    let mut out = String::new();
    for row in rows {
        let values = row
            .iter()
            .map(|value| sql_literal(value, dialect))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!(
            "INSERT INTO {table} ({quoted_columns}) VALUES ({values});\n"
        ));
    }
    out
}

fn quote_identifier(identifier: &str, dialect: InsertDialect) -> String {
    match dialect {
        InsertDialect::Sqlite => format!("\"{}\"", identifier.replace('"', "\"\"")),
        InsertDialect::Mysql => format!("`{}`", identifier.replace('`', "``")),
        InsertDialect::Mssql => format!("[{}]", identifier.replace(']', "]]")),
    }
}

fn sql_literal(value: &DbValue, dialect: InsertDialect) -> String {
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
            match dialect {
                InsertDialect::Mssql => format!("0x{hex}"),
                _ => format!("X'{hex}'"),
            }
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
    fn xlsx_is_a_zip_workbook() {
        let (columns, rows) = sample();
        let bytes = to_xlsx(&columns, &rows).unwrap();
        assert!(bytes.starts_with(b"PK"));
        assert!(bytes.len() > 1000);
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
    fn insert_sql_uses_dialect_quoting_and_blob_literals() {
        let columns = vec!["id".into(), "payload".into()];
        let rows = vec![vec![DbValue::Integer(1), DbValue::Blob(vec![0xab, 0xcd])]];
        let mysql = to_insert_sql_dialect("a`b", &columns, &rows, InsertDialect::Mysql);
        assert!(mysql.contains("INSERT INTO `a``b` (`id`, `payload`)"));
        assert!(mysql.contains("X'ABCD'"));

        let mssql = to_insert_sql_dialect("a]b", &columns, &rows, InsertDialect::Mssql);
        assert!(mssql.contains("INSERT INTO [a]]b] ([id], [payload])"));
        assert!(mssql.contains("0xABCD"));
    }

    #[test]
    fn insert_sql_quotes_qualified_table_parts() {
        let columns = vec!["id".into()];
        let rows = vec![vec![DbValue::Integer(1)]];
        let mysql = to_insert_sql_parts(
            &["dbcraft_test", "users"],
            &columns,
            &rows,
            InsertDialect::Mysql,
        );
        assert!(mysql.contains("INSERT INTO `dbcraft_test`.`users` (`id`)"));
        let mssql = to_insert_sql_parts(&["dbo", "users"], &columns, &rows, InsertDialect::Mssql);
        assert!(mssql.contains("INSERT INTO [dbo].[users] ([id])"));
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
