//! Limits the texts that other people write, such as the ones of a GitHub repository, before they go
//! into a prompt or into the database. Any of them can be huge: there are descriptions of 230 KB.

/// GitHub accepts 350 characters in its form, but some repositories have a whole page.
const MAX_DESCRIPTION_CHARS: usize = 500;

/// `text` on one line, without control characters and with up to `max_chars` characters.
pub fn one_line(text: &str, max_chars: usize) -> String {
    let visible: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let words: Vec<&str> = visible.split_whitespace().collect();
    cut(&words.join(" "), max_chars)
}

/// The description of a repository, or an empty text.
pub fn repo_description(description: &str) -> String {
    one_line(description, MAX_DESCRIPTION_CHARS)
}

/// The start of a text of several lines, each one after `> `, so that none looks like a line of ours.
pub fn quoted(text: &str, max_chars: usize) -> String {
    let lines: Vec<String> = text.lines().map(|line| one_line(line, max_chars)).collect();
    let start = cut(&lines.join("\n"), max_chars);
    start.lines().map(|line| format!("> {line}")).collect::<Vec<_>>().join("\n")
}

/// Marks the cut with `…`. A link that does not fit whole is left out: a part of it leads elsewhere.
fn cut(text: &str, max_chars: usize) -> String {
    let Some((end, next)) = text.char_indices().nth(max_chars) else {
        return text.to_string();
    };
    let ends_link = |c: char| c.is_whitespace() || "()[]<>\"'`|".contains(c);
    let mut kept = &text[..end];
    if !ends_link(next) {
        let word = kept.rfind(ends_link).unwrap_or(0);
        if let Some(link) = kept[word..].find("https://").or_else(|| kept[word..].find("http://")) {
            kept = &kept[..word + link];
        }
    }
    format!("{}…", kept.trim_end())
}
