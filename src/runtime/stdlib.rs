use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::rc::Rc;

use super::date::DateSettings;
use super::language::{arity, array_id, block_id};
use super::{
    Decimal, Execution, MAX_TEXT_BYTES, Runtime, Value, decimal, display, number, numeric, step,
    text,
};
use crate::Error;

pub(super) fn arity_range(name: &str) -> Option<(usize, usize)> {
    Some(match name {
        "ASC" | "LTRIM" | "RTRIM" | "LEN" | "SPACE" | "ABS" | "INT" | "SQRT" | "EXP" | "LOG"
        | "CDOW" | "CMONTH" | "ATAIL" | "ACLONE" | "VALTYPE" | "FILE" | "MEMOREAD" => (1, 1),
        "AT" | "RAT" | "LEFT" | "RIGHT" | "REPLICATE" | "ROUND" | "MAX" | "MIN" | "MOD"
        | "AINS" | "MEMOWRIT" => (2, 2),
        "PADL" | "PADC" | "SUBSTR" => (2, 3),
        "AEVAL" | "ASCAN" | "AFILL" => (2, 4),
        "ASORT" | "MLCOUNT" => (1, 4),
        "ACOPY" => (2, 5),
        "STRTRAN" => (2, 5),
        "STUFF" => (4, 4),
        "MEMOLINE" => (1, 5),
        "IIF" | "IF" => (3, 3),
        _ => return None,
    })
}

