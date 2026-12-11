//! A bounded arithmetic grammar for episode offsets; never evaluates executable code.
use crate::{AppError, Result};

#[derive(Clone)]
enum Node {
    Number(f64),
    Episode,
    Negate(Box<Node>),
    Binary(u8, Box<Node>, Box<Node>),
}
pub(super) struct Offset(Node);
fn invalid() -> AppError {
    AppError::new("recognition_offset", "Use EP, integers, parentheses and + - * / // % for episode offsets; the result must be between 1 and 999.")
}
struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
    nodes: usize,
}
impl Parser<'_> {
    fn skip(&mut self) {
        while self.bytes.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }
    fn expression(&mut self, depth: usize, min: u8) -> Result<Node> {
        self.nodes += 1;
        if depth > 16 || self.nodes > 128 {
            return Err(invalid());
        }
        self.skip();
        let mut left = match self.bytes.get(self.at) {
            Some(b'+') => {
                self.at += 1;
                self.expression(depth + 1, 3)?
            }
            Some(b'-') => {
                self.at += 1;
                Node::Negate(Box::new(self.expression(depth + 1, 3)?))
            }
            Some(b'(') => {
                self.at += 1;
                let node = self.expression(depth + 1, 0)?;
                self.skip();
                if self.bytes.get(self.at) != Some(&b')') {
                    return Err(invalid());
                }
                self.at += 1;
                node
            }
            Some(b'E') if self.bytes.get(self.at + 1) == Some(&b'P') => {
                self.at += 2;
                Node::Episode
            }
            Some(v) if v.is_ascii_digit() => {
                let start = self.at;
                while self.bytes.get(self.at).is_some_and(u8::is_ascii_digit) {
                    self.at += 1;
                }
                if self.at - start > 9 {
                    return Err(invalid());
                }
                Node::Number(
                    std::str::from_utf8(&self.bytes[start..self.at])
                        .map_err(|_| invalid())?
                        .parse()
                        .map_err(|_| invalid())?,
                )
            }
            _ => return Err(invalid()),
        };
        loop {
            self.skip();
            let Some(&op) = self.bytes.get(self.at) else {
                break;
            };
            let priority = match op {
                b'+' | b'-' => 1,
                b'*' | b'/' | b'%' => 2,
                _ => break,
            };
            if priority < min {
                break;
            }
            self.at += 1;
            let op = if op == b'/' && self.bytes.get(self.at) == Some(&b'/') {
                self.at += 1;
                b'f'
            } else {
                op
            };
            let right = self.expression(depth + 1, priority + 1)?;
            self.nodes += 1;
            if self.nodes > 128 {
                return Err(invalid());
            }
            left = Node::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }
}
impl Offset {
    pub fn new(text: &str) -> Result<Self> {
        if text.len() > 512 {
            return Err(invalid());
        }
        let mut parser = Parser {
            bytes: text.as_bytes(),
            at: 0,
            nodes: 0,
        };
        let node = parser.expression(0, 0)?;
        parser.skip();
        if parser.at != parser.bytes.len() {
            return Err(invalid());
        }
        Ok(Self(node))
    }
    pub fn evaluate(&self, episode: u32) -> Result<u32> {
        fn eval(node: &Node, episode: u32) -> Result<f64> {
            let value = match node {
                Node::Number(v) => *v,
                Node::Episode => episode as f64,
                Node::Negate(v) => -eval(v, episode)?,
                Node::Binary(op, left, right) => {
                    let (left, right) = (eval(left, episode)?, eval(right, episode)?);
                    if matches!(op, b'/' | b'f' | b'%') && right == 0. {
                        return Err(invalid());
                    }
                    match op {
                        b'+' => left + right,
                        b'-' => left - right,
                        b'*' => left * right,
                        b'/' => left / right,
                        b'f' => (left / right).floor(),
                        b'%' => left - (left / right).floor() * right,
                        _ => return Err(invalid()),
                    }
                }
            };
            if !value.is_finite() || value.abs() > 1_000_000_000. {
                return Err(invalid());
            }
            Ok(value)
        }
        let value = eval(&self.0, episode)?.trunc();
        if !(1. ..=999.).contains(&value) {
            return Err(invalid());
        }
        Ok(value as u32)
    }
}
