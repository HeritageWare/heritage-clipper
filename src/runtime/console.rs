use std::rc::Rc;
use std::time::Duration;

use heritage_dos_console::{
    Attr, BoxStyle, COLS, ConsoleBackend, KeyCode, KeyEvent, ROWS, ScreenBuffer, encode_char,
};

use super::date::DateSettings;
use super::{MAX_TEXT_BYTES, Slot, Value, number, step};
use crate::Error;

mod field;
mod menus;
use field::Field;
use menus::Menus;

#[derive(Clone, Copy)]
pub(super) struct Position {
    pub row: usize,
    pub col: usize,
}

impl Position {
    pub fn new(line: usize, row: &Value, col: &Value) -> Result<Self, Error> {
        let coordinate = |value| {
            usize::try_from(number(line, value)?)
                .map_err(|_| Error::new(line, "expected a nonnegative screen coordinate"))
        };
        Ok(Self {
            row: coordinate(row)?,
            col: coordinate(col)?,
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Rectangle {
    pub start: Position,
    pub end: Position,
}

impl Rectangle {
    pub fn clipped(&self) -> Self {
        Self {
            start: self.start,
            end: Position {
                row: self.end.row.min(ROWS - 1),
                col: self.end.col.min(COLS - 1),
            },
        }
    }

    pub fn width(&self) -> usize {
        (self.end.col + 1).saturating_sub(self.start.col)
    }

    pub fn height(&self) -> usize {
        (self.end.row + 1).saturating_sub(self.start.row)
    }
}

const DEFAULT_COLORS: &[u8] = b"W/N,N/W";
const COLOR_PAIRS: usize = 5;
const MAX_FIELDS: usize = 256;
pub(super) const MAX_ALERT_OPTIONS: usize = 4;

#[derive(Clone, Copy)]
struct Colors {
    standard: Attr,
    enhanced: Attr,
    unselected: Option<Attr>,
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            standard: Attr::from_dos_byte(0x07),
            enhanced: Attr::from_dos_byte(0x70),
            unselected: None,
        }
    }
}

impl Colors {
    fn apply(mut self, line: usize, spec: &[u8]) -> Result<Self, Error> {
        for (index, pair) in color_pairs(spec).enumerate() {
            if index == COLOR_PAIRS {
                return Err(Error::new(line, "SETCOLOR accepts up to five color pairs"));
            }
            let pair = pair.trim_ascii();
            if pair.is_empty() {
                continue;
            }
            let attr =
                Self::pair(pair).ok_or_else(|| Error::new(line, "invalid Clipper color pair"))?;
            match index {
                0 => self.standard = attr,
                1 => self.enhanced = attr,
                4 => self.unselected = Some(attr),
                _ => {}
            }
        }
        Ok(self)
    }

    fn pair(pair: &[u8]) -> Option<Attr> {
        let mut halves = pair.split(|byte| *byte == b'/');
        let foreground = halves.next()?;
        let background = halves.next().unwrap_or(b"N");
        if halves.next().is_some() {
            return None;
        }
        let fg = Self::component(foreground)?;
        let mut bg = Self::component(background)?;
        if pair.contains(&b'*') {
            bg |= 8;
        }
        Some(Attr::from_dos_byte(fg | (bg << 4)))
    }

    fn component(component: &[u8]) -> Option<u8> {
        let name: Vec<_> = component
            .iter()
            .filter_map(|byte| match byte {
                b'+' | b'*' => None,
                byte if byte.is_ascii_whitespace() => None,
                byte => Some(byte.to_ascii_uppercase()),
            })
            .collect();
        let base = match name.as_slice() {
            b"N" | b"" => 0,
            b"B" => 1,
            b"G" => 2,
            b"BG" => 3,
            b"R" => 4,
            b"RB" => 5,
            b"GR" => 6,
            b"W" => 7,
            _ => return None,
        };
        Some(if component.contains(&b'+') {
            base | 8
        } else {
            base
        })
    }
}

fn color_pairs(spec: &[u8]) -> impl Iterator<Item = &[u8]> {
    spec.split(|byte| *byte == b',')
}

pub(super) struct Console<'backend> {
    backend: &'backend mut dyn ConsoleBackend,
    pub buffer: ScreenBuffer,
    presented: Option<ScreenBuffer>,
    colors: Colors,
    color_spec: Rc<[u8]>,
    fields: Vec<Field>,
    insert: bool,
    menus: Menus,
}

impl<'backend> Console<'backend> {
    pub fn new(backend: &'backend mut dyn ConsoleBackend) -> Self {
        Self {
            backend,
            buffer: ScreenBuffer::default(),
            presented: None,
            colors: Colors::default(),
            color_spec: Rc::from(DEFAULT_COLORS),
            fields: Vec::new(),
            insert: false,
            menus: Menus::default(),
        }
    }