impl Runtime<'_, '_, '_> {
    pub(super) fn standard_function(
        &mut self,
        line: usize,
        name: &str,
        args: &[Value],
        nesting: usize,
    ) -> Execution<Value> {
        let (minimum, maximum) = arity_range(name).unwrap();
        arity(line, args, minimum, maximum)?;
        let value = match name {
            "LEN" => {
                let len = match &args[0] {
                    Value::Array(id) => self.arrays[*id].len(),
                    value => text(line, value)?.len(),
                };
                Ok(Value::Integer(len as i64))
            }
            "ABS" | "INT" | "ROUND" | "MAX" | "MIN" | "MOD" | "SQRT" | "EXP" | "LOG" => {
                math(line, name, args).map_err(Into::into)
            }
            "CDOW" | "CMONTH" => date_name(line, name, &args[0]).map_err(Into::into),
            "AEVAL" | "ASCAN" | "ASORT" | "ACOPY" | "AFILL" | "AINS" | "ACLONE" | "ATAIL" => {
                self.array_library(line, name, args, nesting)
            }
            "VALTYPE" => Ok(characters([match args[0] {
                Value::Nil => b'U',
                Value::Text(_) => b'C',
                Value::Memo(_) => b'M',
                Value::Integer(_) | Value::Decimal(_) => b'N',
                Value::Logical(_) => b'L',
                Value::Date(_) => b'D',
                Value::Block(_) => b'B',
                Value::Array(_) => b'A',
                Value::Browse(_) | Value::Column(_) | Value::Error(_) => b'O',
            }])),
            "FILE" | "MEMOREAD" | "MEMOWRIT" => {
                let path = self.areas.file_path(text(line, &args[0])?);
                match name {
                    "FILE" => Ok(Value::Logical(file_exists(&path))),
                    "MEMOWRIT" => {
                        let source = text(line, &args[1])?;
                        let mut bytes = Vec::with_capacity(source.len() + 1);
                        bytes.extend_from_slice(source);
                        bytes.push(0x1a);
                        Ok(Value::Logical(fs::write(path, bytes).is_ok()))
                    }
                    _ => {
                        let result = (|| {
                            if !path.is_file() {
                                return None;
                            }
                            let mut bytes = Vec::new();
                            File::open(path)
                                .ok()?
                                .take(MAX_TEXT_BYTES as u64 + 2)
                                .read_to_end(&mut bytes)
                                .ok()?;
                            if bytes.last() == Some(&0x1a) {
                                bytes.pop();
                            }
                            Some(bytes)
                        })();
                        let bytes = result.unwrap_or_default();
                        check_text_size(line, bytes.len())?;
                        Ok(characters(bytes))
                    }
                }
            }
            "MEMOLINE" | "MLCOUNT" => memo_text(line, name, args).map_err(Into::into),
            "PADL" | "PADC" => pad(line, name, args, self.dates).map_err(Into::into),
            _ => string(line, name, args).map_err(Into::into),
        }?;
        if let Value::Text(bytes) = &value {
            self.remaining_concat = self
                .remaining_concat
                .checked_sub(bytes.len())
                .ok_or_else(|| Error::new(line, "character allocation limit exceeded"))?;
        }
        Ok(value)
    }

    fn array_library(
        &mut self,
        line: usize,
        name: &str,
        args: &[Value],
        nesting: usize,
    ) -> Execution<Value> {
        let id = array_id(line, &args[0])?;
        let len = self.arrays[id].len();
        let array = || Ok(args[0].clone());
        match name {
            "ATAIL" => Ok(self.arrays[id].last().cloned().unwrap_or(Value::Nil)),
            "AINS" => {
                let position = number(line, &args[1])?;
                if (1..=len as i64).contains(&position) {
                    self.arrays[id].pop();
                    self.arrays[id].insert(position as usize - 1, Value::Nil);
                }
                array()
            }
            "ACLONE" => Ok(self.clone_array(line, id)?),
            "ACOPY" => {
                let target = array_id(line, &args[1])?;
                let (start, end) = array_range(line, args, len, 2)?;
                let at = array_start(line, args, 4, self.arrays[target].len())?;
                let count = (end - start).min(self.arrays[target].len() - at);
                let values = self.arrays[id][start..start + count].to_vec();
                self.arrays[target][at..at + count].clone_from_slice(&values);
                Ok(args[1].clone())
            }
            "AFILL" => {
                let (start, end) = array_range(line, args, len, 2)?;
                self.arrays[id][start..end].fill(args[1].clone());
                array()
            }
            "ASORT" => {
                let (start, end) = array_range(line, args, len, 1)?;
                let block = optional(args, 3)
                    .map(|value| block_id(line, value))
                    .transpose()?;
                let mut items = self.arrays[id][start..end].to_vec();
                if let Some(block) = block {
                    let mut buffer = items.clone();
                    sort_by(&mut items, &mut buffer, &mut |left, right| {
                        let args = [left.clone(), right.clone()];
                        let Value::Logical(before) =
                            self.evaluate_block(line, block, &args, nesting)?
                        else {
                            return Err(Error::new(
                                line,
                                "ASORT requires a logical comparison result",
                            )
                            .into());
                        };
                        Ok(before)
                    })?;
                } else {
                    items.sort_by(array_compare);
                }
                if let Some(target) = self.arrays[id].get_mut(start..end) {
                    target.clone_from_slice(&items);
                } else {
                    return Err(Error::new(line, "ASORT array resized during comparison").into());
                }
                array()
            }
            "AEVAL" | "ASCAN" => {
                let (start, end) = array_range(line, args, len, 2)?;
                let block = match args[1] {
                    Value::Block(id) => Some(id),
                    _ if name == "AEVAL" => Some(block_id(line, &args[1])?),
                    _ => None,
                };
                for at in start..end {
                    let Some(item) = self.arrays[id].get(at).cloned() else {
                        break;
                    };
                    let matched = if let Some(block) = block {
                        let values = [item, Value::Integer(at as i64 + 1)];
                        let count = if name == "AEVAL" { 2 } else { 1 };
                        matches!(
                            self.evaluate_block(line, block, &values[..count], nesting)?,
                            Value::Logical(true)
                        )
                    } else {
                        match (&item, &args[1]) {
                            (
                                Value::Text(value) | Value::Memo(value),
                                Value::Text(needle) | Value::Memo(needle),
                            ) => super::compare_text(value, needle, self.exact).is_eq(),
                            _ => {
                                item == args[1]
                                    || item
                                        .numeric()
                                        .zip(args[1].numeric())
                                        .is_some_and(|(a, b)| a == b)
                            }
                        }
                    };
                    if name == "ASCAN" && matched {
                        return Ok(Value::Integer(at as i64 + 1));
                    }
                }
                if name == "ASCAN" {
                    Ok(Value::Integer(0))
                } else {
                    array()
                }
            }
            _ => unreachable!(),
        }
    }

    fn clone_array(&mut self, line: usize, root: usize) -> Result<Value, Error> {
        let mut visited = HashMap::new();
        let mut pending = vec![root];
        let first = self.arrays.len();
        visited.insert(root, first);
        let mut copies = Vec::new();
        while let Some(id) = pending.pop() {
            step(line, &mut self.remaining_steps)?;
            let mut items = self.arrays[id].clone();
            for item in &mut items {
                if let Value::Array(child) = item {
                    let next = first + visited.len();
                    *child = *visited.entry(*child).or_insert_with(|| {
                        pending.push(*child);
                        next
                    });
                }
            }
            copies.push((visited[&id], items));
        }
        let slots = copies.iter().map(|(_, items)| items.len()).sum::<usize>();
        if self.array_slots + slots > super::language::MAX_ARRAY_SLOTS {
            return Err(Error::new(line, "array size limit exceeded"));
        }
        copies.sort_unstable_by_key(|(id, _)| *id);
        for (_, items) in copies {
            self.new_array(line, items)?;
        }
        Ok(Value::Array(first))
    }
}

