use std::io::{Cursor, Read, Seek};

use dbcraft_core::DbValue;

use crate::{LogicalType, TableData};

const INVALID_XLSX: &str = "不是有效的 XLSX 文件";

pub fn parse_xlsx(bytes: &[u8]) -> Result<TableData, String> {
    let cursor = Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(cursor)
        .map_err(|error| format!("{INVALID_XLSX}：{error}"))?;
    let names: Vec<String> = archive
        .file_names()
        .filter_map(|name| name.ok())
        .map(|name| name.replace('\\', "/"))
        .collect();

    let sheet_name = if names.iter().any(|name| name == "xl/worksheets/sheet1.xml") {
        "xl/worksheets/sheet1.xml".to_string()
    } else {
        let mut sheets: Vec<&String> = names
            .iter()
            .filter(|name| {
                name.starts_with("xl/worksheets/sheet") && name.ends_with(".xml")
            })
            .collect();
        sheets.sort();
        sheets
            .first()
            .map(|name| (*name).clone())
            .ok_or_else(|| format!("{INVALID_XLSX}：缺少工作表 XML"))?
    };

    let shared_strings = if names.iter().any(|name| name == "xl/sharedStrings.xml") {
        let xml = read_entry(&mut archive, "xl/sharedStrings.xml")?;
        parse_shared_strings(&xml)?
    } else {
        Vec::new()
    };
    let sheet_xml = read_entry(&mut archive, &sheet_name)?;
    let rows = parse_sheet(&sheet_xml, &shared_strings)?;
    build_table(rows)
}

fn read_entry<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    name: &str,
) -> Result<String, String> {
    let mut file = archive
        .by_name(name)
        .map_err(|error| format!("{INVALID_XLSX}：{error}"))?;
    let mut contents = String::new();
    file.read_to_string(&mut contents)
        .map_err(|error| format!("{INVALID_XLSX}：{error}"))?;
    Ok(contents)
}

