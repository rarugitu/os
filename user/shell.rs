//! shell.rs — Heniek's interactive shell: read a line, split it, run it
//!
//! The shell is the only program Heniek runs. Its whole life is one loop:
//!
//! ```text
//! print "> "  ->  read a line  ->  split it into words  ->  run the command
//! ```
//!
//! Reading a line is more work than it sounds, because nobody else does it for
//! us: there's no terminal driver. Every key arrives as a raw byte, and the
//! shell itself must echo it back so you can see what you type, erase
//! characters on Backspace, and ignore keys it doesn't understand. That's the
//! "line editor" (PRD 0002, SH-1 .. SH-7).
//!
//! The shell runs as an unprivileged user program at EL0 (since M3) and talks
//! to the kernel only through the system calls in user/syscalls.rs.
//!
//! Read next: user/commands.rs, the commands themselves.

use crate::commands::{self, Command};
use crate::syscalls;

const LINE_SIZE: usize = 128; // bytes in the line buffer (SH-4): at most 127 characters
const MAX_ARGUMENTS: usize = 8; // words per command line (SH-10)

// Special keys, as the raw bytes a terminal sends.
const KEY_CTRL_C: u8 = 0x03; // "interrupt": discard the line (SH-5)
const KEY_BACKSPACE: u8 = 0x08;
const KEY_LINE_FEED: u8 = b'\n';
const KEY_RETURN: u8 = b'\r';
const KEY_CTRL_U: u8 = 0x15; // "kill line": clear what's been typed (SH-6)
const KEY_ESCAPE: u8 = 0x1b; // starts escape sequences such as the arrow keys
const KEY_DELETE: u8 = 0x7f; // what most terminals send for Backspace
const KEY_BELL: u8 = 0x07; // makes the terminal beep

// ---------------------------------------------------------------------- //
// Small output helpers                                                   //
// ---------------------------------------------------------------------- //

fn put_char(byte: u8) {
    syscalls::write(&[byte]);
}

fn put_string(text: &str) {
    syscalls::write(text.as_bytes());
}

/// Erase the character left of the cursor: step back, overwrite with a space, step back.
fn erase_one_char() {
    put_string("\x08 \x08");
}

// ---------------------------------------------------------------------- //
// The line editor                                                        //
// ---------------------------------------------------------------------- //

fn read_key() -> u8 {
    let mut key = [0u8];
    syscalls::read(&mut key);
    key[0]
}

/// Arrow keys and other special keys arrive as "escape sequences": ESC, '[',
/// then a few bytes ending in a letter (for example ESC [ A is "up arrow"). We
/// don't support them, so we read and drop the whole sequence (SH-7).
fn skip_escape_sequence() {
    if read_key() != b'[' {
        return; // a lone ESC (or ESC + one key): already consumed
    }
    while !(0x40..=0x7e).contains(&read_key()) {} // the final byte is in '@'..'~'
}

/// The line being typed, and what the editor remembers between lines.
struct LineEditor {
    line: [u8; LINE_SIZE],
    length: usize,
    /// A terminal may end a line with "\r\n". The '\r' already finished the
    /// line, so we remember it and ignore a '\n' that comes right after (SH-2).
    last_was_return: bool,
}

impl LineEditor {
    /// Read one line (at most LINE_SIZE - 1 characters), echoing as we go.
    /// Returns None if the line was cancelled with Ctrl-C.
    fn read_line(&mut self) -> Option<&str> {
        self.length = 0;
        loop {
            let key = read_key();
            let previous_was_return = self.last_was_return;
            self.last_was_return = key == KEY_RETURN;
            match key {
                KEY_LINE_FEED if previous_was_return => {} // the second half of "\r\n"
                KEY_RETURN | KEY_LINE_FEED => {
                    put_char(b'\n');
                    // Only printable ASCII gets into the line, so it is valid text.
                    return core::str::from_utf8(&self.line[..self.length]).ok();
                }
                KEY_BACKSPACE | KEY_DELETE => {
                    if self.length > 0 {
                        // nothing to erase on an empty line (SH-3)
                        self.length -= 1;
                        erase_one_char();
                    }
                }
                KEY_CTRL_C => {
                    put_string("^C\n");
                    return None;
                }
                KEY_CTRL_U => {
                    while self.length > 0 {
                        self.length -= 1;
                        erase_one_char();
                    }
                }
                KEY_ESCAPE => skip_escape_sequence(),
                b' '..=b'~' => {
                    // a printable character
                    if self.length < LINE_SIZE - 1 {
                        self.line[self.length] = key;
                        self.length += 1;
                        put_char(key); // echo it, so you can see what you typed
                    } else {
                        put_char(KEY_BELL); // line full: ring the terminal bell (SH-4)
                    }
                }
                _ => {} // any other control character is ignored (SH-7)
            }
        }
    }
}

// ---------------------------------------------------------------------- //
// Parsing                                                                //
// ---------------------------------------------------------------------- //

/// Split `line` into words separated by spaces or tabs. The words are slices
/// of the line itself: nothing is copied. Returns how many there are, or None
/// if there are too many.
fn split_into_words<'a>(line: &'a str, words: &mut [&'a str; MAX_ARGUMENTS]) -> Option<usize> {
    let mut count = 0;
    for word in line.split([' ', '\t']).filter(|word| !word.is_empty()) {
        if count == MAX_ARGUMENTS {
            return None;
        }
        words[count] = word;
        count += 1;
    }
    Some(count)
}

/// Parse "123" or "0x7b". None if it isn't a valid number (SH-15).
pub fn parse_number(text: &str) -> Option<u64> {
    let (digits, base) = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => (hex, 16),
        None => (text, 10),
    };
    if digits.is_empty() {
        return None; // "" or just "0x"
    }
    let mut result: u64 = 0;
    for character in digits.chars() {
        let digit = character.to_digit(base)? as u64; // not a digit in this base
        // checked_*: None instead of wrapping around if it's too big for 64 bits.
        result = result.checked_mul(base as u64)?.checked_add(digit)?;
    }
    Some(result)
}

// ---------------------------------------------------------------------- //
// Running commands                                                       //
// ---------------------------------------------------------------------- //

/// Find a command by name.
pub fn find_command(name: &str) -> Option<&'static Command> {
    commands::all().find(|command| command.name == name)
}

/// Print "usage: ..." for a command used with the wrong arguments (SH-14). Returns 1.
pub fn print_usage(name: &str) -> i32 {
    if let Some(command) = find_command(name) {
        println!("usage: {}", command.usage);
    }
    1
}

fn run_line(line: &str) {
    let mut words = [""; MAX_ARGUMENTS];
    let Some(count) = split_into_words(line, &mut words) else {
        println!("too many arguments (at most {} words)", MAX_ARGUMENTS);
        return;
    };
    if count == 0 {
        return; // an empty line: just show the prompt again (SH-12)
    }
    match find_command(words[0]) {
        Some(command) => {
            (command.run)(&words[..count]);
        }
        None => println!("unknown command: {}", words[0]), // SH-13
    }
}

/// The shell's main loop: read a line, run it, repeat.
pub fn main() -> ! {
    let mut editor = LineEditor { line: [0; LINE_SIZE], length: 0, last_was_return: false };
    put_string("Type 'help' for commands.\n");
    loop {
        put_string("> "); // the prompt (SH-1)
        if let Some(line) = editor.read_line() {
            run_line(line);
        }
    }
}