fn array_compare(left: &Value, right: &Value) -> Ordering {
    let rank = |value: &Value| match value {
        Value::Array(_)
        | Value::Block(_)
        | Value::Browse(_)
        | Value::Column(_)
        | Value::Error(_) => 0,
        Value::Text(_) | Value::Memo(_) => 1,
        Value::Logical(_) => 2,
        Value::Date(_) => 3,
        Value::Integer(_) | Value::Decimal(_) => 4,
        Value::Nil => 5,
    };
    match (left, right) {
        (Value::Text(a) | Value::Memo(a), Value::Text(b) | Value::Memo(b)) => a.cmp(b),
        (Value::Date(a), Value::Date(b)) => a.cmp(b),
        (Value::Logical(a), Value::Logical(b)) => a.cmp(b),
        _ => left
            .numeric()
            .zip(right.numeric())
            .map_or_else(|| rank(left).cmp(&rank(right)), |(a, b)| a.cmp(&b)),
    }
}

fn sort_by(
    items: &mut [Value],
    buffer: &mut [Value],
    before: &mut impl FnMut(&Value, &Value) -> Execution<bool>,
) -> Execution<()> {
    if items.len() < 2 {
        return Ok(());
    }
    let middle = items.len() / 2;
    let (left, right) = items.split_at_mut(middle);
    let (first, second) = buffer.split_at_mut(middle);
    sort_by(left, first, before)?;
    sort_by(right, second, before)?;
    let (mut left, mut right) = (&*left, &*right);
    for item in buffer.iter_mut() {
        let use_right = match (left.first(), right.first()) {
            (Some(a), Some(b)) => before(b, a)?,
            (None, _) => true,
            (_, None) => false,
        };
        let source = if use_right { &mut right } else { &mut left };
        let (value, rest) = source.split_first().unwrap();
        *item = value.clone();
        *source = rest;
    }
    items.clone_from_slice(buffer);
    Ok(())
}

fn array_start(line: usize, args: &[Value], at: usize, len: usize) -> Result<usize, Error> {
    let start = optional_number(line, args, at, 1)?.saturating_sub(1);
    Ok((start.max(0) as usize).min(len))
}

fn array_range(
    line: usize,
    args: &[Value],
    len: usize,
    at: usize,
) -> Result<(usize, usize), Error> {
    let start = array_start(line, args, at, len)?;
    let count = optional_number(line, args, at + 1, len as i64)?.max(0) as usize;
    Ok((start, start.saturating_add(count).min(len)))
}

fn optional(args: &[Value], index: usize) -> Option<&Value> {
    args.get(index).filter(|value| !matches!(value, Value::Nil))
}

fn optional_number(line: usize, args: &[Value], at: usize, default: i64) -> Result<i64, Error> {
    optional(args, at).map_or(Ok(default), |value| number(line, value))
}

