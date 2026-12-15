//! Excel HTML and ordinary tables. Only the outer table contributes cells.
//! Column occupancy records the first free row, so a large rowspan needs no
//! allocation for covered cells.
use super::{COLS, ROWS, csv::numeric, worksheet::address};
use jscompat::{Radix, TryJsRegex, is_js_space, parse_int, prefix_utf16, trim, trim_start};
use serde_json::{Value, json};
use std::collections::HashSet;

const MAX_CELLS: usize = 1_000_000;
const MAX_TABLES: usize = 64;
const TOO_MANY_CELLS: &str = "HTML import rejected: more than 1000000 cells";
const TOO_MANY_TABLES: &str = "HTML import rejected: more than 64 tables";

fn entity(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let (digits, radix) = number
            .strip_prefix(['x', 'X'])
            .map_or((number, 10), |s| (s, 16));
        if digits.starts_with('+') {
            return None;
        }
        return char::from_u32(u32::from_str_radix(digits, radix).ok()?).filter(|c| *c != '\0');
    }
    Some(match name.to_ascii_lowercase().as_str() {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "ensp" => ' ',
        "emsp" => ' ',
        "thinsp" => ' ',
        "middot" => '·',
        "bull" => '•',
        "hellip" => '…',
        "ndash" => '–',
        "mdash" => '—',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "copy" => '©',
        "reg" => '®',
        "deg" => '°',
        "plusmn" => '±',
        "times" => '×',
        "divide" => '÷',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "cent" => '¢',
        "sect" => '§',
        "para" => '¶',
        _ => return None,
    })
}

pub(super) fn entities(text: &str) -> String {
    let mut chunks = text.split('&');
    let mut out = chunks.next().unwrap_or_default().to_owned();
    for chunk in chunks {
        if let Some((name, tail)) = chunk.split_once(';')
            && let Some(ch) = entity(name)
        {
            out.push(ch);
            out.push_str(tail);
        } else {
            out.push('&');
            out.push_str(chunk);
        }
    }
    out
}

pub(super) fn probe(text: &str) -> bool {
    let lower = prefix_utf16(text.trim_start_matches('\u{feff}'), 8192).to_ascii_lowercase();
    let has = |name: &str| {
        lower
            .split(name)
            .skip(1)
            .any(|tail| tail.starts_with('>') || tail.starts_with(is_js_space))
    };
    !lower.contains("urn:schemas-microsoft-com:office:spreadsheet")
        && (lower.starts_with("<!doctype html")
            || lower.contains("<html")
            || lower.contains("urn:schemas-microsoft-com:office:excel")
            || (has("<table") && (has("<td") || has("<th"))))
}

