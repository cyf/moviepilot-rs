use super::ServiceTool;
use serde_json::{json, Value};

fn object(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}
pub fn catalog() -> Vec<ServiceTool> {
    let id = json!({"type":"string","minLength":1,"maxLength":128});
    let kind = json!({"type":"string","enum":["movie","tv"]});
    let page = object(
        json!({"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":100,"default":20}}),
        &[],
    );
    let entries = [
        ("moviepilot_dashboard", "Read local library, subscription and job totals.", true, object(json!({}), &[])),
        ("moviepilot_browse_media", "Browse or search TMDB movies/TV. Returns media identities for subsequent searches and downloads.", true,
            object(json!({"kind":kind,"query":{"type":"string","maxLength":200},"page":{"type":"integer","minimum":1,"maximum":500}}), &["kind"])),
        ("moviepilot_media_details", "Fetch rich TMDB details for a movie or TV identity.", true,
            object(json!({"id":{"type":"integer","minimum":1,"maximum":4294967295u64},"kind":kind}), &["id","kind"])),
        ("moviepilot_search_resources", "Search configured enabled sites/Prowlarr. Public release IDs can be submitted with moviepilot_submit_download; provider URLs and keys are excluded. imdb_kind selects explicit IMDb-ID search.", true,
            object(json!({"query":{"type":"string","minLength":1,"maxLength":500},"imdb_kind":kind}), &["query"])),
        ("moviepilot_subscriptions", "List saved active subscriptions, including their enabled/paused state. Uses offset/limit pagination.", true, page.clone()),
        ("moviepilot_downloads", "Read persisted downloader tasks and monitor status. Does not force network reconciliation. Uses offset/limit pagination.", true, page.clone()),
        ("moviepilot_library", "Read identified local library items, including filesystem paths. Uses offset/limit pagination.", true, page.clone()),
        ("moviepilot_jobs", "Read durable jobs and their states, newest first. Uses offset/limit pagination.", true, page.clone()),
        ("moviepilot_workflows", "List workflow IDs, names and action counts; private action inputs are excluded. Uses offset/limit pagination.", true, page),
        ("moviepilot_start_subscription_search", "Queue a saved enabled subscription's search using its current policy. Existing in-progress searches are reused. May submit downloads through that policy.", false,
            object(json!({"subscription_id":id}), &["subscription_id"])),
        ("moviepilot_start_workflow", "Start a saved workflow. Its configured actions may download, organize, invoke extensions or notify external services. Uses the existing workflow journal and recovery rules.", false,
            object(json!({"workflow_id":id}), &["workflow_id"])),
        ("moviepilot_submit_download", "Submit a release ID obtained from a recent resource search. Uses the downloader journal and duplicate protection. Optional media_id and media_kind must be supplied together; metadata resolves through TMDB. download_directory refers to the downloader host.", false,
            object(json!({"release_id":{"type":"string","minLength":1,"maxLength":128},"media_id":{"type":"integer","minimum":1,"maximum":4294967295u64},"media_kind":kind,"download_directory":{"type":"string","minLength":1,"maxLength":4096}}), &["release_id"])),
        ("moviepilot_control_download", "Pause, resume, or recheck a torrent on the selected downloader.", false,
            object(json!({"hash":{"type":"string","minLength":1,"maxLength":128},"action":{"type":"string","enum":["pause","resume","recheck"]}}), &["hash","action"])),
        ("moviepilot_cancel_job", "Request cancellation of a cancellable application job. Completed external effects remain journaled.", false,
            object(json!({"id":id}), &["id"])),
    ];
    entries
        .into_iter()
        .map(|(name, description, read_only, input_schema)| ServiceTool {
            name: name.into(),
            description: description.into(),
            read_only,
            input_schema,
        })
        .chain(
            crate::operations::catalog()
                .iter()
                .filter(|operation| operation.mcp_exposed)
                .map(|operation| ServiceTool {
                    name: format!("mpc_{}", operation.name),
                    description: operation.description.clone(),
                    read_only: operation.read_only,
                    input_schema: operation.input_schema.clone(),
                }),
        )
        .collect()
}