fn characters(bytes: impl Into<Rc<[u8]>>) -> Value {
    Value::Text(bytes.into())
}

fn check_text_size(line: usize, length: usize) -> Result<(), Error> {
    if length > MAX_TEXT_BYTES {
        return Err(Error::new(line, "character value size limit exceeded"));
    }
    Ok(())
}

fn pad(line: usize, name: &str, args: &[Value], dates: DateSettings) -> Result<Value, Error> {
    let source = match args[0] {
        Value::Text(_)
        | Value::Memo(_)
        | Value::Integer(_)
        | Value::Decimal(_)
        | Value::Date(_) => display(&args[0], dates),
        _ => return Ok(characters(b"".as_slice())),
    };
    let width = number(line, &args[1])?.max(0) as usize;
    check_text_size(line, width)?;
    let fill = optional(args, 2)
        .map(|value| text(line, value))
        .transpose()?
        .and_then(|bytes| bytes.first())
        .copied()
        .unwrap_or(b' ');
    let source = &source[..source.len().min(width)];
    let missing = width - source.len();
    let left = if name == "PADL" { missing } else { missing / 2 };
    let mut result = vec![fill; left];
    result.extend_from_slice(source);
    result.resize(width, fill);
    Ok(characters(result))
}

fn string(line: usize, name: &str, args: &[Value]) -> Result<Value, Error> {
    if name == "SPACE" {
        let len = number(line, &args[0])?.max(0) as usize;
        check_text_size(line, len)?;
        return Ok(characters(vec![b' '; len]));
    }
    let source = text(line, &args[0])?;
    match name {
        "ASC" => Ok(Value::Integer(i64::from(
            source.first().copied().unwrap_or(0),
        ))),
        "AT" | "RAT" => {
            let target = text(line, &args[1])?;
            let result = if source.is_empty() {
                None
            } else if name == "AT" {
                occurrences(target, source, true).next()
            } else {
                occurrences(target, source, true).last()
            };
            Ok(Value::Integer(result.map_or(0, |at| at as i64 + 1)))
        }
        "LTRIM" | "RTRIM" => {
            let result = if name == "LTRIM" {
                let start = source
                    .iter()
                    .position(|byte| *byte != b' ')
                    .unwrap_or(source.len());
                &source[start..]
            } else {
                let end = source
                    .iter()
                    .rposition(|byte| *byte != b' ')
                    .map_or(0, |at| at + 1);
                &source[..end]
            };
            Ok(characters(result))
        }
        "LEFT" | "RIGHT" | "SUBSTR" => {
            let len = source.len() as i64;
            let offset = number(line, &args[1])?;
            let (start, end) = match name {
                "LEFT" => (0, offset.clamp(0, len)),
                "RIGHT" => (len - offset.clamp(0, len), len),
                _ => {
                    let start = if offset < 0 { len + offset } else { offset - 1 }.clamp(0, len);
                    let count = optional_number(line, args, 2, len)?.clamp(0, len);
                    (start, (start + count).min(len))
                }
            };
            Ok(characters(&source[start as usize..end as usize]))
        }
        "REPLICATE" => {
            let count = number(line, &args[1])?.max(0) as usize;
            check_text_size(line, source.len().saturating_mul(count))?;
            if source.is_empty() {
                return Ok(characters(source));
            }
            Ok(characters(source.repeat(count)))
        }
        "STUFF" => {
            let start = number(line, &args[1])?
                .saturating_sub(1)
                .clamp(0, source.len() as i64) as usize;
            let delete = number(line, &args[2])?.clamp(0, (source.len() - start) as i64) as usize;
            let insert = text(line, &args[3])?;
            check_text_size(line, source.len() - delete + insert.len())?;
            let mut bytes = source[..start].to_vec();
            bytes.extend_from_slice(insert);
            bytes.extend_from_slice(&source[start + delete..]);
            Ok(characters(bytes))
        }
        "STRTRAN" => strtran(line, source, args),
        _ => unreachable!(),
    }
}

