use quick_xml::{escape::resolve_predefined_entity, events::BytesRef};

pub(crate) fn is_xml_char(c: char) -> bool {
    matches!(c as u32, 9 | 10 | 13 | 0x20..=0xd7ff | 0xe000..=0xfffd | 0x10000..=0x10ffff)
}

pub(crate) fn resolve_reference(reference: &BytesRef<'_>) -> Option<char> {
    match reference.resolve_char_ref().ok()? {
        Some(c) => Some(c).filter(|&c| is_xml_char(c)),
        None => resolve_predefined_entity(reference)?.chars().next(),
    }
}