pub(super) fn charset(text: &str) -> Result<Value, String> {
    let re = TryJsRegex::new(r#"<meta\b[^>]*charset\s*=\s*["']?\s*([a-z0-9._:-]+)"#, "i")
        .map_err(|e| e.to_string())?;
    let found = re
        .try_exec(prefix_utf16(text, 4096))
        .map_err(|e| e.to_string())?;
    Ok(json!(found.and_then(|m| m.get(1).map(str::to_owned))))
}

struct Tag {
    name: String,
    closing: bool,
    single: bool,
    width: usize,
    height: usize,
    number: Option<String>,
    alt: Option<String>,
}

fn span(raw: &str) -> usize {
    let value = parse_int(raw, Radix::Ten);
    if value.is_finite() {
        (value as usize).clamp(1, COLS)
    } else {
        1
    }
}

fn read_tag(input: &str) -> Option<(Tag, &str)> {
    let body = input.strip_prefix('<')?;
    let rest = body.strip_prefix('/').unwrap_or(body);
    if !rest.as_bytes().first()?.is_ascii_alphabetic() {
        return None;
    }
    let mut tag = Tag {
        name: String::new(),
        closing: body != rest,
        single: false,
        width: 1,
        height: 1,
        number: None,
        alt: None,
    };
    let name_end = rest.find(|ch| is_js_space(ch) || matches!(ch, '/' | '<' | '>'))?;
    let (name, mut rest) = rest.split_at(name_end);
    if name.len() > 65536 {
        return None;
    }
    tag.name = name.to_ascii_lowercase();
    while input.len() - rest.len() < 65536 * 3 {
        rest = trim_start(rest);
        if rest.starts_with(['>', '/']) {
            if let Some(after) = rest.strip_prefix('/') {
                rest = after;
                if !rest.starts_with('>') {
                    continue;
                }
                tag.single = true;
            }
            let prefix = input.get(..input.len() - rest.len())?;
            if prefix.encode_utf16().count() >= 65536 {
                return None;
            }
            return Some((tag, rest.strip_prefix('>')?));
        }
        if rest.starts_with('<') {
            return None;
        }
        let end = rest.find(|c| is_js_space(c) || matches!(c, '=' | '/' | '>' | '<'))?;
        let (key, tail) = rest.split_at(end);
        rest = trim_start(tail);
        let mut value = "";
        if let Some(tail) = rest.strip_prefix('=') {
            rest = trim_start(tail);
            if let Some(quote @ ('"' | '\'')) = rest.chars().next() {
                let after = rest.strip_prefix(quote)?;
                let window = after.get(..after.floor_char_boundary(after.len().min(65536 * 3)))?;
                let end = window.find(quote)?;
                (value, rest) = after.split_at(end);
                rest = rest.strip_prefix(quote)?;
            } else {
                let end = rest.find(|c| is_js_space(c) || matches!(c, '<' | '>'))?;
                (value, rest) = rest.split_at(end);
            }
        }
        match key.to_ascii_lowercase().as_str() {
            "rowspan" => tag.height = span(&entities(value)),
            "colspan" => tag.width = span(&entities(value)),
            "x:num" => tag.number = Some(entities(value)),
            "alt" => tag.alt = Some(entities(value)),
            _ => {}
        }
    }
    None
}

fn normalize(text: &str) -> String {
    let mut result = String::new();
    let mut space = false;
    let mut breaks = 0;
    for c in entities(text).chars() {
        if c == '\0' {
            if !result.is_empty() {
                breaks = (breaks + 1).min(2);
            }
        } else if is_js_space(c) {
            space = true;
        } else {
            if breaks > 0 {
                result.extend(std::iter::repeat_n('\n', breaks));
                breaks = 0;
            } else if space && !result.is_empty() {
                result.push(' ');
            }
            space = false;
            result.push(c);
        }
    }
    result.truncate(prefix_utf16(&result, 32767).len());
    result
}

#[derive(Default)]
struct Layout {
    rows: Vec<Value>,
    merges: Vec<(usize, usize, usize, usize)>,
}

impl Layout {
    fn append_to(self, rows: &mut Vec<Value>, merges: &mut Vec<Value>) -> Result<(), String> {
        if !rows.is_empty() {
            rows.push(Value::Array(vec![]));
        }
        let offset = rows.len();
        if offset + self.rows.len() > ROWS {
            return Err(format!("HTML import rejected: more than {ROWS} rows"));
        }
        rows.extend(self.rows);
        for (top, left, bottom, right) in self.merges {
            merges.push(Value::String(format!(
                "{}:{}",
                address(top + offset, left),
                address(bottom + offset, right)
            )));
        }
        Ok(())
    }
}

#[derive(Default)]
struct Parser {
    tables: Vec<Layout>,
    table: Layout,
    depth: usize,
    column: usize,
    occupied_until: Vec<usize>,
    extent: usize,
    row: Option<Vec<Value>>,
    cell: Option<(Tag, String)>,
    raw_count: usize,
    finished_rows: usize,
    area: usize,
    allocated: usize,
    table_count: usize,
}

impl Parser {
    fn append(&mut self, text: &str) {
        if let Some((_, value)) = &mut self.cell {
            value.push_str(text);
        }
    }

    fn finish_cell(&mut self) -> Result<(), String> {
        let Some((tag, raw)) = self.cell.take() else {
            return Ok(());
        };
        self.raw_count += 1;
        let row = self.table.rows.len();
        while self
            .occupied_until
            .get(self.column)
            .is_some_and(|&until| until > row)
        {
            self.column += 1;
        }
        let end_col = self.column + tag.width;
        let end_row = row + tag.height;
        if end_row > ROWS {
            return Err(format!("HTML import rejected: more than {ROWS} rows"));
        }
        if end_col > COLS {
            return Err(format!("HTML import rejected: more than {COLS} columns"));
        }
        self.area += tag.width * tag.height;
        if self.area > MAX_CELLS || self.raw_count > MAX_CELLS {
            return Err(TOO_MANY_CELLS.into());
        }
        let value = tag
            .number
            .as_deref()
            .map(trim)
            .filter(|s| numeric(s))
            .map_or_else(|| normalize(&raw), str::to_owned);
        let target = self.row.get_or_insert_with(Vec::new);
        if !value.is_empty() {
            self.allocated += self.column + 1 - target.len();
            if self.allocated > MAX_CELLS * 2 {
                return Err(TOO_MANY_CELLS.into());
            }
            target.resize(self.column, Value::String(String::new()));
            target.push(Value::String(value));
        }
        if self.occupied_until.len() < end_col {
            self.occupied_until.resize(end_col, 0);
        }
        for until in self
            .occupied_until
            .iter_mut()
            .skip(self.column)
            .take(tag.width)
        {
            *until = (*until).max(end_row);
        }
        if tag.height > 1 || tag.width > 1 {
            self.table
                .merges
                .push((row, self.column, end_row - 1, end_col - 1));
        }
        self.extent = self.extent.max(end_row);
        self.column = end_col;
        Ok(())
    }

    fn finish_row(&mut self) -> Result<(), String> {
        self.finish_cell()?;
        if let Some(row) = self.row.take() {
            if self.finished_rows + self.table.rows.len() >= ROWS {
                return Err(format!("HTML import rejected: more than {ROWS} rows"));
            }
            self.table.rows.push(Value::Array(row));
        }
        self.column = 0;
        Ok(())
    }

    fn finish_table(&mut self) -> Result<(), String> {
        self.finish_row()?;
        self.table_count += 1;
        if self.table_count > MAX_TABLES {
            return Err(TOO_MANY_TABLES.into());
        }
        if !self.table.rows.is_empty() {
            self.finished_rows += self.extent.max(self.table.rows.len());
            if self.finished_rows > ROWS {
                return Err(format!("HTML import rejected: more than {ROWS} rows"));
            }
            self.table
                .rows
                .resize_with(self.extent.max(self.table.rows.len()), || {
                    Value::Array(vec![])
                });
            self.tables.push(std::mem::take(&mut self.table));
        }
        self.extent = 0;
        self.area = 0;
        self.occupied_until.clear();
        Ok(())
    }

    fn tag(&mut self, tag: Tag) -> Result<(), String> {
        match tag.name.as_str() {
            "table" if !tag.closing => {
                if self.depth > 0 {
                    self.append(" ");
                }
                self.depth += 1;
            }
            "table" if self.depth > 0 => {
                self.depth -= 1;
                if self.depth == 0 {
                    self.finish_table()?;
                } else {
                    self.append(" ");
                }
            }
            "tr" if self.depth == 1 => {
                self.finish_row()?;
                if !tag.closing {
                    self.row = Some(Vec::new());
                }
            }
            "td" | "th" if self.depth == 1 => {
                self.finish_cell()?;
                if !tag.closing {
                    self.cell = Some((tag, String::new()));
                }
            }
            "tr" | "td" | "th" => self.append(" "),
            "img" => {
                if let Some(alt) = tag.alt {
                    self.append(trim(&alt));
                }
            }
            "address" | "article" | "blockquote" | "caption" | "dd" | "div" | "dl" | "dt"
            | "figcaption" | "figure" | "footer" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
            | "header" | "li" | "main" | "nav" | "ol" | "p" | "pre" | "section" | "ul" | "br" => {
                self.append("\0")
            }
            _ => {}
        }
        Ok(())
    }
}

fn skip_body<'a>(input: &'a str, name: &str) -> &'a str {
    for (i, _) in input.match_indices("</") {
        let Some(tail) = input.get(i + 2..) else {
            break;
        };
        if tail
            .get(..name.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(name))
            && let Some(after) = tail.get(name.len()..)
            && (after.starts_with('>') || after.starts_with(is_js_space))
        {
            return after.split_once('>').map_or("", |(_, tail)| tail);
        }
    }
    ""
}

