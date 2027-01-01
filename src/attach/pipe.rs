//! Named pipes have no write half-close. After admission, frame just the
//! bridge's input so EOF can leave the return channel open for final replies.
//! The handshake and window-to-agent stream stay byte-for-byte unchanged.
use std::io::{self, Read, Write};

const MAX: usize = 64 * 1024;

pub(crate) struct Writer<W>(pub(crate) W);

impl<W: Write> Write for Writer<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let len = bytes.len().min(MAX);
        if len != 0 {
            self.0.write_all(&(len as u32).to_le_bytes())?;
            self.0.write_all(bytes.get(..len).unwrap_or_default())?;
        }
        Ok(len)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

pub(crate) fn finish(mut stream: impl Write) -> io::Result<()> {
    stream.write_all(&0u32.to_le_bytes())
}

pub(super) struct Reader<R> {
    stream: R,
    left: usize,
    done: bool,
}

impl<R> Reader<R> {
    pub(super) fn new(stream: R) -> Self {
        Self {
            stream,
            left: 0,
            done: false,
        }
    }
}

impl<R: Read> Read for Reader<R> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if self.done || bytes.is_empty() {
            return Ok(0);
        }
        if self.left == 0 {
            let mut header = [0; 4];
            self.stream.read_exact(&mut header)?;
            self.left = u32::from_le_bytes(header) as usize;
            if self.left > MAX {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if self.left == 0 {
                self.done = true;
                return Ok(0);
            }
        }
        let limit = bytes.len().min(self.left);
        let read = self
            .stream
            .read(bytes.get_mut(..limit).unwrap_or_default())?;
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= read;
        Ok(read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_survive_short_reads_and_finish_leaves_the_pipe_open() {
        let mut stream = Vec::new();
        let mut writer = Writer(&mut stream);
        let mut data = vec![42; MAX + 13];
        writer.write_all(&data).unwrap();
        assert_eq!(writer.write(&[]).unwrap(), 0);
        writer.write_all(b"\n").unwrap();
        data.push(b'\n');
        finish(&mut stream).unwrap();
        stream.extend_from_slice(b"after");
        let mut reader = Reader::new(stream.as_slice());
        assert_eq!(reader.read(&mut []).unwrap(), 0);
        let mut output = Vec::new();
        let mut short = [0; 17];
        loop {
            let n = reader.read(&mut short).unwrap();
            if n == 0 {
                break;
            }
            output.extend_from_slice(&short[..n]);
        }
        assert_eq!(output, data);
        assert_eq!(reader.read(&mut short).unwrap(), 0);
        assert_eq!(reader.stream, b"after");
    }

    #[test]
    fn truncated_or_oversized_chunks_are_errors() {
        for data in [&[1u8, 0][..], &[2, 0, 0, 0, 1], &[1, 0, 0, 0]] {
            let err = Reader::new(data).read_to_end(&mut vec![]).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
        }
        let header = (MAX as u32 + 1).to_le_bytes();
        let err = Reader::new(&header[..]).read(&mut [0]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }
}
