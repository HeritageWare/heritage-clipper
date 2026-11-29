use std::rc::Rc;

use heritage_dos_console::{COLS, KeyCode, ROWS};

use super::console::{Position, Rectangle};
use super::language::{arity, array_id, block_id};
use super::{Execution, Runtime, Value, display, number, step, text};
use crate::Error;

mod memo;

pub(super) struct Browse {
    rectangle: Rectangle,
    columns: Vec<usize>,
    first: usize,
    hit_top: bool,
    hit_bottom: bool,
}

pub(super) struct Column {
    heading: Rc<[u8]>,
    block: usize,
}

impl Runtime<'_, '_, '_> {
    pub(super) fn achoice(
        &mut self,
        line: usize,
        args: &[Value],
        _nesting: usize,
    ) -> Result<Value, Error> {
        arity(line, args, 5, 9)?;
        let rectangle = control_rectangle(line, args, 1)?;
        let array = array_id(line, &args[4])?;
        let items = self.arrays[array]
            .iter()
            .take_while(
                |value| !matches!(value, Value::Text(text) | Value::Memo(text) if text.is_empty()),
            )
            .map(|value| match value {
                Value::Text(text) | Value::Memo(text) => Ok(Rc::clone(text)),
                _ => Err(Error::new(line, "ACHOICE items must be character values")),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let enabled = match args.get(5) {
            None | Some(Value::Nil | Value::Logical(true)) => vec![true; items.len()],
            Some(Value::Logical(false)) => vec![false; items.len()],
            Some(value) => {
                let id = array_id(line, value)?;
                (0..items.len())
                    .map(|index| match self.arrays[id].get(index) {
                        None | Some(Value::Logical(true) | Value::Nil) => Ok(true),
                        Some(Value::Logical(false)) => Ok(false),
                        _ => Err(Error::new(
                            line,
                            "ACHOICE availability requires logical values",
                        )),
                    })
                    .collect::<Result<Vec<_>, _>>()?
            }
        };
        if args
            .get(6)
            .is_some_and(|value| !matches!(value, Value::Nil))
        {
            return Err(Error::new(
                line,
                "ACHOICE user callbacks are outside this profile",
            ));
        }
        let height = rectangle.height();
        let initial = optional_index(line, args.get(7), 1)?.saturating_sub(1);
        let window_row = optional_index(line, args.get(8), 0)?;
        let Some(mut selection) = enabled
            .get(initial)
            .copied()
            .filter(|on| *on)
            .map(|_| initial)
            .or_else(|| enabled.iter().position(|on| *on))
        else {
            let console = self.output.console(line)?;
            for row in 0..height {
                console.control_row(
                    &rectangle,
                    row,
                    items.get(row).map_or(b"".as_slice(), |item| item.as_ref()),
                    false,
                );
            }
            return Ok(Value::Integer(0));
        };
        let mut first = selection
            .saturating_sub(window_row.min(height - 1))
            .min(items.len().saturating_sub(height));
        let console = self.output.console(line)?;
        loop {
            first = visible_start(first, selection, height);
            for row in 0..height {
                let index = first + row;
                console.control_row(
                    &rectangle,
                    row,
                    items
                        .get(index)
                        .map_or(b"".as_slice(), |item| item.as_ref()),
                    index == selection,
                );
            }
            console
                .buffer
                .set_cursor(rectangle.start.row + selection - first, rectangle.start.col);
            let Some(key) = console.key(line, None)? else {
                return Ok(Value::Integer(0));
            };
            step(line, &mut self.remaining_steps)?;
            let next = match key.code {
                KeyCode::Enter => return Ok(Value::Integer(selection as i64 + 1)),
                KeyCode::Esc => return Ok(Value::Integer(0)),
                KeyCode::Up => enabled[..selection].iter().rposition(|on| *on),
                KeyCode::Down => enabled
                    .iter()
                    .enumerate()
                    .skip(selection + 1)
                    .find_map(|(index, on)| on.then_some(index)),
                KeyCode::Home => enabled.iter().position(|on| *on),
                KeyCode::End => enabled.iter().rposition(|on| *on),
                KeyCode::PageUp => {
                    let from = selection.saturating_sub(height);
                    (0..=from)
                        .rev()
                        .chain(from + 1..selection)
                        .find(|index| enabled[*index])
                }
                KeyCode::PageDown => {
                    let from = (selection + height).min(items.len() - 1);
                    (from..items.len())
                        .chain((selection + 1..from).rev())
                        .find(|index| enabled[*index])
                }
                _ => None,
            };
            if let Some(next) = next {
                selection = next;
            }
        }
    }

    pub(super) fn new_control(
        &mut self,
        line: usize,
        name: &str,
        args: &[Value],
    ) -> Result<Value, Error> {
        if name == "TBROWSEDB" {
            arity(line, args, 4, 4)?;
            let rectangle = control_rectangle(line, args, 3)?;
            let id = self.browses.len();
            self.browses.push(Browse {
                rectangle,
                columns: Vec::new(),
                first: 0,
                hit_top: false,
                hit_bottom: false,
            });
            Ok(Value::Browse(id))
        } else {
            arity(line, args, 2, 2)?;
            let heading = Rc::from(text(line, &args[0])?);
            let block = block_id(line, &args[1])?;
            let id = self.columns.len();
            self.columns.push(Column { heading, block });
            Ok(Value::Column(id))
        }
    }

    pub(super) fn browse_member(
        &mut self,
        line: usize,
        object: &Value,
        name: &str,
        args: Option<&[Value]>,
        nesting: usize,
    ) -> Execution<Value> {
        let Value::Browse(id) = *object else {
            return Err(Error::new(line, "expected a TBrowse object").into());
        };
        let browse = &mut self.browses[id];
        let Some(args) = args else {
            return Ok(Value::Logical(match name {
                "HITTOP" => browse.hit_top,
                "HITBOTTOM" => browse.hit_bottom,
                _ => {
                    return Err(Error::new(line, format!("unknown TBrowse property {name}")).into());
                }
            }));
        };
        let count = usize::from(name == "ADDCOLUMN");
        arity(line, args, count, count)?;
        match name {
            "ADDCOLUMN" => {
                let Value::Column(column) = args[0] else {
                    return Err(Error::new(line, "expected a TBColumn object").into());
                };
                if browse.columns.len() == COLS {
                    return Err(Error::new(line, "TBrowse column limit exceeded").into());
                }
                browse.columns.push(column);
                Ok(object.clone())
            }
            "FORCESTABLE" | "REFRESHALL" => {
                self.render_browse(line, id, nesting)?;
                Ok(if name == "FORCESTABLE" {
                    Value::Logical(true)
                } else {
                    object.clone()
                })
            }
            "UP" | "DOWN" | "GOTOP" | "GOBOTTOM" => {
                self.areas.check_mutation(line)?;
                let rows = self.areas.visible(line)?;
                let current = self
                    .areas
                    .current_record(line)?
                    .and_then(|record| rows.iter().position(|row| *row == record));
                browse.hit_top = rows.is_empty() || name == "UP" && current == Some(0);
                browse.hit_bottom =
                    rows.is_empty() || name == "DOWN" && current == rows.len().checked_sub(1);
                match name {
                    "GOTOP" | "GOBOTTOM" => self.areas.top(line, name == "GOBOTTOM")?,
                    _ => {
                        let next = if name == "UP" {
                            current.unwrap_or(rows.len()).checked_sub(1)
                        } else {
                            Some(current.map_or(0, |index| index + 1))
                        };
                        if let Some(record) = next.and_then(|index| rows.get(index)) {
                            self.areas.browse_record(line, *record)?;
                        }
                    }
                }
                self.sync_relations(line, nesting)?;
                Ok(object.clone())
            }
            _ => Err(Error::new(line, format!("unknown TBrowse method {name}")).into()),
        }
    }

    fn render_browse(&mut self, line: usize, id: usize, nesting: usize) -> Execution<()> {
        self.areas.check_mutation(line)?;
        self.output.console(line)?;
        let area = self.areas.current;
        let position = self.areas.position(line)?;
        let rows = self.areas.visible(line)?;
        let cursor = self
            .areas
            .current_record(line)?
            .and_then(|record| rows.iter().position(|row| *row == record));
        let browse = &mut self.browses[id];
        let rectangle = browse.rectangle;
        let height = rectangle.height() - 2;
        let first = browse.first.min(rows.len().saturating_sub(height));
        browse.first = cursor.map_or(first, |cursor| visible_start(first, cursor, height));
        let first = browse.first;
        let columns = browse
            .columns
            .iter()
            .map(|column| {
                let column = &self.columns[*column];
                (Rc::clone(&column.heading), column.block)
            })
            .collect::<Vec<_>>();
        let mut data = Vec::new();
        let mut widths: Vec<_> = columns
            .iter()
            .map(|(heading, _)| heading.len().max(1).min(rectangle.width()))
            .collect();
        let result: Execution<()> = (|| {
            for &record in rows.iter().skip(first).take(height) {
                let mut values = Vec::new();
                for (index, (_, block)) in columns.iter().enumerate() {
                    self.areas.current = area;
                    self.areas.browse_record(line, record)?;
                    let value = display(
                        &self.evaluate_block(line, *block, &[], nesting)?,
                        self.dates,
                    )
                    .into_owned();
                    widths[index] = widths[index].max(value.len().min(rectangle.width()));
                    values.push(value);
                }
                data.push(values);
            }
            Ok(())
        })();
        self.areas.current = area;
        let restore = self
            .areas
            .restore_position(line, position)
            .map_err(Into::into);
        result.and(restore)?;
        let console = self.output.console(line)?;
        let width = rectangle.width();
        let header = column_line(
            columns.iter().map(|(heading, _)| heading.as_ref()),
            &widths,
            width,
        );
        console.control_row(&rectangle, 0, &header, false);
        console.control_row(&rectangle, 1, &vec![0xc4; width], false);
        for row in 0..height {
            let cells = data
                .get(row)
                .map(|values| column_line(values.iter().map(Vec::as_slice), &widths, width));
            console.control_row(
                &rectangle,
                row + 2,
                cells.as_deref().unwrap_or_default(),
                cursor == Some(first + row),
            );
        }
        console.buffer.set_cursor(
            rectangle.start.row + 2 + cursor.map_or(0, |cursor| cursor - first),
            rectangle.start.col,
        );
        Ok(console.present(line)?)
    }

    pub(super) fn dbedit(
        &mut self,
        line: usize,
        args: &[Value],
        nesting: usize,
    ) -> Execution<Value> {
        arity(line, args, 4, 5)?;
        let rectangle = control_rectangle(line, args, 3)?;
        self.output.console(line)?;
        self.areas.check_mutation(line)?;
        let fields = self.areas.browse_columns(line)?;
        let columns = match args.get(4) {
            None | Some(Value::Nil) => fields,
            Some(value) => {
                let id = array_id(line, value)?;
                let names = &self.arrays[id];
                if names.is_empty() || names.len() > COLS {
                    return Err(Error::new(line, "DBEDIT requires 1 to 80 selected columns").into());
                }
                names
                    .iter()
                    .map(|name| {
                        let name = text(line, name)?.trim_ascii();
                        fields
                            .iter()
                            .find(|(field, _)| field.as_bytes().eq_ignore_ascii_case(name))
                            .cloned()
                            .ok_or_else(|| {
                                Error::new(
                                    line,
                                    format!(
                                        "unknown DBEDIT field {}",
                                        String::from_utf8_lossy(name)
                                    ),
                                )
                            })
                    })
                    .collect::<Result<Vec<_>, _>>()?
            }
        };
        let height = rectangle.height() - 2;
        let width = rectangle.width();
        let rows = self.areas.visible(line)?;
        let current = self.areas.current_record(line)?;
        let mut selection = current
            .and_then(|record| rows.iter().position(|row| *row == record))
            .unwrap_or(0);
        let mut first = selection.min(rows.len().saturating_sub(height));
        let mut left = 0;
        loop {
            if let Some(&record) = rows.get(selection)
                && self.areas.current_record(line)? != Some(record)
            {
                self.areas.browse_record(line, record)?;
                self.sync_relations(line, nesting)?;
            }
            first = visible_start(first, selection, height).min(rows.len().saturating_sub(height));
            let mut used = 0;
            let mut widths = Vec::new();
            for (heading, length) in &columns[left..] {
                let length = (*length).max(heading.len()).min(width - used);
                widths.push(length);
                used += length + 2;
                if used >= width {
                    break;
                }
            }
            let visible = &columns[left..left + widths.len()];
            let console = self.output.console(line)?;
            let header = column_line(
                visible.iter().map(|(name, _)| name.as_bytes()),
                &widths,
                width,
            );
            console.control_row(&rectangle, 0, &header, false);
            console.control_row(&rectangle, 1, &[0xc4; COLS][..width], false);
            for row in 0..height {
                let data = if let Some(&record) = rows.get(first + row) {
                    let values = visible
                        .iter()
                        .map(|(name, _)| self.areas.browse_field(line, record, name))
                        .collect::<Result<Vec<_>, _>>()?;
                    let cells = values
                        .iter()
                        .map(|value| display(value, self.dates))
                        .collect::<Vec<_>>();
                    column_line(cells.iter().map(|cell| cell.as_ref()), &widths, width)
                } else {
                    Vec::new()
                };
                console.control_row(
                    &rectangle,
                    row + 2,
                    &data,
                    !rows.is_empty() && first + row == selection,
                );
            }
            console.buffer.set_cursor(
                rectangle.start.row + 2 + selection - first,
                rectangle.start.col,
            );
            let Some(key) = console.key(line, None)? else {
                break;
            };
            step(line, &mut self.remaining_steps)?;
            let last = rows.len().saturating_sub(1);
            match key.code {
                KeyCode::Enter | KeyCode::Esc => break,
                KeyCode::Up => selection = selection.saturating_sub(1),
                KeyCode::Down => selection = (selection + 1).min(last),
                KeyCode::PageUp => selection = selection.saturating_sub(height),
                KeyCode::PageDown => selection = (selection + height).min(last),
                KeyCode::Home => selection = 0,
                KeyCode::End => selection = last,
                KeyCode::Left => left = left.saturating_sub(1),
                KeyCode::Right => left = (left + 1).min(columns.len().saturating_sub(1)),
                _ => {}
            }
        }
        Ok(Value::Nil)
    }
}

fn optional_index(line: usize, value: Option<&Value>, default: usize) -> Result<usize, Error> {
    value
        .filter(|value| !matches!(value, Value::Nil))
        .map_or(Ok(default), |value| {
            usize::try_from(number(line, value)?)
                .map_err(|_| Error::new(line, "expected a nonnegative menu position"))
        })
}

fn visible_start(first: usize, cursor: usize, height: usize) -> usize {
    first.min(cursor).max((cursor + 1).saturating_sub(height))
}

fn control_rectangle(line: usize, args: &[Value], min_height: usize) -> Result<Rectangle, Error> {
    let start = Position::new(line, &args[0], &args[1])?;
    let end = Position::new(line, &args[2], &args[3])?;
    let rectangle = Rectangle { start, end }.clipped();
    if end.row < start.row
        || end.col < start.col
        || rectangle.width() == 0
        || rectangle.height() < min_height
        || start.row >= ROWS
        || start.col >= COLS
    {
        return Err(Error::new(line, "invalid control rectangle"));
    }
    Ok(rectangle)
}

fn column_line<'a>(
    values: impl Iterator<Item = &'a [u8]>,
    widths: &[usize],
    limit: usize,
) -> Vec<u8> {
    let mut row = Vec::new();
    for (index, (value, width)) in values.zip(widths).enumerate() {
        if index > 0 {
            row.extend_from_slice(b"  ");
        }
        let start = row.len();
        row.extend_from_slice(&value[..value.len().min(*width)]);
        row.resize(start + *width, b' ');
        if row.len() >= limit {
            row.truncate(limit);
            break;
        }
    }
    row
}
