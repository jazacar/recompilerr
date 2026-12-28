/// How sure a console adapter is that a dump is for its console.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DumpMatch {
    /// Nothing tells that it is, or it can just as well be for another console.
    None,
    /// It could be. Only enough for a warning: never reject a dump or choose its console for it.
    Hint,
    /// The title ID is only used by this console.
    Strong,
}
