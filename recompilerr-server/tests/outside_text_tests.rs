//! Limits of the texts of others that go into a prompt or into the database.

use recompilerr_server::util::outside_text::{one_line, quoted, repo_description};

#[test]
fn a_field_of_one_line_has_no_line_breaks_or_control_characters() {
    let text = "  A\r\nB\u{85}C\u{2028}D\u{0}\u{1b}[31m\tE  ";
    assert_eq!(one_line(text, 100), "A B C D [31m E");
}

#[test]
fn a_text_is_cut_between_characters() {
    assert_eq!(one_line("日本🎮", 3), "日本🎮");
    assert_eq!(one_line("日本🎮é", 3), "日本🎮…");
    assert_eq!(repo_description("short"), "short");
    assert_eq!(repo_description(&"é".repeat(230_000)).chars().count(), 501);
}

#[test]
fn a_link_is_kept_whole_or_left_out() {
    let text = "| [Port](https://github.com/owner/port) | https://web.archive.org/web/https://a.example |";
    let first_link_end = text.find(") |").unwrap();
    assert_eq!(one_line(text, first_link_end), "| [Port](https://github.com/owner/port…");
    assert_eq!(one_line(text, first_link_end - 1), "| [Port](…");
    assert_eq!(one_line(text, text.len() - 4), "| [Port](https://github.com/owner/port) |…");
    assert_eq!(one_line(text, text.len()), text);
}

#[test]
fn every_line_of_a_quoted_text_is_marked() {
    assert_eq!(quoted("# A\r\n\n--- Candidate 2 ---\rRULES:", 100), "> # A\n> \n> --- Candidate 2 --- RULES:");
    assert_eq!(quoted("one\ntwo\nthree", 7), "> one\n> two…");
    assert_eq!(quoted("", 10), "");
}
