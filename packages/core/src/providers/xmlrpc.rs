//! Bounded XML-RPC codec used by the rTorrent provider.
use crate::{
    xml::{is_xml_char, resolve_reference},
    AppError, Result,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use quick_xml::{events::Event, Reader};
use std::collections::BTreeMap;

pub const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_NODES: usize = 200_000;
const MAX_DEPTH: usize = 32;
// A nested XML-RPC array/struct uses several XML elements per value.
const MAX_XML_DEPTH: usize = 128;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    String(String),
    Integer(i64),
    Boolean(bool),
    Double(f64),
    Binary(Vec<u8>),
    Array(Vec<Value>),
    Struct(BTreeMap<String, Value>),
    Nil,
}
impl Value {
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            Self::Binary(value) => std::str::from_utf8(value).ok(),
            _ => None,
        }
    }
    pub fn integer(&self) -> Option<i64> {
        match self {
            Self::Integer(value) => Some(*value),
            Self::Boolean(value) => Some(i64::from(*value)),
            Self::String(value) => value.parse().ok(),
            _ => None,
        }
    }
    pub fn array(&self) -> Option<&[Value]> {
        match self {
            Self::Array(value) => Some(value),
            _ => None,
        }
    }
}
impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::String(value.into())
    }
}
fn invalid() -> AppError {
    AppError::new(
        "download_response",
        "The downloader returned invalid or oversized XML-RPC data.",
    )
}
fn escaped(value: &str) -> Result<String> {
    if !value.chars().all(is_xml_char) || value.len() > MAX_BYTES {
        return Err(invalid());
    }
    Ok(quick_xml::escape::escape(value).into_owned())
}
fn write_value(value: &Value, out: &mut String, depth: usize) -> Result<()> {
    if depth > MAX_DEPTH {
        return Err(invalid());
    }
    out.push_str("<value>");
    match value {
        Value::String(value) => out.push_str(&format!("<string>{}</string>", escaped(value)?)),
        Value::Integer(value) => out.push_str(&format!("<i8>{value}</i8>")),
        Value::Boolean(value) => out.push_str(if *value {
            "<boolean>1</boolean>"
        } else {
            "<boolean>0</boolean>"
        }),
        Value::Double(value) if value.is_finite() => {
            out.push_str(&format!("<double>{value}</double>"))
        }
        Value::Double(_) => return Err(invalid()),
        Value::Binary(value) => {
            if value.len() > MAX_BYTES {
                return Err(invalid());
            }
            out.push_str(&format!("<base64>{}</base64>", STANDARD.encode(value)));
        }
        Value::Array(values) => {
            out.push_str("<array><data>");
            for value in values {
                write_value(value, out, depth + 1)?;
            }
            out.push_str("</data></array>");
        }
        Value::Struct(values) => {
            out.push_str("<struct>");
            for (name, value) in values {
                out.push_str(&format!("<member><name>{}</name>", escaped(name)?));
                write_value(value, out, depth + 1)?;
                out.push_str("</member>");
            }
            out.push_str("</struct>");
        }
        Value::Nil => out.push_str("<nil/>"),
    }
    out.push_str("</value>");
    if out.len() > MAX_BYTES {
        return Err(invalid());
    }
    Ok(())
}
pub fn encode_call(method: &str, params: &[Value]) -> Result<Vec<u8>> {
    if method.is_empty()
        || method.len() > 128
        || !method
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._".contains(&c))
    {
        return Err(AppError::new("validation", "Invalid XML-RPC method."));
    }
    let mut out=format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><methodCall><methodName>{method}</methodName><params>");
    for param in params {
        out.push_str("<param>");
        write_value(param, &mut out, 0)?;
        out.push_str("</param>");
    }
    out.push_str("</params></methodCall>");
    if out.len() > MAX_BYTES {
        return Err(invalid());
    }
    Ok(out.into_bytes())
}