fn strtran(line: usize, source: &[u8], args: &[Value]) -> Result<Value, Error> {
    let find = text(line, &args[1])?;
    let insert = optional(args, 2).map_or(Ok(b"".as_slice()), |value| text(line, value))?;
    let first = optional_number(line, args, 3, 1)?;
    let count = optional_number(line, args, 4, -1)?;
    if first < 1 {
        return Ok(characters(b"".as_slice()));
    }
    if find.is_empty() || count == 0 {
        return Ok(characters(source));
    }
    let mut bytes = Vec::new();
    let mut consumed = 0;
    let limit = if count < 0 {
        i64::MAX
    } else {
        first.saturating_add(count)
    };
    for (index, at) in occurrences(source, find, false).enumerate() {
        let occurrence = index as i64 + 1;
        if occurrence >= limit {
            break;
        }
        let replacement = if occurrence >= first { insert } else { find };
        check_text_size(line, bytes.len() + at - consumed + replacement.len())?;
        bytes.extend_from_slice(&source[consumed..at]);
        bytes.extend_from_slice(replacement);
        consumed = at + find.len();
    }
    let rest = &source[consumed..];
    check_text_size(line, bytes.len() + rest.len())?;
    bytes.extend_from_slice(rest);
    Ok(characters(bytes))
}

fn occurrences<'a>(
    source: &'a [u8],
    needle: &'a [u8],
    overlapping: bool,
) -> impl Iterator<Item = usize> + 'a {
    // A prefix table lets the search resume inside a partial match.
    let mut prefix = vec![0; needle.len()];
    let mut matched = 0;
    for index in 1..needle.len() {
        while matched > 0 && needle[index] != needle[matched] {
            matched = prefix[matched - 1];
        }
        matched += usize::from(needle[index] == needle[matched]);
        prefix[index] = matched;
    }
    matched = 0;
    source.iter().enumerate().filter_map(move |(index, byte)| {
        while matched > 0 && *byte != needle[matched] {
            matched = prefix[matched - 1];
        }
        matched += usize::from(*byte == needle[matched]);
        if matched == needle.len() {
            matched = if overlapping { prefix[matched - 1] } else { 0 };
            Some(index + 1 - needle.len())
        } else {
            None
        }
    })
}

fn file_exists(path: &Path) -> bool {
    let Some(pattern) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if !pattern.contains(['*', '?']) {
        return path.is_file();
    }
    let pattern = if pattern == "*.*" { "*" } else { pattern };
    let directory = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::read_dir(directory).is_ok_and(|mut entries| {
        entries.any(|entry| {
            entry.is_ok_and(|entry| {
                entry.file_name().to_str().is_some_and(|name| {
                    !name.starts_with('.') && wildcard(pattern.as_bytes(), name.as_bytes())
                }) && entry.path().is_file()
            })
        })
    })
}

fn wildcard(mut pattern: &[u8], mut name: &[u8]) -> bool {
    let mut star = None;
    while let Some((&byte, tail)) = name.split_first() {
        match pattern.split_first() {
            Some((&b'*', rest)) => {
                pattern = rest;
                star = Some((rest, name));
            }
            Some((&literal, rest)) if literal == b'?' || literal.eq_ignore_ascii_case(&byte) => {
                pattern = rest;
                name = tail;
            }
            _ => {
                let Some((rest, previous)) = star else {
                    return false;
                };
                name = &previous[1..];
                pattern = rest;
                star = Some((rest, name));
            }
        }
    }
    pattern.iter().all(|&byte| byte == b'*')
}

