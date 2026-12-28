use std::iter::Peekable;
use std::str::Chars;

/// The output of a command as plain text, for logs and error messages.
pub fn command_text(output: &[u8]) -> String {
    strip_ansi_codes(&String::from_utf8_lossy(output)).trim().to_string()
}

/// Removes the colors and the other control codes of a terminal. Keeps tabs and line breaks.
pub fn strip_ansi_codes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            skip_sequence(&mut chars);
        } else if !c.is_control() || matches!(c, '\t' | '\n') {
            out.push(c);
        }
    }
    out
}

/// Skips the rest of a sequence, after its `ESC`.
fn skip_sequence(chars: &mut Peekable<Chars>) {
    match chars.peek() {
        Some('[') => {
            chars.next();
            chars.find(|c| ('@'..='~').contains(c));
        }
        // A text, such as a title or a link, that ends with BEL or `ESC \`
        Some(']' | 'P' | 'X' | '^' | '_') => {
            while let Some(c) = chars.next() {
                if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                    break;
                }
            }
        }
        _ => {
            while chars.next_if(|c| (' '..='/').contains(c)).is_some() {}
            chars.next_if(|c| ('0'..='~').contains(c));
        }
    }
}