enum XmlEvent {
    Start {
        name: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    End(String),
    Text(String),
}

fn local_name(name: &str) -> String {
    name.rsplit_once(':')
        .map(|(_, local)| local)
        .unwrap_or(name)
        .to_string()
}

fn unescape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(character) = chars.next() {
        if character != '&' {
            out.push(character);
            continue;
        }
        let mut entity = String::new();
        let mut closed = false;
        for next in chars.by_ref() {
            if next == ';' {
                closed = true;
                break;
            }
            if entity.len() > 16 {
                entity.push(next);
                break;
            }
            entity.push(next);
        }
        if !closed {
            out.push('&');
            out.push_str(&entity);
            continue;
        }
        match entity.as_str() {
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "amp" => out.push('&'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            value if value.starts_with("#x") || value.starts_with("#X") => {
                if let Ok(code) = u32::from_str_radix(&value[2..], 16)
                    && let Some(character) = char::from_u32(code)
                {
                    out.push(character);
                }
            }
            value if value.starts_with('#') => {
                if let Ok(code) = value[1..].parse::<u32>()
                    && let Some(character) = char::from_u32(code)
                {
                    out.push(character);
                }
            }
            _ => {
                out.push('&');
                out.push_str(&entity);
                out.push(';');
            }
        }
    }
    out
}

fn parse_events(xml: &str) -> Result<Vec<XmlEvent>, String> {
    let bytes = xml.as_bytes();
    let mut events = Vec::new();
    let mut position = 0usize;
    while position < bytes.len() {
        if bytes[position] == b'<' {
            let remaining = &xml[position..];
            if remaining.starts_with("<?") {
                let end = remaining
                    .find("?>")
                    .ok_or_else(|| format!("{INVALID_XLSX}：XML 声明不完整"))?;
                position += end + 2;
                continue;
            }
            if remaining.starts_with("<!--") {
                let end = remaining
                    .find("-->")
                    .ok_or_else(|| format!("{INVALID_XLSX}：XML 注释不完整"))?;
                position += end + 3;
                continue;
            }
            if remaining.starts_with("<![CDATA[") {
                let end = remaining
                    .find("]]>")
                    .ok_or_else(|| format!("{INVALID_XLSX}：CDATA 不完整"))?;
                events.push(XmlEvent::Text(remaining[9..end].to_string()));
                position += end + 3;
                continue;
            }
            let mut end = position + 1;
            let mut quote: Option<u8> = None;
            while end < bytes.len() {
                let byte = bytes[end];
                if let Some(active) = quote {
                    if byte == active {
                        quote = None;
                    }
                } else if byte == b'"' || byte == b'\'' {
                    quote = Some(byte);
                } else if byte == b'>' {
                    break;
                }
                end += 1;
            }
            if end >= bytes.len() {
                return Err(format!("{INVALID_XLSX}：XML 标签不完整"));
            }
            let raw = xml[position + 1..end].trim();
            position = end + 1;
            if raw.is_empty() || raw.starts_with('!') {
                continue;
            }
            if let Some(closing) = raw.strip_prefix('/') {
                events.push(XmlEvent::End(local_name(closing.trim())));
                continue;
            }
            let self_closing = raw.ends_with('/');
            let body = if self_closing {
                raw[..raw.len() - 1].trim_end()
            } else {
                raw
            };
            let name_end = body
                .find(|character: char| character.is_whitespace())
                .unwrap_or(body.len());
            let name = local_name(&body[..name_end]);
            let mut attrs = Vec::new();
            let mut rest = body[name_end..].trim_start();
            while !rest.is_empty() {
                let Some(eq) = rest.find('=') else {
                    return Err(format!("{INVALID_XLSX}：XML 属性格式错误"));
                };
                let key = rest[..eq].trim();
                let after = rest[eq + 1..].trim_start();
                let Some(quote) = after.chars().next() else {
                    return Err(format!("{INVALID_XLSX}：XML 属性格式错误"));
                };
                if quote != '"' && quote != '\'' {
                    return Err(format!("{INVALID_XLSX}：XML 属性格式错误"));
                }
                let Some(value_end) = after[1..].find(quote) else {
                    return Err(format!("{INVALID_XLSX}：XML 属性格式错误"));
                };
                let value = &after[1..1 + value_end];
                attrs.push((local_name(key), unescape_xml(value)));
                rest = after[2 + value_end..].trim_start();
            }
            events.push(XmlEvent::Start {
                name,
                attrs,
                self_closing,
            });
        } else {
            let end = xml[position..]
                .find('<')
                .map(|offset| position + offset)
                .unwrap_or(bytes.len());
            if end > position {
                events.push(XmlEvent::Text(unescape_xml(&xml[position..end])));
            }
            position = end;
        }
    }
    Ok(events)
}

fn parse_shared_strings(xml: &str) -> Result<Vec<String>, String> {
    let events = parse_events(xml)?;
    let mut strings = Vec::new();
    let mut current: Option<String> = None;
    let mut in_text = false;
    for event in events {
        match event {
            XmlEvent::Start { name, self_closing, .. } if name == "si" => {
                if self_closing {
                    strings.push(String::new());
                } else {
                    current = Some(String::new());
                }
            }
            XmlEvent::End(name) if name == "si" => {
                if let Some(value) = current.take() {
                    strings.push(value);
                }
            }
            XmlEvent::Start {
                name,
                self_closing,
                ..
            } if name == "t" => {
                in_text = !self_closing;
            }
            XmlEvent::End(name) if name == "t" => {
                in_text = false;
            }
            XmlEvent::Text(text) if in_text => {
                if let Some(value) = current.as_mut() {
                    value.push_str(&text);
                }
            }
            _ => {}
        }
    }
    Ok(strings)
}

#[derive(Clone, Debug)]
enum CellValue {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Text(String),
}

impl CellValue {
    fn is_empty(&self) -> bool {
        matches!(self, Self::Null)
    }
}

#[derive(Clone, Debug, Default)]
struct ParsedRow {
    cells: Vec<CellValue>,
}

fn column_index(reference: &str) -> Option<usize> {
    let mut index = 0usize;
    let mut seen_letter = false;
    for character in reference.chars() {
        if character.is_ascii_alphabetic() {
            seen_letter = true;
            let value = character.to_ascii_uppercase() as usize - 'A' as usize + 1;
            index = index.checked_mul(26)?.checked_add(value)?;
        } else {
            break;
        }
    }
    if seen_letter {
        Some(index - 1)
    } else {
        None
    }
}

#[derive(Clone, Debug)]
struct CellState {
    column: usize,
    cell_type: String,
    text: String,
    in_formula: bool,
    in_value: bool,
    in_text: bool,
}

fn parse_sheet(xml: &str, shared_strings: &[String]) -> Result<Vec<ParsedRow>, String> {
    let events = parse_events(xml)?;
    let mut rows: Vec<ParsedRow> = Vec::new();
    let mut current_row: Option<Vec<(usize, CellValue)>> = None;
    let mut next_column = 0usize;
    let mut current_cell: Option<CellState> = None;

    for event in events {
        match event {
            XmlEvent::Start {
                name,
                attrs: _,
                self_closing,
            } if name == "row" => {
                if self_closing {
                    rows.push(ParsedRow::default());
                } else {
                    current_row = Some(Vec::new());
                    next_column = 0;
                }
            }
            XmlEvent::End(name) if name == "row" => {
                if let Some(cells) = current_row.take() {
                    let width = cells
                        .iter()
                        .map(|(column, _)| column + 1)
                        .max()
                        .unwrap_or(0);
                    let mut row = vec![CellValue::Null; width];
                    for (column, value) in cells {
                        if column >= row.len() {
                            row.resize(column + 1, CellValue::Null);
                        }
                        row[column] = value;
                    }
                    rows.push(ParsedRow { cells: row });
                }
            }
            XmlEvent::Start {
                name,
                attrs,
                self_closing,
            } if name == "c" => {
                let column = attrs
                    .iter()
                    .find(|(key, _)| key == "r")
                    .and_then(|(_, value)| column_index(value))
                    .unwrap_or(next_column);
                next_column = column + 1;
                let cell_type = attrs
                    .iter()
                    .find(|(key, _)| key == "t")
                    .map(|(_, value)| value.clone())
                    .unwrap_or_default();
                if self_closing {
                    if let Some(cells) = current_row.as_mut() {
                        cells.push((column, CellValue::Null));
                    }
                } else {
                    current_cell = Some(CellState {
                        column,
                        cell_type,
                        text: String::new(),
                        in_formula: false,
                        in_value: false,
                        in_text: false,
                    });
                }
            }
            XmlEvent::Start { name, .. } if name == "f" => {
                if let Some(cell) = current_cell.as_mut() {
                    cell.in_formula = true;
                }
            }
            XmlEvent::End(name) if name == "f" => {
                if let Some(cell) = current_cell.as_mut() {
                    cell.in_formula = false;
                }
            }
            XmlEvent::Start {
                name,
                self_closing,
                ..
            } if name == "v" => {
                if let Some(cell) = current_cell.as_mut() {
                    cell.in_value = !self_closing;
                }
            }
            XmlEvent::End(name) if name == "v" => {
                if let Some(cell) = current_cell.as_mut() {
                    cell.in_value = false;
                }
            }
            XmlEvent::Start {
                name,
                self_closing,
                ..
            } if name == "t" => {
                if let Some(cell) = current_cell.as_mut() {
                    cell.in_text = !self_closing;
                }
            }
            XmlEvent::End(name) if name == "t" => {
                if let Some(cell) = current_cell.as_mut() {
                    cell.in_text = false;
                }
            }
            XmlEvent::Text(text) => {
                if let Some(cell) = current_cell.as_mut()
                    && !cell.in_formula
                    && (cell.in_value || cell.in_text)
                {
                    cell.text.push_str(&text);
                }
            }
            XmlEvent::End(name) if name == "c" => {
                if let Some(cell) = current_cell.take() {
                    let value = convert_cell(&cell, shared_strings)?;
                    if let Some(cells) = current_row.as_mut() {
                        cells.push((cell.column, value));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(rows)
}

fn convert_cell(cell: &CellState, shared_strings: &[String]) -> Result<CellValue, String> {
    let text = cell.text.as_str();
    let cell_type = cell.cell_type.as_str();
    let value = match cell_type {
        "" | "n" => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                CellValue::Null
            } else if !trimmed.contains(['.', 'e', 'E'])
                && let Ok(value) = trimmed.parse::<i64>()
            {
                CellValue::Int(value)
            } else if let Ok(value) = trimmed.parse::<f64>() {
                if !value.is_finite() {
                    return Err(format!("{INVALID_XLSX}：数字单元格不是有限数值"));
                }
                CellValue::Real(value)
            } else {
                return Err(format!("{INVALID_XLSX}：无法解析数字单元格 {trimmed}"));
            }
        }
        "s" => {
            let index = text
                .trim()
                .parse::<usize>()
                .map_err(|_| format!("{INVALID_XLSX}：共享字符串索引无效"))?;
            CellValue::Text(
                shared_strings
                    .get(index)
                    .cloned()
                    .ok_or_else(|| format!("{INVALID_XLSX}：共享字符串索引越界 {index}"))?,
            )
        }
        "inlineStr" | "str" | "d" => CellValue::Text(text.to_string()),
        "b" => match text.trim() {
            "1" | "true" | "TRUE" => CellValue::Bool(true),
            "0" | "false" | "FALSE" => CellValue::Bool(false),
            _ => return Err(format!("{INVALID_XLSX}：布尔单元格值无效")),
        },
        "e" => CellValue::Text(text.to_string()),
        _ => CellValue::Text(text.to_string()),
    };
    Ok(value)
}

fn build_table(rows: Vec<ParsedRow>) -> Result<TableData, String> {
    let mut header_index = None;
    for (index, row) in rows.iter().enumerate() {
        if row.cells.iter().any(|cell| !cell.is_empty()) {
            header_index = Some(index);
            break;
        }
    }
    let header_index =
        header_index.ok_or_else(|| "XLSX 工作表为空或缺少表头".to_string())?;
    let header_row = &rows[header_index];
    if header_row.cells.is_empty() {
        return Err("XLSX 工作表为空或缺少表头".into());
    }
    let mut columns = Vec::with_capacity(header_row.cells.len());
    for (index, cell) in header_row.cells.iter().enumerate() {
        let name = match cell {
            CellValue::Text(value) => value.trim().to_string(),
            CellValue::Null => {
                return Err(format!("XLSX 表头第 {} 列为空", index + 1));
            }
            _ => {
                return Err(format!("XLSX 表头第 {} 列不是文本", index + 1));
            }
        };
        if name.is_empty() {
            return Err(format!("XLSX 表头第 {} 列为空", index + 1));
        }
        if let Some(existing) = columns
            .iter()
            .find(|column: &&String| column.eq_ignore_ascii_case(&name))
        {
            return Err(format!("XLSX 表头列名重复：{name}（与 {existing}）"));
        }
        columns.push(name);
    }

    let mut data_rows: Vec<Vec<CellValue>> = Vec::new();
    for (offset, row) in rows.iter().skip(header_index + 1).enumerate() {
        if row.cells.iter().all(CellValue::is_empty) {
            continue;
        }
        if row.cells.len() > columns.len()
            && row.cells[columns.len()..]
                .iter()
                .any(|cell| !cell.is_empty())
        {
            return Err(format!(
                "XLSX 第 {} 行有 {} 列，表头有 {} 列",
                header_index + offset + 2,
                row.cells.len(),
                columns.len()
            ));
        }
        let mut values = vec![CellValue::Null; columns.len()];
        for (index, value) in row.cells.iter().enumerate().take(columns.len()) {
            values[index] = value.clone();
        }
        data_rows.push(values);
    }

    let mut types = Vec::with_capacity(columns.len());
    for column_index in 0..columns.len() {
        let mut has_bool = false;
        let mut has_int = false;
        let mut has_real = false;
        let mut has_text = false;
        for row in &data_rows {
            match &row[column_index] {
                CellValue::Null => {}
                CellValue::Bool(_) => has_bool = true,
                CellValue::Int(_) => has_int = true,
                CellValue::Real(_) => has_real = true,
                CellValue::Text(_) => has_text = true,
            }
        }
        let logical = if has_text
            || (has_bool && (has_int || has_real))
            || (!has_bool && !has_int && !has_real)
        {
            LogicalType::Text
        } else if has_bool {
            LogicalType::Boolean
        } else if has_real {
            LogicalType::Real
        } else {
            LogicalType::Integer
        };
        types.push(logical);
    }

    let mut rows = Vec::with_capacity(data_rows.len());
    for row in &data_rows {
        let mut values = Vec::with_capacity(columns.len());
        for (column_index, cell) in row.iter().enumerate() {
            let value = match types[column_index] {
                LogicalType::Text => cell_to_text(cell),
                LogicalType::Boolean => match cell {
                    CellValue::Null => DbValue::Null,
                    CellValue::Bool(value) => DbValue::Integer(i64::from(*value)),
                    other => cell_to_text(other),
                },
                LogicalType::Integer => match cell {
                    CellValue::Null => DbValue::Null,
                    CellValue::Int(value) => DbValue::Integer(*value),
                    other => cell_to_text(other),
                },
                LogicalType::Real => match cell {
                    CellValue::Null => DbValue::Null,
                    CellValue::Int(value) => DbValue::Real(*value as f64),
                    CellValue::Real(value) => DbValue::Real(*value),
                    other => cell_to_text(other),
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

fn cell_to_text(cell: &CellValue) -> DbValue {
    match cell {
        CellValue::Null => DbValue::Null,
        CellValue::Bool(value) => {
            DbValue::Text(if *value { "true" } else { "false" }.into())
        }
        CellValue::Int(value) => DbValue::Text(value.to_string()),
        CellValue::Real(value) => DbValue::Text(value.to_string()),
        CellValue::Text(value) => DbValue::Text(value.clone()),
    }
}
