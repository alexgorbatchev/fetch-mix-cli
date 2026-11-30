use crate::Result;
use cli_command_kit::Mode;
use std::{io::Write, sync::Mutex};

type Stream = Mutex<Box<dyn Write + Send>>;

/// Text output: results and status on one stream, diagnostics on the other.
pub struct Ui {
    pub mode: Mode,
    output: Stream,
    diagnostics: Stream,
}
impl Ui {
    pub fn new(mode: Mode, output: impl Write + Send + 'static) -> Self {
        Self::with_diagnostics(mode, output, std::io::stderr())
    }
    pub fn with_diagnostics(
        mode: Mode,
        output: impl Write + Send + 'static,
        diagnostics: impl Write + Send + 'static,
    ) -> Self {
        Self {
            mode,
            output: Mutex::new(Box::new(output)),
            diagnostics: Mutex::new(Box::new(diagnostics)),
        }
    }
    pub fn human(&self) -> bool {
        self.mode == Mode::Human
    }
    pub fn line(&self, text: impl AsRef<str>) -> Result<()> {
        self.write(&format!("{}\n", text.as_ref()))
    }
    pub fn write(&self, text: &str) -> Result<()> {
        write(&self.output, text)
    }
    /// Writes a line that is not part of the result.
    pub fn diagnostic(&self, text: impl AsRef<str>) -> Result<()> {
        write(&self.diagnostics, &format!("{}\n", text.as_ref()))
    }
    pub fn status(&self, key: &str, value: impl std::fmt::Display) -> Result<()> {
        self.line(format!("{key}: {value}"))
    }
    /// Draws a full-width rule; agent output has none.
    pub fn separator(&self) -> Result<()> {
        if !self.human() {
            return Ok(());
        }
        let width = match cli_command_kit::terminal_width() {
            0 => 50,
            width => width,
        };
        self.line("=".repeat(width))
    }
    pub fn path(path: &std::path::Path) -> String {
        cli_command_kit::display_path(path)
    }
    pub fn fold_text(text: &str) -> String {
        cli_command_kit::display_message(text)
    }
}
fn write(stream: &Stream, text: &str) -> Result<()> {
    let mut writer = stream
        .lock()
        .map_err(|_| std::io::Error::other("output lock poisoned"))?;
    writer.write_all(Ui::fold_text(text).as_bytes())?;
    writer.flush()?;
    Ok(())
}
/// Passes a child's output through line by line, keeping its streams apart.
pub struct LiveOutput<'a> {
    ui: &'a Ui,
    pending: [Vec<u8>; 2],
}
impl<'a> LiveOutput<'a> {
    pub fn new(ui: &'a Ui) -> Self {
        Self {
            ui,
            pending: Default::default(),
        }
    }
    fn emit(&self, bytes: &[u8], stderr: bool) -> Result<()> {
        let stream = if stderr {
            &self.ui.diagnostics
        } else {
            &self.ui.output
        };
        write(stream, &String::from_utf8_lossy(bytes))
    }
    pub fn feed(&mut self, bytes: &[u8], stderr: bool) -> Result<()> {
        let index = usize::from(stderr);
        self.pending[index].extend_from_slice(bytes);
        while let Some(end) = self.pending[index].iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.pending[index].drain(..=end).collect();
            self.emit(&line, stderr)?;
        }
        Ok(())
    }
    pub fn finish(self) -> Result<()> {
        for (index, pending) in self.pending.iter().enumerate() {
            if !pending.is_empty() {
                self.emit(pending, index == 1)?
            }
        }
        Ok(())
    }
}
pub use cli_command_kit::fold_message as fold_text_home;
