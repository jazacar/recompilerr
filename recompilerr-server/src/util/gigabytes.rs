/// A size for messages.
pub fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

/// Rounded up, so that a small amount that is missing does not look like nothing.
pub fn gigabytes_rounded_up(bytes: u64) -> String {
    format!("{:.1} GB", (bytes as f64 / 1e8).ceil() / 10.0)
}
