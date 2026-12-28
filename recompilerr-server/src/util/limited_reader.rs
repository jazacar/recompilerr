use std::cell::Cell;
use std::io::{self, Read, Seek, SeekFrom};
use std::rc::Rc;

/// How many more bytes a `LimitedReader` can read. It can change while something else owns the reader.
pub type ReadBudget = Rc<Cell<u64>>;

/// A reader that fails after some bytes, also if they are of different parts of the file. A
/// compressed file can need many bytes to give a few, so a limit of its content is not enough.
pub struct LimitedReader<R> {
    reader: R,
    budget: ReadBudget,
}

impl<R> LimitedReader<R> {
    pub fn new(reader: R, budget: ReadBudget) -> Self {
        Self { reader, budget }
    }
}

impl<R: Read> Read for LimitedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.budget.get();
        if left == 0 && !buf.is_empty() {
            return Err(io::Error::other("too many bytes were read"));
        }
        let max = usize::try_from(left).map_or(buf.len(), |left| left.min(buf.len()));
        let len = self.reader.read(&mut buf[..max])?;
        self.budget.set(left.saturating_sub(len as u64));
        Ok(len)
    }
}

impl<R: Seek> Seek for LimitedReader<R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.reader.seek(to)
    }
}
