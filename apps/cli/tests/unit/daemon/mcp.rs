use super::*;
#[test]
fn defaults_are_small_reads_and_explicit_tools_cannot_escalate() {
    let tools = selected_tools(&[]).unwrap();
    assert_eq!(tools.len(), 4);
    assert!(tools.iter().all(|tool| tool.read_only));
    for names in [
        vec!["call_service_tool".into()],
        vec!["rotate_mcp_token".into()],
        vec!["save_mcp_config".into()],
        vec!["dashboard".into(), "mpc_dashboard".into()],
    ] {
        assert!(selected_tools(&names).is_err());
    }
    assert_eq!(
        selected_tools(&["mpc_music-recording-subscriptions".into()]).unwrap()[0].name,
        "mpc_music_recording_subscriptions"
    );
}
#[tokio::test]
async fn framing_bounds_an_unterminated_message_and_accepts_multiple_lines() {
    let mut reader = BufReader::new(&b"{}\n[]\n"[..]);
    assert_eq!(read_message(&mut reader).await.unwrap().unwrap(), b"{}\n");
    assert_eq!(read_message(&mut reader).await.unwrap().unwrap(), b"[]\n");
    assert!(read_message(&mut reader).await.unwrap().is_none());
    let oversized = vec![b'x'; MAX_MESSAGE_BYTES + 1];
    assert_eq!(
        read_message(&mut BufReader::new(oversized.as_slice()))
            .await
            .unwrap_err()
            .code,
        "mcp_input_limit"
    );
}
