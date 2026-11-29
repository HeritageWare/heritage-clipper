use std::collections::HashSet;

use heritage_dos_console::{COLS, KeyCode, ROWS};

use super::console::{Console, Position, Rectangle};
use super::{DateSettings, Locals, display, step};
use crate::dialect::Entry;
use crate::{Error, MAX_SOURCE_BYTES};

const STACK_ROWS: usize = 5;
const LOCAL_ROWS: usize = 14;
const SCREEN: Rectangle = Rectangle {
    start: Position { row: 0, col: 0 },
    end: Position {
        row: ROWS - 1,
        col: COLS - 1,
    },
};

struct Frame {
    name: String,
    line: usize,
    locals: Locals,
    paused: bool,
}

pub(super) struct Debugger {
    frames: Vec<Frame>,
    breakpoints: HashSet<usize>,
    stepping: bool,
    pub quit: bool,
}

impl Debugger {
    pub fn new(entry: &Entry) -> Self {
        let name = match entry {
            Entry::Inline(_) => "<program>",
            Entry::Main => "MAIN",
        };
        Self {
            frames: vec![Frame {
                name: name.into(),
                line: 0,
                locals: Locals::new(),
                paused: false,
            }],
            breakpoints: HashSet::new(),
            stepping: true,
            quit: false,
        }
    }

    pub fn enter(&mut self, name: &str, line: usize, locals: &Locals) {
        let caller = self.frames.last_mut().unwrap();
        caller.line = line;
        caller.locals = locals.clone();
        self.frames.push(Frame {
            name: name.into(),
            line: 0,
            locals: Locals::new(),
            paused: false,
        });
    }

    pub fn leave(&mut self) {
        self.frames.pop();
        self.frames.last_mut().unwrap().locals.clear();
    }

    pub fn before_statement(&mut self, line: usize) -> bool {
        self.frames.last_mut().unwrap().paused = false;
        self.stepping || self.breakpoints.contains(&line)
    }

    pub fn stops_at_altd(&self) -> bool {
        !self.frames.last().unwrap().paused
    }

    pub fn pause(
        &mut self,
        console: &mut Console<'_>,
        line: usize,
        locals: &Locals,
        dates: DateSettings,
        remaining_steps: &mut usize,
    ) -> Result<(), Error> {
        let active = self.frames.last_mut().unwrap();
        active.line = line;
        active.paused = true;
        let program_screen = console.buffer.clone();
        let mut view = Inspector::default();
        loop {
            self.render(console, locals, dates, &view);
            let Some(key) = console.key(line, None)? else {
                return self.stop(line);
            };
            step(line, remaining_steps)?;
            if let Some(input) = &mut view.breakpoint {
                match key.code {
                    KeyCode::Char(digit @ '0'..='9') if input.len() < 6 => input.push(digit),
                    KeyCode::Backspace => {
                        input.pop();
                    }
                    KeyCode::Esc => view.breakpoint = None,
                    KeyCode::Enter => {
                        let number = input
                            .parse()
                            .ok()
                            .filter(|line| (1..=MAX_SOURCE_BYTES).contains(line));
                        view.status = match number {
                            Some(line) if self.breakpoints.remove(&line) => {
                                format!("Breakpoint removed at line {line}")
                            }
                            Some(line) => {
                                self.breakpoints.insert(line);
                                format!("Breakpoint set at line {line}")
                            }
                            None => "Enter a positive source line number".into(),
                        };
                        view.breakpoint = None;
                    }
                    _ => {}
                }
                continue;
            }
            match key.code {
                KeyCode::Char('s' | 'S' | 'g' | 'G') | KeyCode::F(5 | 8) => {
                    self.stepping = matches!(key.code, KeyCode::Char('s' | 'S') | KeyCode::F(8));
                    console.buffer = program_screen;
                    console.present(line)?;
                    return Ok(());
                }
                KeyCode::Char('q' | 'Q') | KeyCode::Esc => return self.stop(line),
                KeyCode::Char('b' | 'B') => view.breakpoint = Some(String::new()),
                KeyCode::Up => {
                    view.depth = view.depth.saturating_sub(1);
                    view.first_local = 0;
                }
                KeyCode::Down => {
                    view.depth = (view.depth + 1).min(self.frames.len() - 1);
                    view.first_local = 0;
                }
                KeyCode::PageUp => view.first_local = view.first_local.saturating_sub(LOCAL_ROWS),
                KeyCode::PageDown => {
                    let count = self.frame_locals(view.depth, locals).len();
                    view.first_local =
                        (view.first_local + LOCAL_ROWS).min(count.saturating_sub(LOCAL_ROWS));
                }
                _ => {}
            }
        }
    }

