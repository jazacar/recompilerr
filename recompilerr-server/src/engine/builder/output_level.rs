use crate::engine::builder::build_output_reader::START_NOT_CHECKED_MARKER;
use crate::engine::builder::out_of_memory::OUT_OF_MEMORY_MARKER;
use crate::engine::builder::system_data_check::SYSTEM_DATA_MISSING_MARKER;

/// Level of a line printed by a build tool or by the agent. It only looks at the text: most tools
/// write their normal output to stderr. A line is a warning or an error only when it has the form
/// of a diagnostic; words such as `error.c`, `-Werror` or `0 errors` are not enough.
pub fn output_level(line: &str) -> &'static str {
    let line = line.trim_start_matches(|c: char| {
        c.is_whitespace() || matches!(c, '!' | '|' | '│' | '✗' | '✖' | '×' | '⚠')
    });
    known_message(line)
        .or_else(|| leading_level(line))
        .or_else(|| labelled_diagnostic(line))
        .unwrap_or("info")
}

/// Messages without an `error:` label
fn known_message(line: &str) -> Option<&'static str> {
    const ERRORS: [&str; 10] = [
        "CMake Error",
        "FAILED: ",
        "npm ERR!",
        "npm error ",
        "Traceback (most recent call last)",
        "Segmentation fault",
        "INCOMPATIBLE:",
        "BUILD_BLOCKED:",
        "WRONG_DUMP:",
        "ninja: build stopped",
    ];
    const WARNINGS: [&str; 6] = [
        "CMake Warning",
        "CMake Deprecation Warning",
        "npm warn ",
        SYSTEM_DATA_MISSING_MARKER,
        START_NOT_CHECKED_MARKER,
        OUT_OF_MEMORY_MARKER,
    ];

    let is_make_failure = (line.starts_with("make") || line.starts_with("gmake"))
        && line.contains(": *** ");
    let is_panic = line.starts_with("thread '") && line.contains(" panicked at ");
    if ERRORS.iter().any(|m| line.starts_with(m))
        || is_make_failure
        || is_panic
        || line.contains(": undefined reference to ")
        || line.contains(": cannot find -l")
    {
        return Some("error");
    }
    let is_warning = WARNINGS.iter().any(|m| line.starts_with(m)) || line.starts_with("npm WARN ");
    is_warning.then_some("warn")
}

/// Log lines such as `ERROR message`, `[WARN] message` or `2026-01-01T10:00:00Z ERROR message`
fn leading_level(line: &str) -> Option<&'static str> {
    let is_time = |word: &str| {
        word.trim_start_matches('[').starts_with(|c: char| c.is_ascii_digit())
            && word.contains(':')
            || word.len() == 10 && word.split('-').count() == 3
    };
    let mut words = line.split_whitespace().skip_while(|w| is_time(w));
    let level = match words.next()?.trim_matches(|c| matches!(c, '[' | ']' | ':')) {
        "ERROR" | "FATAL" | "CRITICAL" => "error",
        "WARN" | "WARNING" => "warn",
        _ => return None,
    };
    // `ERROR = 1` is source code
    words.next().filter(|next| !next.starts_with(['=', ','])).map(|_| level)
}

/// `error: message`, `file.c:1:2: warning: message`, `error[E0425]: message`,
/// `file.cpp(3): error C2065: message` or `ValueError: message`
fn labelled_diagnostic(line: &str) -> Option<&'static str> {
    let mut start = 0;
    while let Some(offset) = line[start..].find(':') {
        let colon = start + offset;
        let after = &line[colon + 1..];
        // Not the `::` of a path, a counter such as `error: 0` or source such as `error: string;`
        let is_label = after.is_empty() || after.starts_with(char::is_whitespace);
        let (previous, segment) = line[..colon].rsplit_once(": ").unwrap_or(("", &line[..colon]));
        let is_source = after.trim_end().ends_with([';', ',', '{']) && !has_line_and_column(previous);
        let is_counter = after.trim().starts_with(|c: char| c.is_ascii_digit())
            && after.trim().chars().all(|c| c.is_ascii_digit() || c == ',');
        if is_label && !is_source && !is_counter {
            if let Some(level) = label_level(segment.trim()) {
                return Some(level);
            }
        }
        start = colon + 1;
    }
    None
}

/// `file.c:10:5`, as compilers print it. A search in source code only prints the line number.
fn has_line_and_column(place: &str) -> bool {
    let is_number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    place.rsplit(':').take(2).filter(|s| is_number(s)).count() == 2
}

fn label_level(label: &str) -> Option<&'static str> {
    let label = label.strip_prefix("fatal ").unwrap_or(label);
    let (name, code) = match label.split_once(['[', ' ']) {
        Some((name, code)) => (name, code.trim_end_matches(']')),
        None => (label, ""),
    };
    let is_code = !code.contains(char::is_whitespace)
        && (code.is_empty() || label.contains('[') || code.ends_with(|c: char| c.is_ascii_digit()));
    match name.to_ascii_lowercase().as_str() {
        "error" | "fatal" if is_code => return Some("error"),
        "warning" if is_code => return Some("warn"),
        _ => {}
    }
    // Exceptions of Python, Node.js or Java
    let class = label.rsplit('.').next().unwrap_or(label);
    let is_exception_name = class.starts_with(|c: char| c.is_ascii_uppercase())
        && label.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'));
    if !is_exception_name {
        None
    } else if label.ends_with("Error") || label.ends_with("Exception") {
        Some("error")
    } else {
        label.ends_with("Warning").then_some("warn")
    }
}
