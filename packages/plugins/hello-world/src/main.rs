fn main() -> std::io::Result<()> {
    moviepilot_sdk::serve_with_context(
        &["hello.echo", "hello.configuration", "hello.event"],
        |method, params, context| {
            if method == "hello.event" {
                let event = moviepilot_sdk::PluginEventRequest::from_params(params)?;
                // A real plugin can journal delivery_id before performing an external action.
                Ok(
                    serde_json::json!({"delivery_id":event.delivery_id,"event":event.event.kind,"title":event.event.title}),
                )
            } else if method == "hello.configuration" {
                // Only selected public fields are returned; credentials must never be echoed.
                Ok(
                    serde_json::json!({"greeting":context.configuration.get("greeting"),"repetitions":context.configuration.get("repetitions"),"enabled":context.configuration.get("enabled"),"mode":context.configuration.get("mode"),"language":context.language}),
                )
            } else {
                Ok(params)
            }
        },
    )
}
