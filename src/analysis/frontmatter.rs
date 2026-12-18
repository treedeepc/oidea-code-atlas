//! A bounded subset of YAML front matter shared by Document Vault and Code Atlas.
//! Only plain/quoted scalars, flow lists and flat block lists are editable.
use std::ops::Range;
pub struct Header<'a> {
    text: &'a str,
    pub content: Range<usize>,
}

pub fn header(text: &str) -> Result<Option<Header<'_>>, &'static str> {
    let start = text.len() - text.trim_start_matches('\u{feff}').len();
    let mut lines = text[start..].split_inclusive('\n');
    let first = lines.next().unwrap_or("");
    if first.trim_end() != "---" {
        return Ok(None);
    }
    let begin = start + first.len();
    let mut end = begin;
    for line in lines {
        if end - begin > 65536 {
            break;
        }
        if matches!(line.trim_end(), "---" | "...") {
            return Ok(Some(Header {
                text,
                content: begin..end,
            }));
        }
        end += line.len();
    }
    Err("文档头部缺少结束标记或超过 64 KiB，未修改")
}

fn scalar(value: &str) -> Option<String> {
    let value = value.trim();
    if value.starts_with('"') {
        return serde_json::from_str::<String>(value).ok();
    }
    if value.starts_with('\'') {
        return Some(
            value
                .strip_prefix('\'')?
                .strip_suffix('\'')?
                .replace("''", "'"),
        );
    }
    if value.starts_with(['!', '*', '&', '|', '>', '%', '@', '#'])
        || value.contains(['[', ']', '{', '}'])
        || value.contains(" #")
        || value.contains(": ")
    {
        return None;
    }
    Some(value.to_owned())
}

impl Header<'_> {
    pub fn field(&self, key: &str) -> Result<Option<(Range<usize>, Vec<String>)>, &'static str> {
        let invalid = "该元数据包含重复字段、注释或复杂 YAML，请在编辑器中修改";
        let mut found = None;
        let mut offset = self.content.start;
        let mut lines = self.text[self.content.clone()]
            .split_inclusive('\n')
            .peekable();
        while let Some(line) = lines.next() {
            let start = offset;
            offset += line.len();
            let Some((k, raw)) = line.split_once(':') else {
                continue;
            };
            if k.starts_with(char::is_whitespace) || k.trim_end().trim_matches(['\'', '"']) != key {
                continue;
            }
            if found.is_some() {
                return Err(invalid);
            }
            let raw = raw.trim();
            let mut values = if raw.starts_with('[') {
                let list = raw
                    .strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .ok_or(invalid)?;
                if list.trim().is_empty() {
                    Vec::new()
                } else {
                    list.split(',')
                        .map(|v| scalar(v).ok_or(invalid))
                        .collect::<Result<Vec<_>, _>>()?
                }
            } else if raw.is_empty() {
                Vec::new()
            } else {
                vec![scalar(raw).ok_or(invalid)?]
            };
            let mut gap = 0;
            while let Some(next) = lines.peek() {
                let trimmed = next.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    gap += next.len();
                    lines.next();
                    continue;
                }
                if !next.starts_with(char::is_whitespace) && !trimmed.starts_with("- ") {
                    break;
                }
                if gap != 0 || !raw.is_empty() {
                    return Err(invalid);
                }
                let value = trimmed.strip_prefix("- ").ok_or(invalid)?;
                values.push(scalar(value).ok_or(invalid)?);
                offset += next.len();
                lines.next();
            }
            if values.len() > 128
                || values
                    .iter()
                    .any(|v| v.len() > 512 || v.chars().any(char::is_control))
            {
                return Err(invalid);
            }
            values.retain(|v| !v.is_empty());
            found = Some((start..offset, values));
            offset += gap;
        }
        Ok(found)
    }
}
