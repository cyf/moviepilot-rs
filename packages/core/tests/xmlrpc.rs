use moviepilot_core::providers::xmlrpc::{decode_response, encode_call, Value, MAX_BYTES};
use std::collections::BTreeMap;

fn response(value: &str) -> String {
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><methodResponse><params><param><value>{value}</value></param></params></methodResponse>")
}

#[test]
fn literal_rpc_types_preserve_unicode_empty_values_and_large_integers() {
    let bytes=response("<array><data><value><i8>9223372036854775807</i8></value><value><int>-42</int></value><value><boolean>1</boolean></value><value><double>0.25</double></value><value><string>电影 &amp; &lt;Film&gt; &#x4E2D;</string></value><value><![CDATA[<title>]]></value><value/><value><string /></value><value><nil/></value><value><base64>5Lit\n5paH</base64></value><value><struct><member><name>name</name><value>implicit text</value></member></struct></value></data></array>");
    assert_eq!(
        decode_response(bytes.as_bytes()).unwrap(),
        Value::Array(vec![
            Value::Integer(i64::MAX),
            Value::Integer(-42),
            Value::Boolean(true),
            Value::Double(0.25),
            Value::String("电影 & <Film> 中".into()),
            Value::String("<title>".into()),
            Value::String("".into()),
            Value::String("".into()),
            Value::Nil,
            Value::Binary("中文".as_bytes().into()),
            Value::Struct(BTreeMap::from([(
                "name".into(),
                Value::String("implicit text".into())
            )])),
        ])
    );
    let call = encode_call(
        "load.start",
        &[
            Value::from(""),
            Value::from("https://tracker.invalid/电影?a=1&b=2"),
            Value::from("d.custom1.set=\"moviepilot,moviepilot-123\""),
        ],
    )
    .unwrap();
    let text = String::from_utf8(call).unwrap();
    assert!(text.contains("<methodName>load.start</methodName>"));
    assert!(text.contains("https://tracker.invalid/电影?a=1&amp;b=2"));
    assert!(text.contains("d.custom1.set=&quot;moviepilot,moviepilot-123&quot;"));
    for method in ["", "d.stop;execute", "<method>"] {
        assert_eq!(encode_call(method, &[]).unwrap_err().code, "validation");
    }
    assert!(encode_call("d.stop", &[Value::from("bad\0text")]).is_err());
    assert!(encode_call("d.stop", &[Value::Double(f64::NAN)]).is_err());
}

#[test]
fn malformed_xml_cannot_be_interpreted_as_a_successful_rpc() {
    for value in [
        "<boolean>2</boolean>","<double>NaN</double>","<int>9223372036854775808</int>",
        "<base64>???</base64>","<dateTime.iso8601>bad</dateTime.iso8601>",
        "<string attr=\"x\">text</string>","<string>&unknown;</string>","<string>&#0;</string>",
        "<string>&#x1;</string>","<string>unterminated","<string>x</int>",
        "<nil>not nil</nil>","<array><value>missing data</value></array>",
        "<string>first</string><string>second</string>",
        "<struct><member><name>x</name><value>1</value></member><member><name>x</name><value>2</value></member></struct>",
    ] {
        assert_eq!(decode_response(response(value).as_bytes()).unwrap_err().code,"download_response","{value}");
    }
    for document in [
        "", "<methodResponse/>","<methodResponse/><methodResponse/>",
        "<!DOCTYPE x [<!ENTITY x SYSTEM 'file:///private'>]><methodResponse/>",
        "<?probe secret?><methodResponse/>",
        "<methodResponse><params><param><value>0</value></param><param><value>0</value></param></params></methodResponse>",
    ] { assert!(decode_response(document.as_bytes()).is_err(),"{document}"); }
    let bad = response("0").replace("UTF-8", "ISO-8859-1");
    assert!(decode_response(bad.as_bytes()).is_err());
    assert!(decode_response(&[0xff]).is_err());
}

#[test]
fn faults_are_redacted_and_xml_has_size_node_and_depth_limits() {
    let fault=b"<methodResponse><fault><value><struct><member><name>faultCode</name><value><int>-503</int></value></member><member><name>faultString</name><value><string>https://private/?passkey=private-secret</string></value></member></struct></value></fault></methodResponse>";
    let error = decode_response(fault).unwrap_err();
    assert_eq!(error.code, "download_rpc_fault");
    assert!(!error.retryable);
    assert!(!error.message.contains("private-secret"));
    assert!(
        decode_response(b"<methodResponse><fault><value>0</value></fault></methodResponse>")
            .is_err()
    );
    assert!(decode_response(&vec![b' '; MAX_BYTES + 1]).is_err());
    assert!(encode_call("test", &[Value::String("x".repeat(MAX_BYTES))]).is_err());
    let nested = format!(
        "{}<value>leaf</value>{}",
        "<value><array><data>".repeat(33),
        "</data></array></value>".repeat(33)
    );
    let document =
        format!("<methodResponse><params><param>{nested}</param></params></methodResponse>");
    assert!(decode_response(document.as_bytes()).is_err());
    let wide = response(&format!(
        "<array><data>{}</data></array>",
        "<value><int>0</int></value>".repeat(100_001)
    ));
    assert!(decode_response(wide.as_bytes()).is_err());
}
