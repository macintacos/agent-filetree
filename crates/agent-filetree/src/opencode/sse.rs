//! Splitting a server-sent events (SSE) byte stream into each event's `data`.

/// Gathers bytes across reads and returns each finished event's `data` field.
///
/// Lines end in LF or CRLF. Comment lines, such as the service's `: heartbeat`, and fields
/// other than `data` are skipped. Several `data` lines in one event join with `\n`.
#[derive(Default)]
pub struct Frames {
    pending: Vec<u8>,
    data: Option<Vec<u8>>,
}

impl Frames {
    /// Adds `chunk` and returns the `data` of every event it finishes, in order.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Vec<u8>> {
        self.pending.extend_from_slice(chunk);
        let mut finished = Vec::new();
        while let Some(end) = self.pending.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            let line = line.strip_suffix(b"\n").unwrap_or(&line);
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            finished.extend(self.read_line(line));
        }
        finished
    }

    /// Takes one line without its ending; returns the event's `data` when the line ends it.
    fn read_line(&mut self, line: &[u8]) -> Option<Vec<u8>> {
        if line.is_empty() {
            let mut data = self.data.take()?;
            data.pop();
            return Some(data);
        }
        let (field, value) = match line.iter().position(|&byte| byte == b':') {
            Some(0) => return None,
            Some(colon) => {
                let value = &line[colon + 1..];
                (&line[..colon], value.strip_prefix(b" ").unwrap_or(value))
            }
            None => (line, &[][..]),
        };
        if field == b"data" {
            let data = self.data.get_or_insert_default();
            data.extend_from_slice(value);
            data.push(b'\n');
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(chunks: &[&[u8]]) -> Vec<Vec<u8>> {
        let mut frames = Frames::default();
        chunks.iter().flat_map(|chunk| frames.push(chunk)).collect()
    }

    #[test]
    fn splits_events_and_skips_heartbeats() {
        assert_eq!(
            events(&[b"data: {\"a\":1}\n\n: heartbeat\n\ndata: {\"b\":2}\n\n"]),
            [b"{\"a\":1}".to_vec(), b"{\"b\":2}".to_vec()]
        );
    }

    #[test]
    fn joins_events_split_across_reads() {
        let stream: &[u8] = b"data: {\"a\":1}\n\ndata: {\"b\":2}\n\n";
        let bytes: Vec<&[u8]> = stream.chunks(1).collect();

        assert_eq!(events(&bytes), events(&[stream]));
        assert_eq!(events(&bytes).len(), 2);
    }

    #[test]
    fn accepts_crlf_and_joins_multi_line_data() {
        assert_eq!(events(&[b"data: a\r\ndata:b\r\n\r\n"]), [b"a\nb".to_vec()]);
    }

    #[test]
    fn skips_other_fields_and_waits_for_the_blank_line() {
        let mut frames = Frames::default();

        assert_eq!(
            frames.push(b"event: x\nid: 1\nretry: 5\ndata: y\n"),
            Vec::<Vec<u8>>::new()
        );
        assert_eq!(frames.push(b"\n"), [b"y".to_vec()]);
    }
}
