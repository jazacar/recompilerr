/// What a build gets of a line of a `.keys` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyLine {
    Keep,
    /// The key is good, but what follows it stops some tools. It has the bytes before that.
    CutAt(usize),
    /// No tool can use it. It has the name of the key, never its value.
    LeaveOut(String),
}
