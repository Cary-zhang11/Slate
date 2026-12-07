#[derive(Debug)]
pub struct LineFrameReader {
    buffer: Vec<u8>,
    max_line_bytes: usize,
    discarding_line: bool,
}

impl LineFrameReader {
    pub fn new(max_line_bytes: usize) -> Result<Self, &'static str> {
        if max_line_bytes == 0 {
            return Err("max line bytes must be positive");
        }
        Ok(Self {
            buffer: Vec::new(),
            max_line_bytes,
            discarding_line: false,
        })
    }

    /// Emit each frame (or its error) in stream order. After rejecting an
    /// oversized line, skip its remaining bytes through the next newline.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Result<Vec<u8>, &'static str>> {
        let mut lines = Vec::new();
        for part in chunk.split_inclusive(|byte| *byte == b'\n') {
            let (data, complete) = match part.strip_suffix(b"\n") {
                Some(data) => (data, true),
                None => (part, false),
            };
            if self.discarding_line {
                self.discarding_line = !complete;
                continue;
            }
            if data.len() > self.max_line_bytes - self.buffer.len() {
                self.buffer.clear();
                self.discarding_line = !complete;
                lines.push(Err("line exceeds max bytes"));
                continue;
            }
            self.buffer.extend_from_slice(data);
            if complete {
                if self.buffer.last() == Some(&b'\r') {
                    self.buffer.pop();
                }
                if !self.buffer.is_empty() {
                    lines.push(Ok(std::mem::take(&mut self.buffer)));
                }
            }
        }
        lines
    }

    pub fn pending_len(&self) -> usize {
        self.buffer.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_complete_lines() {
        let mut reader = LineFrameReader::new(64).expect("valid reader");
        let lines = reader.push(b"first\nsecond\n");
        assert_eq!(lines, vec![Ok(b"first".to_vec()), Ok(b"second".to_vec())]);
        assert_eq!(reader.pending_len(), 0);
    }

    #[test]
    fn keeps_incomplete_line_pending() {
        let mut reader = LineFrameReader::new(64).expect("valid reader");
        assert!(reader.push(b"partial").is_empty());
        assert_eq!(reader.pending_len(), 7);
        assert_eq!(
            reader.push(b"-done\n"),
            vec![Ok(b"partial-done".to_vec())]
        );
    }

    #[test]
    fn rejects_oversized_line() {
        let mut reader = LineFrameReader::new(4).expect("valid reader");
        assert_eq!(
            reader.push(b"ok\n12345"),
            vec![Ok(b"ok".to_vec()), Err("line exceeds max bytes")]
        );
        assert_eq!(reader.pending_len(), 0);
        assert!(reader.push(b"67").is_empty());
        assert_eq!(reader.push(b"\nnext\n"), vec![Ok(b"next".to_vec())]);
    }

    #[test]
    fn strips_carriage_return() {
        let mut reader = LineFrameReader::new(32).expect("valid reader");
        assert_eq!(
            reader.push(b"line\r\n"),
            vec![Ok(b"line".to_vec())]
        );
    }
}
