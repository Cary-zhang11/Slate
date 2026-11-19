#[derive(Debug)]
pub struct LineFrameReader {
    buffer: Vec<u8>,
    max_line_bytes: usize,
}

impl LineFrameReader {
    pub fn new(max_line_bytes: usize) -> Result<Self, &'static str> {
        if max_line_bytes == 0 {
            return Err("max line bytes must be positive");
        }
        Ok(Self {
            buffer: Vec::new(),
            max_line_bytes,
        })
    }

    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<Vec<u8>>, &'static str> {
        self.buffer.extend_from_slice(chunk);
        let mut lines = Vec::new();

        loop {
            let Some(index) = self.buffer.iter().position(|byte| *byte == b'\n') else {
                if self.buffer.len() > self.max_line_bytes {
                    return Err("line exceeds max bytes");
                }
                break;
            };

            if index > self.max_line_bytes {
                return Err("line exceeds max bytes");
            }

            let mut line = self.buffer.drain(..=index).collect::<Vec<_>>();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if !line.is_empty() {
                lines.push(line);
            }
        }

        Ok(lines)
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
        let lines = reader
            .push(b"first\nsecond\n")
            .expect("framed lines");
        assert_eq!(lines, vec![b"first".to_vec(), b"second".to_vec()]);
        assert_eq!(reader.pending_len(), 0);
    }

    #[test]
    fn keeps_incomplete_line_pending() {
        let mut reader = LineFrameReader::new(64).expect("valid reader");
        assert!(reader.push(b"partial").expect("framed lines").is_empty());
        assert_eq!(reader.pending_len(), 7);
        assert_eq!(
            reader.push(b"-done\n").expect("framed lines"),
            vec![b"partial-done".to_vec()]
        );
    }

    #[test]
    fn rejects_oversized_line() {
        let mut reader = LineFrameReader::new(4).expect("valid reader");
        assert!(reader.push(b"12345").is_err());
    }

    #[test]
    fn strips_carriage_return() {
        let mut reader = LineFrameReader::new(32).expect("valid reader");
        assert_eq!(
            reader.push(b"line\r\n").expect("framed lines"),
            vec![b"line".to_vec()]
        );
    }
}
