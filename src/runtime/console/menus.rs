use heritage_dos_console::{Attr, BoxStyle, COLS, KeyCode, KeyEvent, ROWS, ScreenBuffer};

use super::super::picture::change_case;
use super::super::step;
use super::{Colors, Console, Position, color_pairs, key_number};
use crate::Error;

const MAX_PROMPTS: usize = 4096;

#[derive(Default)]
pub(super) struct Menus {
    prompts: Vec<Prompt>,
    message_row: Option<usize>,
    center: bool,
    wrap: bool,
}

struct Prompt {
    position: Position,
    label: Vec<u8>,
    message: Vec<u8>,
}

impl Console<'_> {
    pub fn add_prompt(
        &mut self,
        line: usize,
        position: Position,
        label: &[u8],
        message: Option<&[u8]>,
    ) -> Result<(), Error> {
        if self.menus.prompts.len() == MAX_PROMPTS {
            return Err(Error::new(line, "PROMPT limit exceeded"));
        }
        let visible = COLS.saturating_sub(position.col).min(label.len());
        let message = message.unwrap_or_default();
        self.say(line, position, label, None)?;
        self.menus.prompts.push(Prompt {
            position,
            label: label[..visible].to_vec(),
            message: message[..message.len().min(COLS)].to_vec(),
        });
        Ok(())
    }

    pub fn set_message(&mut self, line: usize, row: i64, center: bool) -> Result<(), Error> {
        if !(0..ROWS as i64).contains(&row) {
            return Err(Error::new(line, "SET MESSAGE row out of range"));
        }
        self.menus.message_row = (row != 0).then_some(row as usize);
        self.menus.center = center;
        Ok(())
    }

    pub fn set_wrap(&mut self, wrap: bool) {
        self.menus.wrap = wrap;
    }

    pub fn menu(
        &mut self,
        line: usize,
        initial: i64,
        remaining_steps: &mut usize,
    ) -> Result<i64, Error> {
        let prompts = std::mem::take(&mut self.menus.prompts);
        if prompts.is_empty() {
            return Ok(0);
        }
        let (row, col, cursor) = self.buffer.cursor();
        self.buffer.set_cursor_visible(false);
        let result = self.choose_prompt(line, &prompts, initial, remaining_steps);
        self.buffer.set_cursor(row.into(), col.into());
        self.buffer.set_cursor_visible(cursor);
        result
    }

    fn choose_prompt(
        &mut self,
        line: usize,
        prompts: &[Prompt],
        initial: i64,
        remaining_steps: &mut usize,
    ) -> Result<i64, Error> {
        let mut selected = initial.clamp(1, prompts.len() as i64) as usize - 1;
        let mut message = (0, 0);
        loop {
            let prompt = &prompts[selected];
            self.show_prompt(prompt, &mut message);
            let Some(event) = self.key(line, None)? else {
                return Ok(0);
            };
            step(line, remaining_steps)?;
            let next = match event.code {
                KeyCode::Esc => return Ok(0),
                KeyCode::Enter | KeyCode::PageUp | KeyCode::PageDown => {
                    return Ok(selected as i64 + 1);
                }
                KeyCode::Right | KeyCode::Down => {
                    next_choice(selected, prompts.len(), self.menus.wrap)
                }
                KeyCode::Left | KeyCode::Up => {
                    previous_choice(selected, prompts.len(), self.menus.wrap)
                }
                KeyCode::Home => 0,
                KeyCode::End => prompts.len() - 1,
                _ => {
                    let labels = prompts.iter().map(|prompt| prompt.label.as_slice());
                    if let Some(hotkey) = shortcut(event, &self.buffer, labels) {
                        if hotkey != selected {
                            prompt.paint(&mut self.buffer, self.colors.standard);
                            self.show_prompt(&prompts[hotkey], &mut message);
                        }
                        return Ok(hotkey as i64 + 1);
                    }
                    selected
                }
            };
            if next != selected {
                prompt.paint(&mut self.buffer, self.colors.standard);
                selected = next;
            }
        }
    }

    fn show_prompt(&mut self, prompt: &Prompt, previous_message: &mut (usize, usize)) {
        if let Some(row) = self.menus.message_row {
            let (col, len) = *previous_message;
            for col in col..col + len {
                self.buffer.set_cell(row, col, b' ', self.colors.standard);
            }
            let len = prompt.message.len();
            let col = if self.menus.center {
                (COLS - len) / 2
            } else {
                0
            };
            self.buffer
                .write_bytes(row, col, &prompt.message, self.colors.standard);
            *previous_message = (col, len);
        }
        prompt.paint(&mut self.buffer, self.colors.enhanced);
    }

    pub fn alert(
        &mut self,
        line: usize,
        message: &[u8],
        options: &[&[u8]],
        color: Option<&[u8]>,
        remaining_steps: &mut usize,
    ) -> Result<i64, Error> {
        let colors = match color
            .and_then(|spec| color_pairs(spec).next())
            .map(<[u8]>::trim_ascii)
        {
            Some(pair) if !pair.is_empty() => {
                let normal = Colors::pair(pair)
                    .ok_or_else(|| Error::new(line, "invalid Clipper color pair"))?;
                let byte = normal.to_dos_byte();
                (
                    normal,
                    Attr::from_dos_byte(((byte & 0x70) >> 4) | ((byte & 7) << 4)),
                )
            }
            _ => (Attr::from_dos_byte(0x4f), Attr::from_dos_byte(0x1f)),
        };
        let dialog = Alert::new(message, options, colors);
        let saved = self.buffer.clone();
        self.buffer.set_cursor_visible(false);
        dialog.draw(&mut self.buffer);
        let result = self.choose_alert(line, &dialog, remaining_steps);
        self.buffer = saved;
        result
    }

    fn choose_alert(
        &mut self,
        line: usize,
        dialog: &Alert<'_>,
        remaining_steps: &mut usize,
    ) -> Result<i64, Error> {
        let mut selected = 0;
        let count = dialog.options.len();
        loop {
            dialog.draw_buttons(&mut self.buffer, selected);
            let Some(event) = self.key(line, None)? else {
                return Ok(0);
            };
            step(line, remaining_steps)?;
            selected = match event.code {
                KeyCode::Esc => return Ok(0),
                KeyCode::Enter | KeyCode::Char(' ') => return Ok(selected as i64 + 1),
                KeyCode::Right | KeyCode::Tab => next_choice(selected, count, true),
                KeyCode::Left | KeyCode::BackTab => previous_choice(selected, count, true),
                _ => {
                    if let Some(index) =
                        shortcut(event, &self.buffer, dialog.options.iter().copied())
                    {
                        return Ok(index as i64 + 1);
                    }
                    selected
                }
            };
        }
    }
}

