//! Body framing and decoding.

use crate::head::ResponseHead;
use crate::HttpError;

/// How the body of a response is delimited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Framing {
    /// No body (HEAD response, 1xx, 204, 304).
    None,
    /// Exactly this many bytes.
    Length(u64),
    /// Chunked transfer coding.
    Chunked,
    /// Everything until the connection closes.
    UntilClose,
}

impl Framing {
    /// Decides the framing for `head`. `request_was_head` is true when the
    /// request used the HEAD method.
    pub fn of(head: &ResponseHead, request_was_head: bool) -> Result<Framing, HttpError> {
        let te: Vec<&str> = head.header_all("transfer-encoding").collect();
        let cl: Vec<&str> = head.header_all("content-length").collect();
        if !te.is_empty() && !cl.is_empty() {
            return Err(HttpError::AmbiguousFraming);
        }
        let bodyless = request_was_head
            || (100..200).contains(&head.status)
            || head.status == 204
            || head.status == 304;
        if !te.is_empty() {
            let codings: Vec<String> = te
                .iter()
                .flat_map(|v| v.split(','))
                .map(|c| c.trim().to_ascii_lowercase())
                .collect();
            if codings.last().map(String::as_str) != Some("chunked")
                || codings.iter().filter(|c| *c == "chunked").count() != 1
                || codings.len() != 1
            {
                return Err(HttpError::UnsupportedTransferEncoding);
            }
            return Ok(if bodyless {
                Framing::None
            } else {
                Framing::Chunked
            });
        }
        if !cl.is_empty() {
            let mut value: Option<u64> = None;
            for part in cl.iter().flat_map(|v| v.split(',')) {
                let part = part.trim();
                if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(HttpError::BadContentLength);
                }
                let n: u64 = part.parse().map_err(|_| HttpError::BadContentLength)?;
                match value {
                    Some(v) if v != n => return Err(HttpError::BadContentLength),
                    _ => value = Some(n),
                }
            }
            return Ok(if bodyless {
                Framing::None
            } else {
                Framing::Length(value.unwrap_or(0))
            });
        }
        Ok(if bodyless {
            Framing::None
        } else {
            Framing::UntilClose
        })
    }
}

#[derive(Debug, Clone, Copy)]
enum Chunk {
    Size {
        val: u64,
        digits: u8,
        ext: bool,
    },
    SizeLf(u64),
    Data(u64),
    DataCr,
    DataLf,
    Trailer {
        line_len: u32,
        total: u32,
        prev_cr: bool,
    },
    Done,
}

const MAX_TRAILER_BYTES: u32 = 8 * 1024;

/// Incremental body decoder. Feed it bytes as they arrive.
#[derive(Debug)]
pub struct BodyDecoder {
    framing: Framing,
    remaining: u64,
    chunk: Chunk,
    produced: u64,
    max: u64,
}

impl BodyDecoder {
    /// Creates a decoder that refuses bodies larger than `max_body` bytes.
    pub fn new(framing: Framing, max_body: u64) -> BodyDecoder {
        BodyDecoder {
            framing,
            remaining: if let Framing::Length(n) = framing {
                n
            } else {
                0
            },
            chunk: Chunk::Size {
                val: 0,
                digits: 0,
                ext: false,
            },
            produced: 0,
            max: max_body,
        }
    }

    /// True once the whole body has been read (never true for `UntilClose`;
    /// call [`finish`](Self::finish) when the connection closes).
    pub fn is_done(&self) -> bool {
        match self.framing {
            Framing::None => true,
            Framing::Length(_) => self.remaining == 0,
            Framing::Chunked => matches!(self.chunk, Chunk::Done),
            Framing::UntilClose => false,
        }
    }

    fn emit(&mut self, data: &[u8], out: &mut Vec<u8>) -> Result<(), HttpError> {
        self.produced += data.len() as u64;
        if self.produced > self.max {
            return Err(HttpError::BodyTooLarge);
        }
        out.extend_from_slice(data);
        Ok(())
    }