struct Node {
    name: Vec<u8>,
    text: String,
    children: Vec<Node>,
}
impl Node {
    fn element(&self, name: &[u8]) -> Result<()> {
        if self.name != name || !self.text.trim().is_empty() {
            return Err(invalid());
        }
        Ok(())
    }
    fn child(&self, name: &[u8]) -> Result<&Node> {
        if self.children.len() != 1 || self.children[0].name != name {
            return Err(invalid());
        }
        Ok(&self.children[0])
    }
    fn scalar(&self) -> Result<&str> {
        if !self.children.is_empty() {
            return Err(invalid());
        }
        Ok(&self.text)
    }
}
fn decode_value(node: &Node, depth: usize) -> Result<Value> {
    if depth > MAX_DEPTH {
        return Err(invalid());
    }
    if node.name != b"value" {
        return Err(invalid());
    }
    if node.children.is_empty() {
        return Ok(Value::String(node.text.clone()));
    }
    if node.children.len() != 1 || !node.text.trim().is_empty() {
        return Err(invalid());
    }
    let child = &node.children[0];
    Ok(match child.name.as_slice() {
        b"string" => Value::String(child.scalar()?.into()),
        b"int" | b"i4" | b"i8" => {
            Value::Integer(child.scalar()?.trim().parse().map_err(|_| invalid())?)
        }
        b"boolean" => Value::Boolean(match child.scalar()?.trim() {
            "0" => false,
            "1" => true,
            _ => return Err(invalid()),
        }),
        b"double" => {
            let value: f64 = child.scalar()?.trim().parse().map_err(|_| invalid())?;
            if !value.is_finite() {
                return Err(invalid());
            }
            Value::Double(value)
        }
        b"base64" => {
            let text = child
                .scalar()?
                .bytes()
                .filter(|c| !c.is_ascii_whitespace())
                .collect::<Vec<_>>();
            Value::Binary(STANDARD.decode(text).map_err(|_| invalid())?)
        }
        b"nil" if child.scalar()?.trim().is_empty() => Value::Nil,
        b"array" => {
            child.element(b"array")?;
            let data = child.child(b"data")?;
            data.element(b"data")?;
            Value::Array(
                data.children
                    .iter()
                    .map(|node| decode_value(node, depth + 1))
                    .collect::<Result<_>>()?,
            )
        }
        b"struct" => {
            child.element(b"struct")?;
            let mut values = BTreeMap::new();
            for member in &child.children {
                member.element(b"member")?;
                if member.children.len() != 2 || member.children[0].name != b"name" {
                    return Err(invalid());
                }
                let name = member.children[0].scalar()?.to_owned();
                if values
                    .insert(name, decode_value(&member.children[1], depth + 1)?)
                    .is_some()
                {
                    return Err(invalid());
                }
            }
            Value::Struct(values)
        }
        _ => return Err(invalid()),
    })
}
pub fn decode_response(bytes: &[u8]) -> Result<Value> {
    if bytes.len() > MAX_BYTES
        || !std::str::from_utf8(bytes)
            .map_err(|_| invalid())?
            .chars()
            .all(is_xml_char)
    {
        return Err(invalid());
    }
    let mut reader = Reader::from_reader(bytes);
    let mut stack: Vec<Node> = Vec::new();
    let mut root = None;
    let mut nodes = 0;
    let mut declared = false;
    loop {
        let event = reader.read_event().map_err(|_| invalid())?;
        let empty = matches!(&event, Event::Empty(_));
        match event {
            Event::Start(event) | Event::Empty(event) => {
                if stack.len() >= MAX_XML_DEPTH || event.attributes().next().is_some() {
                    return Err(invalid());
                }
                nodes += 1;
                if nodes > MAX_NODES {
                    return Err(invalid());
                }
                let node = Node {
                    name: event.name().as_ref().as_bytes().to_vec(),
                    text: String::new(),
                    children: Vec::new(),
                };
                if empty {
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(node);
                    } else if root.replace(node).is_some() {
                        return Err(invalid());
                    }
                } else {
                    stack.push(node);
                }
            }
            Event::End(_) => {
                let node = stack.pop().ok_or_else(invalid)?;
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(node);
                } else if root.replace(node).is_some() {
                    return Err(invalid());
                }
            }
            Event::Text(event) => {
                if let Some(node) = stack.last_mut() {
                    node.text.push_str(&event);
                } else if !event.trim().is_empty() {
                    return Err(invalid());
                }
            }
            Event::CData(event) => {
                stack.last_mut().ok_or_else(invalid)?.text.push_str(&event);
            }
            Event::GeneralRef(reference) => {
                let c = resolve_reference(&reference).ok_or_else(invalid)?;
                if let Some(node) = stack.last_mut() {
                    node.text.push(c);
                } else if !c.is_whitespace() {
                    return Err(invalid());
                }
            }
            Event::Decl(event) if !declared && root.is_none() && stack.is_empty() => {
                if event.version().map_err(|_| invalid())?.as_ref() != "1.0"
                    || event
                        .encoding()
                        .transpose()
                        .map_err(|_| invalid())?
                        .is_some_and(|v| !v.eq_ignore_ascii_case("utf-8"))
                {
                    return Err(invalid());
                }
                declared = true;
            }
            Event::Comment(_) => {}
            Event::Eof => break,
            _ => return Err(invalid()),
        }
    }
    if !stack.is_empty() {
        return Err(invalid());
    }
    let root = root.ok_or_else(invalid)?;
    root.element(b"methodResponse")?;
    if root.children.len() != 1 {
        return Err(invalid());
    }
    let child = &root.children[0];
    if child.name == b"fault" {
        child.element(b"fault")?;
        let Value::Struct(fault) = decode_value(child.child(b"value")?, 0)? else {
            return Err(invalid());
        };
        if fault.get("faultCode").and_then(Value::integer).is_none()
            || fault.get("faultString").and_then(Value::text).is_none()
        {
            return Err(invalid());
        }
        return Err(AppError::new(
            "download_rpc_fault",
            "The rTorrent RPC operation failed. Check its configuration and torrent state.",
        ));
    }
    child.element(b"params")?;
    let param = child.child(b"param")?;
    param.element(b"param")?;
    decode_value(param.child(b"value")?, 0)
}