fn math(line: usize, name: &str, args: &[Value]) -> Result<Value, Error> {
    if matches!(name, "MAX" | "MIN")
        && let [Value::Date(a), Value::Date(b)] = args
    {
        return Ok(Value::Date(if name == "MAX" {
            (*a).max(*b)
        } else {
            (*a).min(*b)
        }));
    }
    let value = numeric(line, &args[0])?;
    let result = match name {
        "ABS" if value < 0.into() => value.negate(),
        "ABS" => Some(value),
        "INT" => Some(value.truncate()),
        "ROUND" => value.round(number(line, &args[1])?),
        "MAX" | "MIN" => {
            let right = numeric(line, &args[1])?;
            return Ok(args[usize::from(if name == "MAX" {
                value < right
            } else {
                value > right
            })]
            .clone());
        }
        "MOD" => {
            let divisor = numeric(line, &args[1])?;
            if divisor == 0.into() {
                Some(value)
            } else {
                value.modulo(divisor)
            }
        }
        "SQRT" | "EXP" | "LOG" => {
            let value = value.as_float();
            let result = match name {
                "SQRT" => value.max(0.0).sqrt(),
                "EXP" => value.exp(),
                _ if value <= 0.0 => {
                    return Err(Error::new(line, "LOG requires a positive number"));
                }
                _ => value.ln(),
            };
            Decimal::parse(&result.to_string()).or_else(|| {
                let fixed = format!("{result:.18}");
                Decimal::parse(fixed.trim_end_matches('0').trim_end_matches('.'))
            })
        }
        _ => unreachable!(),
    };
    let value = decimal(line, result)?;
    Ok(value
        .numeric()
        .and_then(Decimal::integer)
        .map_or(value, Value::Integer))
}

fn date_name(line: usize, name: &str, value: &Value) -> Result<Value, Error> {
    let Value::Date(date) = value else {
        return Err(Error::new(line, "expected a date"));
    };
    let label = if name == "CDOW" {
        [
            "",
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ][date.part("DOW") as usize]
    } else {
        [
            "",
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ][date.part("MONTH") as usize]
    };
    Ok(characters(label.as_bytes()))
}

fn memo_text(line: usize, name: &str, args: &[Value]) -> Result<Value, Error> {
    let source = text(line, &args[0])?;
    let width = optional_number(line, args, 1, 79)?.clamp(4, 254) as usize;
    let offset = usize::from(name == "MEMOLINE");
    let tab = optional_number(line, args, 2 + offset, 4)?.clamp(1, width as i64 - 1) as usize;
    let wrap = match optional(args, 3 + offset) {
        Some(Value::Logical(wrap)) => *wrap,
        None => true,
        _ => return Err(Error::new(line, "expected a logical value")),
    };
    let target = if name == "MEMOLINE" {
        let target = optional_number(line, args, 2, 1)?;
        if target < 1 {
            return Ok(characters(b"".as_slice()));
        }
        Some(target as usize)
    } else {
        None
    };
    let mut reader = MemoLines {
        source,
        width,
        tab,
        wrap,
    };
    if let Some(target) = target {
        let mut result = reader.nth(target - 1);
        if let Some(result) = &mut result {
            result.resize(width, b' ');
        }
        return Ok(characters(result.unwrap_or_default()));
    }
    Ok(Value::Integer(reader.count() as i64))
}

struct MemoLines<'a> {
    source: &'a [u8],
    width: usize,
    tab: usize,
    wrap: bool,
}

impl Iterator for MemoLines<'_> {
    type Item = Vec<u8>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.source.is_empty() {
            return None;
        }
        let mut result = Vec::new();
        let mut at = 0;
        let mut last_space = None;
        while let Some(&byte) = self.source.get(at) {
            if matches!(byte, b'\r' | b'\n') {
                at += if self.source[at..].starts_with(b"\r\n") {
                    2
                } else {
                    1
                };
                break;
            }
            if self.source[at..].starts_with(b"\x8d\n") {
                at += 2;
                if self.wrap {
                    continue;
                }
                break;
            }
            if result.len() == self.width && self.wrap {
                if matches!(byte, b' ' | b'\t') {
                    at += 1;
                } else if let Some((resume, keep)) = last_space {
                    at = resume;
                    result.truncate(keep);
                }
                break;
            }
            if result.len() == self.width {
                at += 1;
                continue;
            }
            if matches!(byte, b' ' | b'\t') {
                last_space = Some((at + 1, result.len()));
            }
            if byte == b'\t' {
                let count = self.tab - result.len() % self.tab;
                result.resize((result.len() + count).min(self.width), b' ');
            } else {
                result.push(byte);
            }
            at += 1;
        }
        self.source = &self.source[at..];
        Some(result)
    }
}