impl Prompt {
    fn paint(&self, buffer: &mut ScreenBuffer, attr: Attr) {
        buffer.write_bytes(self.position.row, self.position.col, &self.label, attr);
    }
}

struct Alert<'a> {
    lines: Vec<&'a [u8]>,
    options: Vec<&'a [u8]>,
    top: usize,
    left: usize,
    width: usize,
    button_width: usize,
    colors: (Attr, Attr),
}

impl<'a> Alert<'a> {
    fn new(message: &'a [u8], options: &[&'a [u8]], colors: (Attr, Attr)) -> Self {
        let lines: Vec<_> = message
            .split(|&byte| byte == b';' || byte == b'\n')
            .take(ROWS - 4)
            .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
            .map(|line| &line[..line.len().min(COLS - 4)])
            .collect();
        let count = options.len();
        let mut options = options.to_vec();
        let button_padding = 3 * count - 1;
        let max_labels = COLS - 4 - button_padding;
        if options.iter().map(|label| label.len()).sum::<usize>() > max_labels {
            let mut remaining = max_labels;
            for (index, label) in options.iter_mut().enumerate() {
                let keep = label.len().min(remaining / (count - index));
                *label = &label[..keep];
                remaining -= keep;
            }
        }
        let button_width = button_padding + options.iter().map(|label| label.len()).sum::<usize>();
        let width = lines
            .iter()
            .map(|line| line.len())
            .max()
            .unwrap_or(0)
            .max(button_width)
            + 4;
        Self {
            top: (ROWS - lines.len() - 4) / 2,
            left: (COLS - width) / 2,
            width,
            button_width,
            lines,
            options,
            colors,
        }
    }

    fn draw(&self, buffer: &mut ScreenBuffer) {
        let (normal, _) = self.colors;
        let bottom = self.top + self.lines.len() + 3;
        let right = self.left + self.width - 1;
        for row in self.top + 1..bottom {
            for col in self.left + 1..right {
                buffer.set_cell(row, col, b' ', normal);
            }
        }
        buffer.draw_box(self.top, self.left, bottom, right, BoxStyle::Double, normal);
        for (index, line) in self.lines.iter().enumerate() {
            let col = self.left + (self.width - line.len()) / 2;
            buffer.write_bytes(self.top + 1 + index, col, line, normal);
        }
    }

    fn draw_buttons(&self, buffer: &mut ScreenBuffer, selected: usize) {
        let row = self.top + self.lines.len() + 2;
        let mut col = self.left + (self.width - self.button_width) / 2;
        let (normal, enhanced) = self.colors;
        for (index, label) in self.options.iter().enumerate() {
            let attr = if index == selected { enhanced } else { normal };
            buffer.set_cell(row, col, b' ', attr);
            buffer.write_bytes(row, col + 1, label, attr);
            buffer.set_cell(row, col + 1 + label.len(), b' ', attr);
            col += label.len() + 3;
        }
    }
}

fn next_choice(selected: usize, count: usize, wrap: bool) -> usize {
    if selected + 1 == count {
        if wrap { 0 } else { selected }
    } else {
        selected + 1
    }
}

fn previous_choice(selected: usize, count: usize, wrap: bool) -> usize {
    if selected == 0 && wrap {
        count - 1
    } else {
        selected.saturating_sub(1)
    }
}

fn shortcut<'a>(
    event: KeyEvent,
    buffer: &ScreenBuffer,
    mut labels: impl Iterator<Item = &'a [u8]>,
) -> Option<usize> {
    if !matches!(event.code, KeyCode::Char(_)) || event.modifiers.ctrl || event.modifiers.alt {
        return None;
    }
    let key = key_number(event, buffer);
    if key == 0 {
        return None;
    }
    let key = change_case(key as u8, true);
    labels.position(|label| {
        label
            .trim_ascii_start()
            .first()
            .is_some_and(|&byte| change_case(byte, true) == key)
    })
}
