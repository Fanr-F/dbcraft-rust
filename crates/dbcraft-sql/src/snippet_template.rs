//! Port of the reference `utils/snippet-template.ts`: expands Redgate/CodeMirror
//! snippet markers into plain text plus Tab-ordered field byte ranges.

use std::collections::{HashMap, HashSet};

const F_START: char = '\u{1}';
const CURSOR_TOKEN: &str = "\u{1}C\u{1}";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SnippetTemplate {
    pub text: String,
    /// Field byte ranges into `text`, ordered by snippet field number.
    pub fields: Vec<(usize, usize)>,
    /// Final cursor byte offset (`$CURSOR$` / `${0}`).
    pub cursor: Option<usize>,
}

fn field_token(id: usize) -> String {
    format!("{F_START}F{id}{F_START}")
}

fn parse_field_token(text: &str, at: usize) -> Option<(usize, usize)> {
    let rest = text.get(at..)?;
    let mut chars = rest.char_indices();
    let (_, first) = chars.next()?;
    if first != F_START {
        return None;
    }
    let (_, second) = chars.next()?;
    if second != 'F' {
        return None;
    }
    let mut end = None;
    let mut digits = String::new();
    for (offset, ch) in chars {
        if ch == F_START {
            end = Some(at + offset + ch.len_utf8());
            break;
        }
        if !ch.is_ascii_digit() {
            return None;
        }
        digits.push(ch);
    }
    Some((digits.parse().ok()?, end?))
}

pub fn expand_snippet_template(sql: &str, selected_text: &str) -> SnippetTemplate {
    let mut fields: Vec<String> = Vec::new();
    let mut text = sql
        .replace("$SELECTEDTEXT$", selected_text)
        .replace("{{selection}}", selected_text);
    // Legacy Rust snippets used `{{cursor}}` as ordered Tab stops; keep each
    // occurrence as an empty field so popup acceptance selects the first and
    // subsequent Tab presses jump through the rest.
    if text.contains("{{cursor}}") {
        let mut expanded = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some(index) = rest.find("{{cursor}}") {
            expanded.push_str(&rest[..index]);
            let id = fields.len();
            fields.push(String::new());
            expanded.push_str(&field_token(id));
            rest = &rest[index + "{{cursor}}".len()..];
        }
        expanded.push_str(rest);
        text = expanded;
    }
    // Pair $SELECTIONSTART$ / $SELECTIONEND$ blocks into fields.
    let mut guard = 0;
    const START: &str = "$SELECTIONSTART$";
    const END: &str = "$SELECTIONEND$";
    while guard < 50 {
        guard += 1;
        let start_at = text.find(START);
        let end_at = text.find(END);
        match (start_at, end_at) {
            (None, None) => break,
            (Some(start_at), Some(end_at)) if start_at < end_at => {
                let content = text[start_at + START.len()..end_at].to_string();
                let id = fields.len();
                fields.push(content);
                text.replace_range(start_at..end_at + END.len(), &field_token(id));
            }
            (Some(start_at), None) => {
                text.replace_range(start_at..start_at + START.len(), "");
            }
            (None, Some(end_at)) => {
                text.replace_range(end_at..end_at + END.len(), "");
            }
            (Some(start_at), Some(end_at)) => {
                let content = text[end_at + END.len()..start_at].to_string();
                let id = fields.len();
                fields.push(content);
                text.replace_range(end_at..start_at + START.len(), &field_token(id));
            }
        }
    }
    text = text.replace("$SELECTIONSTART$", "").replace("$SELECTIONEND$", "");

    // Only the first `$CURSOR$` is kept, as the final cursor.
    let mut cursor_replaced = false;
    let mut out = String::new();
    let mut rest = text.as_str();
    while let Some(index) = rest.find("$CURSOR$") {
        out.push_str(&rest[..index]);
        if !cursor_replaced {
            out.push_str(CURSOR_TOKEN);
            cursor_replaced = true;
        }
        rest = &rest[index + "$CURSOR$".len()..];
    }
    out.push_str(rest);
    text = out;

    // Named literal fields `$table_name$`.
    let chars: Vec<char> = text.chars().collect();
    let mut named = String::new();
    let mut names: HashMap<String, usize> = HashMap::new();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == F_START {
            // copy existing token verbatim
            let start = i;
            i += 1;
            while i < chars.len() {
                let ch = chars[i];
                i += 1;
                if ch == F_START {
                    break;
                }
            }
            named.extend(&chars[start..i]);
            continue;
        }
        if chars[i] == '$' {
            let mut j = i + 1;
            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            if j > i + 1 && chars.get(j) == Some(&'$') {
                let name: String = chars[i + 1..j].iter().collect();
                if name != "SELECTEDTEXT" && !name.starts_with("SELECTION") {
                    let id = *names.entry(name.clone()).or_insert_with(|| {
                        let id = fields.len();
                        fields.push(name.clone());
                        id
                    });
                    named.push_str(&field_token(id));
                    i = j + 1;
                    continue;
                }
            }
        }
        named.push(chars[i]);
        i += 1;
    }
    let template = named;

    struct PendingField {
        number: Option<u32>,
        order: usize,
        start: usize,
        end: usize,
    }
    let mut rendered = String::new();
    let mut pending: Vec<PendingField> = Vec::new();
    let mut cursor = None;
    let mut explicit_numbers: HashSet<u32> = HashSet::new();
    let mut bytes_at = 0usize;
    while bytes_at < template.len() {
        if let Some((id, end)) = parse_field_token(&template, bytes_at) {
            let content = fields.get(id).cloned().unwrap_or_default();
            let start = rendered.len();
            rendered.push_str(&content);
            let order = pending.len();
            pending.push(PendingField {
                number: None,
                order,
                start,
                end: rendered.len(),
            });
            bytes_at = end;
            continue;
        }
        if template[bytes_at..].starts_with(CURSOR_TOKEN) {
            cursor = Some(rendered.len());
            bytes_at += CURSOR_TOKEN.len();
            continue;
        }
        if template[bytes_at..].starts_with("${") {
            if let Some(close) = template[bytes_at + 2..].find('}') {
                let inner = &template[bytes_at + 2..bytes_at + 2 + close];
                let (num_text, content) = match inner.split_once(':') {
                    Some((num, value)) => (num, value),
                    None => (inner, ""),
                };
                if let Ok(number) = num_text.trim().parse::<u32>() {
                    let start = rendered.len();
                    rendered.push_str(content);
                    if number == 0 {
                        cursor = Some(start);
                    } else {
                        explicit_numbers.insert(number);
                        let order = pending.len();
                        pending.push(PendingField {
                            number: Some(number),
                            order,
                            start,
                            end: rendered.len(),
                        });
                    }
                    bytes_at += 2 + close + 1;
                    continue;
                }
            }
        }
        let ch = template[bytes_at..].chars().next().unwrap();
        rendered.push(ch);
        bytes_at += ch.len_utf8();
    }
    let mut next_implicit = 1u32;
    let mut numbered: Vec<(u32, usize, usize, usize)> = Vec::new();
    for field in pending {
        let number = match field.number {
            Some(number) => number,
            None => {
                while explicit_numbers.contains(&next_implicit) {
                    next_implicit += 1;
                }
                let number = next_implicit;
                next_implicit += 1;
                number
            }
        };
        numbered.push((number, field.order, field.start, field.end));
    }
    numbered.sort_by_key(|(number, order, _, _)| (*number, *order));
    let fields = numbered
        .into_iter()
        .map(|(_, _, start, end)| (start, end))
        .collect();
    SnippetTemplate {
        text: rendered,
        fields,
        cursor,
    }
}