fn declared_names(html: &str) -> Result<Vec<String>, String> {
    let re =
        TryJsRegex::new(r"<x:name[^>]*>([\s\S]*?)</x:name>", "gi").map_err(|e| e.to_string())?;
    let strip = TryJsRegex::new("<[^>]*>", "g").map_err(|e| e.to_string())?;
    let mut names = Vec::new();
    for found in re.try_find_iter(html) {
        let found = found.map_err(|e| e.to_string())?;
        let text = entities(found.get(1).unwrap_or_default());
        let text = strip
            .try_replace_all(&text, |_| String::new())
            .map_err(|e| e.to_string())?;
        let name = trim(&text);
        if !name.is_empty() {
            let name = name.replace(['\\', '/', '?', '*', '[', ']', ':'], "");
            names.push(prefix_utf16(trim(name.trim_matches('\'')), 31).to_owned());
            if names.len() > MAX_TABLES {
                break;
            }
        }
    }
    Ok(names)
}

fn into_table(name: String, rows: Vec<Value>, merges: Vec<Value>) -> Value {
    Value::Object(serde_json::Map::from_iter([
        ("name".into(), Value::String(name)),
        ("rows".into(), Value::Array(rows)),
        ("merges".into(), Value::Array(merges)),
    ]))
}

pub(super) fn parse(input: &str) -> Result<Value, String> {
    let mut parser = Parser::default();
    let mut html = input;
    while let Some((text, after)) = html.split_once('<') {
        parser.append(text);
        let markup = html.get(text.len()..).ok_or("Invalid HTML offset.")?;
        if let Some(comment) = after.strip_prefix("!--") {
            html = comment.split_once("-->").map_or("", |(_, tail)| tail);
        } else if let Some(cdata) = after.strip_prefix("![CDATA[") {
            let (text, tail) = cdata.split_once("]]>").unwrap_or((cdata, ""));
            parser.append(text);
            html = tail;
        } else if after.starts_with(['!', '?']) {
            html = after.split_once('>').map_or("", |(_, tail)| tail);
        } else if let Some((tag, tail)) = read_tag(markup) {
            if !tag.closing && !tag.single && matches!(tag.name.as_str(), "style" | "script") {
                html = skip_body(tail, &tag.name);
            } else {
                parser.tag(tag)?;
                html = tail;
            }
        } else {
            parser.append("<");
            html = after;
        }
    }
    if parser.depth > 0 {
        parser.finish_table()?;
    }
    if parser.tables.is_empty() {
        return Ok(Value::Array(vec![]));
    }
    let names = declared_names(input)?;
    let mut output = Vec::new();
    if names.len() == parser.tables.len() && names.iter().all(|name| !name.is_empty()) {
        for (name, layout) in names.into_iter().zip(parser.tables) {
            let (mut rows, mut merges) = (vec![], vec![]);
            layout.append_to(&mut rows, &mut merges)?;
            output.push(into_table(name, rows, merges));
        }
    } else {
        let (mut rows, mut merges) = (vec![], vec![]);
        for table in parser.tables {
            table.append_to(&mut rows, &mut merges)?;
        }
        let name = names
            .first()
            .filter(|s| names.len() == 1 && !s.is_empty())
            .map_or("Sheet1", String::as_str);
        output.push(into_table(name.to_owned(), rows, merges));
    }
    Ok(Value::Array(output))
}

pub(super) fn sheet_names(names: &[Value], default: &str) -> Result<Value, String> {
    if names.len() > MAX_TABLES {
        return Err(TOO_MANY_TABLES.into());
    }
    if default.len() > 124 {
        return Err("Invalid default sheet name.".into());
    }
    let mut used = HashSet::new();
    let mut out = Vec::new();
    let base = default.trim_end_matches(|c: char| c.is_ascii_digit());
    for (index, entry) in names.iter().enumerate() {
        let value = match entry.as_str() {
            Some(name) => name.to_owned(),
            None if index == 0 => default.to_owned(),
            None => format!("{base}{}", index + 1),
        };
        let mut name = value.clone();
        let mut suffix = 2;
        while !used.insert(name.clone()) {
            let tail = format!(" ({suffix})");
            name = format!("{}{tail}", prefix_utf16(&value, 31 - tail.len()));
            suffix += 1;
        }
        out.push(Value::String(name));
    }
    Ok(Value::Array(out))
}