    pub fn present(&mut self, line: usize) -> Result<(), Error> {
        if self.presented.as_ref() != Some(&self.buffer) {
            self.backend
                .present(&self.buffer)
                .map_err(|error| Error::new(line, format!("could not present screen: {error}")))?;
            self.presented = Some(self.buffer.clone());
        }
        Ok(())
    }

    pub fn key(
        &mut self,
        line: usize,
        timeout: Option<Duration>,
    ) -> Result<Option<KeyEvent>, Error> {
        self.present(line)?;
        self.backend
            .read_key(timeout)
            .map_err(|error| Error::new(line, format!("could not read keyboard: {error}")))
    }

    pub fn inkey(&mut self, line: usize, timeout: Option<Duration>) -> Result<i64, Error> {
        Ok(self
            .key(line, timeout)?
            .map_or(0, |event| key_number(event, &self.buffer)))
    }

    pub fn set_color(&mut self, line: usize, spec: Option<&[u8]>) -> Result<Value, Error> {
        let previous = Value::Text(Rc::clone(&self.color_spec));
        if let Some(spec) = spec {
            let colors = self.colors.apply(line, spec)?;
            let mut pairs: [&[u8]; COLOR_PAIRS] = [&[]; COLOR_PAIRS];
            for (slot, old_pair) in pairs.iter_mut().zip(color_pairs(&self.color_spec)) {
                *slot = old_pair;
            }
            for (slot, new_pair) in pairs.iter_mut().zip(color_pairs(spec)) {
                if !new_pair.trim_ascii().is_empty() {
                    *slot = new_pair;
                }
            }
            let count = pairs
                .iter()
                .rposition(|pair| !pair.is_empty())
                .map_or(0, |last| last + 1);
            let merged = pairs[..count].join(&b',');
            if merged.len() > MAX_TEXT_BYTES {
                return Err(Error::new(line, "character value size limit exceeded"));
            }
            self.colors = colors;
            self.color_spec = Rc::from(merged);
        }
        Ok(previous)
    }

    pub fn clear(&mut self) {
        self.buffer.clear(self.colors.standard);
        self.buffer.set_cursor(0, 0);
    }

    pub fn scroll(&mut self, rect: Rectangle, vertical: i64, horizontal: i64) {
        let Rectangle { start, end } = rect;
        if vertical == 0 && horizontal == 0 {
            self.buffer
                .clear_region(start.row, start.col, end.row, end.col, self.colors.standard);
            return;
        }

        let previous = self.buffer.clone();
        let rows = start.row as i64..=end.row as i64;
        let cols = start.col as i64..=end.col as i64;
        for row in rows.clone() {
            for col in cols.clone() {
                let source_row = row.saturating_add(vertical);
                let source_col = col.saturating_add(horizontal);
                let source = if rows.contains(&source_row) && cols.contains(&source_col) {
                    previous.cell(source_row as usize, source_col as usize)
                } else {
                    None
                };
                let (byte, attr) =
                    source.map_or((b' ', self.colors.standard), |cell| (cell.ch, cell.attr));
                self.buffer.set_cell(row as usize, col as usize, byte, attr);
            }
        }
    }

    pub fn control_row(&mut self, rectangle: &Rectangle, row: usize, bytes: &[u8], selected: bool) {
        let attr = if selected {
            self.colors.enhanced
        } else {
            self.colors.standard
        };
        let end = rectangle.width();
        let row = rectangle.start.row + row;
        self.buffer.write_bytes(
            row,
            rectangle.start.col,
            &bytes[..bytes.len().min(end)],
            attr,
        );
        for col in bytes.len().min(end)..end {
            self.buffer
                .set_cell(row, rectangle.start.col + col, b' ', attr);
        }
    }

    pub fn say(
        &mut self,
        line: usize,
        position: Position,
        bytes: &[u8],
        color: Option<&[u8]>,
    ) -> Result<Position, Error> {
        let attr = self.colors.apply(line, color.unwrap_or_default())?.standard;
        self.buffer
            .write_bytes(position.row, position.col, bytes, attr);
        let end = Position {
            col: position.col.saturating_add(bytes.len()),
            ..position
        };
        self.buffer.set_cursor(end.row, end.col);
        Ok(end)
    }

