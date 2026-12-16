//! Inspect just the names in the fixed capture path while serde_json skips the
//! values. Repeated object members matter when a snapshot is restored verbatim.
//! In particular, unrelated numbers need not fit in f64 and a JSON escape in a
//! different key or value need not be representable as a Rust String.
use serde::de::IgnoredAny;
use std::io::{self, BufReader, Read};

const MEMBERS: [&str; 3] = ["engine", "captureChunkingJev", "apiKey"];
// ASCII keys may spell each letter as a six-byte Unicode escape.
const KEY_BOUND: usize = 6 * MEMBERS[1].len() + 2;

#[derive(Default, PartialEq, Eq)]
enum Expect {
    #[default]
    Other,
    Key,
    Colon,
    Object,
}

#[derive(Default)]
struct Path {
    depth: usize,
    parents: usize,
    expect: Expect,
    quoted: bool,
    escaped: bool,
    key: Vec<u8>,
    found: bool,
}

impl Path {
    fn observe(&mut self, b: u8) {
        if self.quoted {
            if self.expect == Expect::Key && self.key.len() < KEY_BOUND {
                self.key.push(b);
            }
            if self.escaped {
                self.escaped = false;
            } else if b == b'\\' {
                self.escaped = true;
            } else if b == b'"' {
                self.quoted = false;
                self.expect = if self.expect == Expect::Key
                    && serde_json::from_slice::<String>(&self.key)
                        .is_ok_and(|key| key == MEMBERS[self.parents])
                {
                    Expect::Colon
                } else {
                    Expect::Other
                };
            }
            return;
        }

        match b {
            b' ' | b'\n' | b'\r' | b'\t' => {}
            b'"' => {
                self.quoted = true;
                self.key.clear();
                if self.depth != self.parents + 1 || self.expect != Expect::Key {
                    self.expect = Expect::Other;
                } else {
                    self.key.push(b);
                }
            }
            b':' if self.expect == Expect::Colon => {
                self.found = self.parents + 1 == MEMBERS.len();
                self.expect = Expect::Object;
            }
            b'{' => {
                if self.expect == Expect::Object {
                    self.parents += 1;
                }
                self.depth += 1;
                self.expect = Expect::Key;
            }
            b'[' => {
                self.depth += 1;
                self.expect = Expect::Other;
            }
            b'}' | b']' => {
                if self.parents > 0 && self.depth == self.parents + 1 {
                    self.parents -= 1;
                }
                self.depth = self.depth.saturating_sub(1);
                self.expect = Expect::Other;
            }
            b',' => self.expect = Expect::Key,
            _ => self.expect = Expect::Other,
        }
    }
}

struct Probe<R> {
    input: R,
    path: Path,
}

impl<R: Read> Read for Probe<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.input.read(buf)?;
        for &byte in &buf[..n] {
            if self.path.found {
                break;
            }
            self.path.observe(byte);
        }
        Ok(n)
    }
}

/// Check the source bytes rather than the last value for each member. The
/// decoder owns JSON syntax. Preserve support for opaque historical files.
pub fn has_inline_capture(input: impl Read) -> io::Result<bool> {
    inspect(input, 0)
}

/// A CLI parent edit is a standalone JSON value. Begin at the exact member
/// depth of that edit, without wrapping the argument in a larger document.
pub fn inline_capture_parent_path(key: &str, raw: &str) -> Option<&'static str> {
    let parents = match key {
        "engine" => 1,
        "engine.captureChunkingJev" => 2,
        _ => return None,
    };
    // Reading from a slice cannot fail with an I/O error.
    inspect(raw.as_bytes(), parents)
        .unwrap_or(true)
        .then_some(crate::INLINE_CAPTURE_PATH)
}

fn inspect(input: impl Read, parents: usize) -> io::Result<bool> {
    let mut probe = Probe {
        input,
        path: Path {
            depth: parents,
            parents,
            ..Path::default()
        },
    };
    match serde_json::from_reader::<_, IgnoredAny>(BufReader::new(&mut probe)) {
        Ok(_) => Ok(probe.path.found),
        Err(e) if e.is_io() => Err(e.into()),
        Err(_) => Ok(false),
    }
}
