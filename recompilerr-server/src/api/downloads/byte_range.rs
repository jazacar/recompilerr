use std::ops::Range;

use axum::http::header::{HeaderName, IF_MATCH, IF_RANGE, RANGE};
use axum::http::HeaderMap;

/// What a request asks for of a file that can be sent in parts.
#[derive(Debug, PartialEq, Eq)]
pub enum RequestedBytes {
    Whole,
    Part(Range<u64>),
    /// The part is outside of the file: 416
    Outside,
    /// The client only wants the content that it already knows, and the file has another one: 412
    Changed,
}

/// `can_join` says whether the client can have the first part of this same content if it does not say
/// which one it has, as `curl -C -` does. Without it, such a request gets the whole file.
pub fn requested_bytes(headers: &HeaderMap, etag: &str, size: u64, can_join: bool) -> RequestedBytes {
    // Firefox goes on with this header, and Chromium with If-Range
    if headers.contains_key(IF_MATCH) && !matches_any(headers, etag) {
        return RequestedBytes::Changed;
    }
    let is_same = match headers.get(IF_RANGE) {
        // A date never matches, because the answers have none
        Some(validator) => validator.as_bytes() == etag.as_bytes(),
        None => can_join || (headers.contains_key(IF_MATCH) && !has_any_mark(headers)),
    };
    if !is_same {
        return RequestedBytes::Whole;
    }
    only_value(headers, RANGE).map_or(RequestedBytes::Whole, |range| parse_range(range, size))
}

/// `*` is for any content, so it does not say which one the client has.
fn has_any_mark(headers: &HeaderMap) -> bool {
    headers.get_all(IF_MATCH).iter().any(|value| value.as_bytes().trim_ascii() == b"*")
}

fn matches_any(headers: &HeaderMap, etag: &str) -> bool {
    let values = headers.get_all(IF_MATCH).iter().filter_map(|value| value.to_str().ok());
    values.flat_map(|value| value.split(',')).any(|value| ["*", etag].contains(&value.trim()))
}

fn only_value(headers: &HeaderMap, name: HeaderName) -> Option<&str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?;
    values.next().is_none().then(|| value.to_str().ok()).flatten()
}

/// Several ranges, or a header that is not right, are the whole file, as the standard allows.
fn parse_range(header: &str, size: u64) -> RequestedBytes {
    let Some((unit, range)) = header.split_once('=') else { return RequestedBytes::Whole };
    let Some((first, last)) = range.trim().split_once('-') else { return RequestedBytes::Whole };
    if !unit.trim().eq_ignore_ascii_case("bytes") {
        return RequestedBytes::Whole;
    }
    let range = match (first, last) {
        ("", last) => number(last).map(|len| size.saturating_sub(len)..size),
        (first, "") => number(first).map(|first| first..size),
        (first, last) => match (number(first), number(last)) {
            (Some(first), Some(last)) if first <= last => Some(first..size.min(last.saturating_add(1))),
            _ => None,
        },
    };
    match range {
        None => RequestedBytes::Whole,
        Some(range) if range.is_empty() => RequestedBytes::Outside,
        Some(range) => RequestedBytes::Part(range),
    }
}

/// One that is too large for its type is after the end of any file.
fn number(text: &str) -> Option<u64> {
    let is_number = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    is_number.then(|| text.parse().unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ETAG: &str = "\"one\"";

    fn requested(headers: &[(HeaderName, &str)], can_join: bool) -> RequestedBytes {
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            map.append(name, value.parse().unwrap());
        }
        requested_bytes(&map, ETAG, 100, can_join)
    }

    #[test]
    fn test_the_range_of_a_request() {
        use RequestedBytes::{Outside, Part, Whole};
        for (range, expected) in [
            ("bytes=0-9", Part(0..10)),
            ("bytes=99-99", Part(99..100)),
            ("bytes=90-", Part(90..100)),
            ("bytes=90-500", Part(90..100)),
            ("bytes=0-99999999999999999999999", Part(0..100)),
            ("bytes=-10", Part(90..100)),
            ("bytes=-500", Part(0..100)),
            ("Bytes=1-2", Part(1..3)),
            ("bytes=100-", Outside),
            ("bytes=99999999999999999999999-", Outside),
            ("bytes=-0", Outside),
            ("bytes=9-1", Whole),
            ("bytes=0-1,5-6", Whole),
            ("bytes=-", Whole),
            ("bytes=", Whole),
            ("bytes=+1-2", Whole),
            ("bytes=a-b", Whole),
            ("bytes 0-9", Whole),
            ("items=0-9", Whole),
        ] {
            assert_eq!(requested(&[(RANGE, range)], true), expected, "{range}");
        }
        assert_eq!(requested(&[(RANGE, "bytes=0-1"), (RANGE, "bytes=5-6")], true), Whole);
        assert_eq!(requested(&[], true), Whole);
    }

    #[test]
    fn test_a_part_is_only_of_the_content_that_the_client_has() {
        use RequestedBytes::{Changed, Part, Whole};
        let range = (RANGE, "bytes=90-");
        for (condition, expected) in [
            ((IF_RANGE, "\"one\""), Part(90..100)),
            ((IF_RANGE, "\"two\""), Whole),
            ((IF_RANGE, "W/\"one\""), Whole),
            ((IF_RANGE, "Thu, 01 Jan 2026 10:00:00 GMT"), Whole),
            ((IF_MATCH, "\"one\""), Part(90..100)),
            ((IF_MATCH, "\"two\", \"one\""), Part(90..100)),
            ((IF_MATCH, "\"two\""), Changed),
            ((IF_MATCH, "*"), Whole),
            ((IF_MATCH, "W/\"one\""), Changed),
        ] {
            assert_eq!(requested(&[range.clone(), condition.clone()], false), expected, "{condition:?}");
        }
        assert_eq!(requested(&[range], false), Whole);
        assert_eq!(requested(&[(IF_MATCH, "\"two\"")], true), Changed);
    }
}