    pub fn write(&mut self, bytes: &[u8]) {
        let (row, col, _) = self.buffer.cursor();
        let (mut row, mut col) = (usize::from(row), usize::from(col));
        for &byte in bytes {
            match byte {
                b'\r' => col = 0,
                b'\n' => row += 1,
                byte => {
                    self.buffer.set_cell(row, col, byte, self.colors.standard);
                    col += 1;
                    if col == COLS {
                        col = 0;
                        row += 1;
                    }
                }
            }
            if row == ROWS {
                self.buffer
                    .scroll_region_up(0, 0, ROWS - 1, COLS - 1, 1, self.colors.standard);
                row -= 1;
            }
        }
        self.buffer.set_cursor(row, col);
    }

    pub fn draw_box(&mut self, rect: Rectangle, style: BoxStyle, fill: Option<u8>) {
        let Rectangle { start, end } = rect;
        let attr = self.colors.standard;
        self.buffer
            .draw_box(start.row, start.col, end.row, end.col, style, attr);
        if let Some(fill) = fill
            && end.row > start.row.saturating_add(1)
            && end.col > start.col.saturating_add(1)
        {
            for row in start.row + 1..end.row.min(ROWS) {
                for col in start.col + 1..end.col.min(COLS) {
                    self.buffer.set_cell(row, col, fill, attr);
                }
            }
        }
        self.buffer
            .set_cursor(start.row.saturating_add(1), start.col.saturating_add(1));
    }

    pub fn save(&self, rect: Rectangle) -> Value {
        let rect = rect.clipped();
        let mut bytes = Vec::with_capacity(rect.width() * rect.height() * 2);
        for row in rect.start.row..=rect.end.row {
            for col in rect.start.col..=rect.end.col {
                let cell = self.buffer.cell(row, col).unwrap();
                bytes.extend_from_slice(&[cell.ch, cell.attr.to_dos_byte()]);
            }
        }
        Value::Text(Rc::from(bytes))
    }

    pub fn restore(&mut self, line: usize, rect: Rectangle, bytes: &[u8]) -> Result<(), Error> {
        let rect = rect.clipped();
        let (width, height) = (rect.width(), rect.height());
        if bytes.len() != width * height * 2 {
            return Err(Error::new(line, "screen data does not match the rectangle"));
        }
        for (index, &[ch, attr]) in bytes.as_chunks::<2>().0.iter().enumerate() {
            self.buffer.set_cell(
                rect.start.row + index / width,
                rect.start.col + index % width,
                ch,
                Attr::from_dos_byte(attr),
            );
        }
        Ok(())
    }

    pub fn add_field(
        &mut self,
        line: usize,
        position: Position,
        slot: Slot,
        picture: Option<&[u8]>,
        color: Option<&[u8]>,
        dates: DateSettings,
    ) -> Result<(), Error> {
        if self.fields.len() == MAX_FIELDS {
            return Err(Error::new(line, "GET field limit exceeded"));
        }
        let colors = if let Some(color) = color {
            Colors {
                unselected: None,
                ..self.colors
            }
            .apply(line, color)?
        } else {
            self.colors
        };
        let field = Field::new(line, position, slot, picture, colors, dates)?;
        field.render(&mut self.buffer, false);
        self.buffer.set_cursor(position.row, position.col);
        self.fields.push(field);
        Ok(())
    }

