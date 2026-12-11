use super::*;
#[test]
fn windows_arguments_preserve_quotes_backslashes_empty_and_spaces() {
    for (input, expected) in [
        ("", "\"\""),
        ("space value", "\"space value\""),
        ("a\\b", "\"a\\b\""),
        ("a\\", "\"a\\\\\""),
        ("a\"b", "\"a\\\"b\""),
        ("a\\\"b", "\"a\\\\\\\"b\""),
    ] {
        let mut output = Vec::new();
        argument(&mut output, OsStr::new(input)).unwrap();
        assert_eq!(String::from_utf16(&output).unwrap(), expected, "{input}");
    }
}