    fn stop(&mut self, line: usize) -> Result<(), Error> {
        self.quit = true;
        Err(Error::new(line, "debugger session ended"))
    }

    fn frame_locals<'a>(&'a self, depth: usize, active: &'a Locals) -> &'a Locals {
        if depth == 0 {
            active
        } else {
            &self.frames[self.frames.len() - 1 - depth].locals
        }
    }

    fn render(
        &self,
        console: &mut Console<'_>,
        active: &Locals,
        dates: DateSettings,
        view: &Inspector,
    ) {
        let frame = self.frames.last().unwrap();
        let line = frame.line;
        let breakpoint = if self.breakpoints.contains(&line) {
            " [breakpoint]"
        } else {
            ""
        };
        let title = format!("Clipper Debugger  {}  Line {line}{breakpoint}", frame.name);
        console.clear();
        console.control_row(&SCREEN, 0, title.as_bytes(), true);
        console.control_row(
            &SCREEN,
            1,
            b"S/F8 Step   G/F5 Resume   B <line> Breakpoint   Q Quit",
            false,
        );
        console.control_row(
            &SCREEN,
            2,
            b"Up/Down Select frame   PgUp/PgDn Scroll locals",
            false,
        );
        console.control_row(&SCREEN, 3, b"Stack", true);
        let first_frame = (view.depth + 1).saturating_sub(STACK_ROWS);
        for (row, frame) in self
            .frames
            .iter()
            .rev()
            .skip(first_frame)
            .take(STACK_ROWS)
            .enumerate()
        {
            let label = format!("{}  Line {}", frame.name, frame.line);
            console.control_row(
                &SCREEN,
                row + 4,
                label.as_bytes(),
                first_frame + row == view.depth,
            );
        }
        console.control_row(&SCREEN, 9, b"Locals", true);
        let mut locals: Vec<_> = self.frame_locals(view.depth, active).iter().collect();
        locals.sort_unstable_by_key(|(name, _)| name.as_str());
        for (row, (name, slot)) in locals
            .into_iter()
            .skip(view.first_local)
            .take(LOCAL_ROWS)
            .enumerate()
        {
            let mut label = format!("{name} = ").into_bytes();
            label.truncate(COLS);
            label.extend(
                display(&slot.borrow(), dates)
                    .iter()
                    .copied()
                    .take(COLS - label.len())
                    .map(|byte| if byte.is_ascii_control() { b' ' } else { byte }),
            );
            console.control_row(&SCREEN, row + 10, &label, false);
        }
        if let Some(input) = &view.breakpoint {
            let prompt = format!("Breakpoint line: {input}");
            console.control_row(&SCREEN, ROWS - 1, prompt.as_bytes(), false);
            console.buffer.set_cursor(ROWS - 1, prompt.len());
        } else {
            console.control_row(&SCREEN, ROWS - 1, view.status.as_bytes(), false);
        }
        console.buffer.set_cursor_visible(view.breakpoint.is_some());
    }
}

#[derive(Default)]
struct Inspector {
    depth: usize,
    first_local: usize,
    breakpoint: Option<String>,
    status: String,
}
