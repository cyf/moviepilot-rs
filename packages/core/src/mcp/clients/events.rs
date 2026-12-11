use super::failure;
use crate::Result;
use std::collections::VecDeque;

/// Incremental UTF-8 SSE framing shared by POST responses and legacy event streams.
pub(super) struct Events {
    response: reqwest::Response,
    queue: VecDeque<(String, String)>,
    line: Vec<u8>,
    name: String,
    data: String,
    cr: bool,
    first: bool,
    bytes: usize,
}
impl Events {
    pub fn new(response: reqwest::Response) -> Self {
        Self {
            response,
            queue: VecDeque::new(),
            line: vec![],
            name: String::new(),
            data: String::new(),
            cr: false,
            first: true,
            bytes: 0,
        }
    }
    pub async fn next(&mut self) -> Result<(String, String)> {
        loop {
            if let Some(event) = self.queue.pop_front() {
                return Ok(event);
            }
            let chunk = self
                .response
                .chunk()
                .await?
                .ok_or_else(|| failure("mcp_client_response"))?;
            self.bytes += chunk.len();
            if self.bytes > 8 * 1024 * 1024 {
                return Err(failure("mcp_client_response"));
            }
            for byte in chunk {
                if byte == b'\n' && self.cr {
                    self.cr = false;
                    continue;
                }
                self.cr = byte == b'\r';
                if byte == b'\r' || byte == b'\n' {
                    let bytes = std::mem::take(&mut self.line);
                    let mut line =
                        std::str::from_utf8(&bytes).map_err(|_| failure("mcp_client_response"))?;
                    if self.first {
                        self.first = false;
                        line = line.strip_prefix('\u{feff}').unwrap_or(line)
                    }
                    if line.is_empty() {
                        if !self.data.is_empty() {
                            self.data.pop();
                            self.queue.push_back((
                                if self.name.is_empty() {
                                    "message".into()
                                } else {
                                    std::mem::take(&mut self.name)
                                },
                                std::mem::take(&mut self.data),
                            ));
                        }
                        self.name.clear();
                    } else {
                        let (field, value) = line.split_once(':').unwrap_or((line, ""));
                        let value = value.strip_prefix(' ').unwrap_or(value);
                        if field == "event" {
                            self.name = value.into()
                        }
                        if field == "data" {
                            self.data.push_str(value);
                            self.data.push('\n')
                        }
                    }
                } else {
                    self.line.push(byte)
                }
                if self.line.len() + self.data.len() > 1024 * 1024 || self.queue.len() > 128 {
                    return Err(failure("mcp_client_response"));
                }
            }
        }
    }
}