    /// Decodes from `input`, appending body bytes to `out`. Returns how many
    /// input bytes were used; unused bytes (after the end of the body) belong
    /// to the next message.
    pub fn feed(&mut self, input: &[u8], out: &mut Vec<u8>) -> Result<usize, HttpError> {
        match self.framing {
            Framing::None => Ok(0),
            Framing::UntilClose => {
                self.emit(input, out)?;
                Ok(input.len())
            }
            Framing::Length(_) => {
                let n = self.remaining.min(input.len() as u64) as usize;
                if self.remaining > self.max.saturating_sub(self.produced) {
                    return Err(HttpError::BodyTooLarge);
                }
                self.emit(&input[..n], out)?;
                self.remaining -= n as u64;
                Ok(n)
            }
            Framing::Chunked => self.feed_chunked(input, out),
        }
    }

    fn feed_chunked(&mut self, input: &[u8], out: &mut Vec<u8>) -> Result<usize, HttpError> {
        let mut i = 0;
        while i < input.len() && !matches!(self.chunk, Chunk::Done) {
            match self.chunk {
                Chunk::Data(n) => {
                    let take = n.min((input.len() - i) as u64) as usize;
                    self.emit(&input[i..i + take], out)?;
                    i += take;
                    let left = n - take as u64;
                    self.chunk = if left == 0 {
                        Chunk::DataCr
                    } else {
                        Chunk::Data(left)
                    };
                    continue;
                }
                Chunk::Size { val, digits, ext } => {
                    let b = input[i];
                    self.chunk = if ext {
                        if b == b'\r' {
                            Chunk::SizeLf(val)
                        } else if b < b' ' || b == 0x7f {
                            return Err(HttpError::BadChunk);
                        } else {
                            Chunk::Size { val, digits, ext }
                        }
                    } else if let Some(d) = (b as char).to_digit(16) {
                        if digits >= 16 {
                            return Err(HttpError::BadChunk);
                        }
                        Chunk::Size {
                            val: val * 16 + u64::from(d),
                            digits: digits + 1,
                            ext,
                        }
                    } else if digits == 0 {
                        return Err(HttpError::BadChunk);
                    } else if b == b';' {
                        Chunk::Size {
                            val,
                            digits,
                            ext: true,
                        }
                    } else if b == b'\r' {
                        Chunk::SizeLf(val)
                    } else {
                        return Err(HttpError::BadChunk);
                    };
                }
                Chunk::SizeLf(val) => {
                    if input[i] != b'\n' {
                        return Err(HttpError::BadChunk);
                    }
                    self.chunk = if val == 0 {
                        Chunk::Trailer {
                            line_len: 0,
                            total: 0,
                            prev_cr: false,
                        }
                    } else {
                        Chunk::Data(val)
                    };
                }
                Chunk::DataCr => {
                    if input[i] != b'\r' {
                        return Err(HttpError::BadChunk);
                    }
                    self.chunk = Chunk::DataLf;
                }
                Chunk::DataLf => {
                    if input[i] != b'\n' {
                        return Err(HttpError::BadChunk);
                    }
                    self.chunk = Chunk::Size {
                        val: 0,
                        digits: 0,
                        ext: false,
                    };
                }
                Chunk::Trailer {
                    line_len,
                    total,
                    prev_cr,
                } => {
                    let b = input[i];
                    let total = total + 1;
                    if total > MAX_TRAILER_BYTES {
                        return Err(HttpError::BadChunk);
                    }
                    self.chunk = match b {
                        b'\r' if !prev_cr => Chunk::Trailer {
                            line_len,
                            total,
                            prev_cr: true,
                        },
                        b'\n' if prev_cr => {
                            if line_len == 0 {
                                Chunk::Done
                            } else {
                                Chunk::Trailer {
                                    line_len: 0,
                                    total,
                                    prev_cr: false,
                                }
                            }
                        }
                        _ if prev_cr || b == b'\n' || b == 0 => return Err(HttpError::BadChunk),
                        _ => Chunk::Trailer {
                            line_len: line_len + 1,
                            total,
                            prev_cr: false,
                        },
                    };
                }
                Chunk::Done => {}
            }
            i += 1;
        }
        Ok(i)
    }

    /// Call when the connection closes. Fine for `UntilClose` and complete
    /// bodies; `Truncated` if a length or chunked body was cut short.
    pub fn finish(&self) -> Result<(), HttpError> {
        match self.framing {
            Framing::UntilClose => Ok(()),
            _ if self.is_done() => Ok(()),
            _ => Err(HttpError::Truncated),
        }
    }
}
