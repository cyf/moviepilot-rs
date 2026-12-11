//! Bounded boolean expressions. `>` separates priority levels, highest first.
use crate::{AppError, Result};
use std::collections::{BTreeSet, HashMap};

pub(super) enum Expr {
    Rule(String),
    Not(Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
}
impl Expr {
    pub fn evaluate(&self, values: &HashMap<String, bool>) -> bool {
        match self {
            Self::Rule(id) => values[id],
            Self::Not(value) => !value.evaluate(values),
            Self::And(a, b) => a.evaluate(values) && b.evaluate(values),
            Self::Or(a, b) => a.evaluate(values) || b.evaluate(values),
        }
    }
}
fn invalid() -> AppError {
    AppError::new("rule_expression", "Use rule IDs, !, &, | and parentheses; separate priority levels with >. Limits: 4096 bytes, 256 nodes, 16 nested operations and 32 levels.")
}
pub(super) struct Expression {
    pub levels: Vec<Expr>,
    pub references: BTreeSet<String>,
}
impl Expression {
    pub fn parse(value: &str) -> Result<Self> {
        if value.len() > 4096 || value.trim().is_empty() {
            return Err(invalid());
        }
        let mut parser = Parser {
            input: value.as_bytes(),
            at: 0,
            nodes: 0,
            references: BTreeSet::new(),
        };
        let mut levels = vec![parser.or(0)?];
        while parser.take(b'>') {
            if levels.len() >= 32 {
                return Err(invalid());
            }
            levels.push(parser.or(0)?);
        }
        parser.space();
        if parser.at != parser.input.len() {
            return Err(invalid());
        }
        Ok(Self {
            levels,
            references: parser.references,
        })
    }
}
struct Parser<'a> {
    input: &'a [u8],
    at: usize,
    nodes: usize,
    references: BTreeSet<String>,
}
impl Parser<'_> {
    fn space(&mut self) {
        while self.input.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }
    fn take(&mut self, token: u8) -> bool {
        self.space();
        if self.input.get(self.at) == Some(&token) {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn node(&mut self, value: Expr) -> Result<Expr> {
        self.nodes += 1;
        if self.nodes > 256 {
            return Err(invalid());
        }
        Ok(value)
    }
    fn or(&mut self, depth: usize) -> Result<Expr> {
        let mut value = self.and(depth)?;
        while self.take(b'|') {
            let right = self.and(depth)?;
            value = self.node(Expr::Or(Box::new(value), Box::new(right)))?;
        }
        Ok(value)
    }
    fn and(&mut self, depth: usize) -> Result<Expr> {
        let mut value = self.atom(depth)?;
        while self.take(b'&') {
            let right = self.atom(depth)?;
            value = self.node(Expr::And(Box::new(value), Box::new(right)))?;
        }
        Ok(value)
    }
    fn atom(&mut self, depth: usize) -> Result<Expr> {
        if depth > 16 {
            return Err(invalid());
        }
        if self.take(b'!') {
            let value = self.atom(depth + 1)?;
            return self.node(Expr::Not(Box::new(value)));
        }
        if self.take(b'(') {
            let value = self.or(depth + 1)?;
            if !self.take(b')') {
                return Err(invalid());
            }
            return Ok(value);
        }
        self.space();
        let start = self.at;
        while self
            .input
            .get(self.at)
            .is_some_and(|v| v.is_ascii_alphanumeric() || b"_-".contains(v))
        {
            self.at += 1;
        }
        if self.at == start || self.at - start > 64 {
            return Err(invalid());
        }
        let id = String::from_utf8(self.input[start..self.at].to_vec()).map_err(|_| invalid())?;
        self.references.insert(id.clone());
        self.node(Expr::Rule(id))
    }
}