    pub fn read_fields(&mut self, line: usize, remaining_steps: &mut usize) -> Result<(), Error> {
        let mut fields = std::mem::take(&mut self.fields);
        if fields.is_empty() {
            return Ok(());
        }
        for field in &mut fields {
            field.reset(line)?;
            field.render(&mut self.buffer, false);
        }
        let mut index = 0;
        let commit = loop {
            fields[index].render(&mut self.buffer, true);
            fields[index].place_cursor(&mut self.buffer);
            let Some(event) = self.key(line, None)? else {
                break false;
            };
            step(line, remaining_steps)?;
            match event.code {
                KeyCode::Esc => break false,
                KeyCode::Enter | KeyCode::Down | KeyCode::Tab | KeyCode::Up | KeyCode::BackTab
                    if !fields[index].valid() => {}
                KeyCode::Enter if index + 1 == fields.len() => break true,
                KeyCode::Enter | KeyCode::Down | KeyCode::Tab => {
                    fields[index].render(&mut self.buffer, false);
                    index = (index + 1).min(fields.len() - 1);
                }
                KeyCode::Up | KeyCode::BackTab => {
                    fields[index].render(&mut self.buffer, false);
                    index = index.saturating_sub(1);
                }
                KeyCode::Insert => self.insert = !self.insert,
                _ => fields[index].edit(event, self.insert, self.buffer.code_page()),
            }
        };
        if commit {
            for field in &fields {
                field.commit();
            }
        }
        for field in &mut fields {
            field.reset(line)?;
            field.render(&mut self.buffer, false);
        }
        fields[index].place_cursor(&mut self.buffer);
        Ok(())
    }
}

pub(super) fn custom_box(line: usize, bytes: &[u8]) -> Result<(BoxStyle, Option<u8>), Error> {
    if !(1..=9).contains(&bytes.len()) {
        return Err(Error::new(
            line,
            "BOX frame requires one to nine character bytes",
        ));
    }
    let width = bytes.len().min(8);
    let mut border = [bytes[width - 1]; 8];
    border[..width].copy_from_slice(&bytes[..width]);
    Ok((BoxStyle::Custom(border), bytes.get(8).copied()))
}

fn key_number(event: KeyEvent, buffer: &ScreenBuffer) -> i64 {
    match event.code {
        KeyCode::Enter => 13,
        KeyCode::Esc => 27,
        KeyCode::Up => 5,
        KeyCode::Down => 24,
        KeyCode::Left => 19,
        KeyCode::Right => 4,
        KeyCode::Home => 1,
        KeyCode::End => 6,
        KeyCode::PageUp => 18,
        KeyCode::PageDown => 3,
        KeyCode::Insert => 22,
        KeyCode::Delete => 7,
        KeyCode::Tab => 9,
        KeyCode::BackTab => 271,
        KeyCode::Backspace => 8,
        KeyCode::F(1) => 28,
        KeyCode::F(number @ 2..=10) => 1 - i64::from(number),
        KeyCode::Char(_) if event.modifiers.alt => 0,
        KeyCode::Char(ch) if event.modifiers.ctrl && ch.is_ascii_alphabetic() => {
            i64::from(ch.to_ascii_uppercase() as u8 - b'A' + 1)
        }
        KeyCode::Char(ch) if !event.modifiers.ctrl && !ch.is_control() => {
            encode_char(buffer.code_page(), ch).map_or(0, i64::from)
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_dos_color_letters_and_modifiers() {
        for (spec, expected) in [
            (&b"N/B"[..], 0x10),
            (b"G/BG", 0x32),
            (b"rb+/gr", 0x6d),
            (b"W/R+", 0xc7),
            (b"W+*/B", 0x9f),
        ] {
            assert_eq!(Colors::pair(spec), Some(Attr::from_dos_byte(expected)));
        }
        assert_eq!(Colors::pair(b"ZZ/B"), None);
        assert_eq!(Colors::pair(b"W/N/W"), None);
    }

    #[test]
    fn retains_color_pairs_omitted_by_later_specs() {
        let mut backend = heritage_dos_console::HeadlessBackend::new();
        let mut console = Console::new(&mut backend);
        console.set_color(1, Some(b"R/B,G/N,,,BG/GR")).unwrap();
        assert_eq!(
            console.set_color(2, Some(b", W+/B")).unwrap(),
            Value::Text(Rc::from(&b"R/B,G/N,,,BG/GR"[..])),
        );
        assert_eq!(
            console.set_color(3, None).unwrap(),
            Value::Text(Rc::from(&b"R/B, W+/B,,,BG/GR"[..])),
        );
        assert_eq!(console.colors.standard, Attr::from_dos_byte(0x14));
        assert_eq!(console.colors.enhanced, Attr::from_dos_byte(0x1f));
        assert_eq!(console.colors.unselected, Some(Attr::from_dos_byte(0x63)));
    }

    #[test]
    fn oversized_scroll_clears_only_the_region_and_preserves_the_cursor() {
        let mut backend = heritage_dos_console::HeadlessBackend::new();
        let mut console = Console::new(&mut backend);
        let rect = Rectangle {
            start: Position { row: 0, col: 0 },
            end: Position { row: 1, col: 1 },
        };
        let original = Attr::from_dos_byte(0x1f);
        console.buffer.clear(original);
        console.buffer.set_cursor(1, 1);
        console.buffer.set_cursor_visible(false);
        console.scroll(rect, i64::MIN, i64::MAX);
        let cleared = console.buffer.cell(1, 1).unwrap();
        assert_eq!((cleared.ch, cleared.attr), (b' ', console.colors.standard));
        assert_eq!(console.buffer.cell(0, 2).unwrap().attr, original);
        assert_eq!(console.buffer.cursor(), (1, 1, false));
    }
}
