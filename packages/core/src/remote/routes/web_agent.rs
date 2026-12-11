use super::{api_error, route_api_context, Transport};
use crate::{
    agent::{
        audio::{audio_format, MAX_AUDIO_BYTES},
        AgentState, MAX_WEB_MESSAGE_BYTES,
    },
    db::run_blocking,
    AppError, Result,
};
use axum::{
    body::{to_bytes, Body, Bytes},
    extract::{FromRequest, Multipart, Path, Query, Request, State},
    http::{header, HeaderMap, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    Json,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use std::{convert::Infallible, time::Duration};
use tokio::sync::mpsc;

const SESSION_PREFIX: &str = "compat-web-";
const FILE_ROUTE: &str = "message/agent/file/";

#[derive(Clone)]
pub(crate) struct Attachment {
    pub bytes: Bytes,
    mime: &'static str,
    name: String,
    session: String,
}

pub(super) async fn upload(State(state): State<Transport>, request: Request<Body>) -> Response {
    if let Err(response) = route_api_context(&state, request.headers()) {
        return *response;
    }
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = tokio::time::timeout(Duration::from_secs(15), read_attachment(request)).await;
    let attachment = match result {
        Ok(Ok(attachment)) => attachment,
        Ok(Err(error)) => {
            return api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                &error.code,
                &error.message,
            )
        }
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let id = crate::service::id();
    let path = format!("{FILE_ROUTE}{id}");
    let kind = match attachment.mime.split_once('/') {
        Some((kind @ ("image" | "audio"), _)) => kind,
        _ => "file",
    };
    let info = json!({"kind": kind, "name": attachment.name, "mime_type": attachment.mime,
        "size": attachment.bytes.len(), "ref": path, "url": path, "download_url": path, "status": "ready"});
    state.web_attachments.insert(id, attachment);
    success(info)
}

async fn read_attachment(request: Request<Body>) -> Result<Attachment> {
    let invalid = || {
        AppError::new(
            "agent_attachments",
            "Upload one JPEG, PNG, supported audio or UTF-8 text file with its session ID.",
        )
    };
    let mut form = Multipart::from_request(request, &())
        .await
        .map_err(|_| invalid())?;
    let mut session = None;
    let mut file = None;
    while let Some(mut field) = form.next_field().await.map_err(|_| invalid())? {
        match field.name() {
            Some("session_id") if session.is_none() => {
                let mut value = Vec::new();
                while let Some(chunk) = field.chunk().await.map_err(|_| invalid())? {
                    if value.len() + chunk.len() > 128 {
                        return Err(invalid());
                    }
                    value.extend_from_slice(&chunk);
                }
                session = Some(saved_session_id(
                    std::str::from_utf8(&value)
                        .map_err(|_| invalid())?
                        .to_owned(),
                )?);
            }
            Some("file") if file.is_none() => {
                let name: String = field
                    .file_name()
                    .unwrap_or("attachment")
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or("attachment")
                    .chars()
                    .filter(|character| !character.is_control())
                    .take(128)
                    .collect();
                let mut data = Vec::new();
                while let Some(chunk) = field.chunk().await.map_err(|_| invalid())? {
                    if data.len() + chunk.len() > MAX_AUDIO_BYTES {
                        return Err(invalid());
                    }
                    data.extend_from_slice(&chunk);
                }
                let mime = match image::guess_format(&data) {
                    Ok(image::ImageFormat::Jpeg) if data.len() <= MAX_WEB_MESSAGE_BYTES * 3 / 4 => {
                        "image/jpeg"
                    }
                    Ok(image::ImageFormat::Png) if data.len() <= MAX_WEB_MESSAGE_BYTES * 3 / 4 => {
                        "image/png"
                    }
                    _ if data.len() <= 12 * 1024
                        && std::path::Path::new(&name)
                            .extension()
                            .and_then(|suffix| suffix.to_str())
                            .is_some_and(|suffix| {
                                matches!(
                                    suffix.to_ascii_lowercase().as_str(),
                                    "txt" | "md" | "csv" | "json" | "yaml" | "yml" | "log"
                                )
                            })
                        && std::str::from_utf8(&data).is_ok_and(|text| {
                            !text.trim().is_empty()
                                && text.chars().all(|character| {
                                    !character.is_control()
                                        || matches!(character, '\n' | '\r' | '\t')
                                })
                        }) =>
                    {
                        "text/plain"
                    }
                    _ => audio_format(&data)
                        .map(|(_, mime)| mime)
                        .ok_or_else(invalid)?,
                };
                file = Some((name, Bytes::from(data), mime));
            }
            _ => return Err(invalid()),
        }
    }
    let (name, bytes, mime) = file.ok_or_else(invalid)?;
    Ok(Attachment {
        bytes,
        mime,
        name,
        session: session.ok_or_else(invalid)?,
    })
}

pub(super) async fn file(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = route_api_context(&state, &headers) {
        return *response;
    }
    let Some(attachment) = state.web_attachments.get(&id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    (
        [
            (header::CONTENT_TYPE, attachment.mime),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        attachment.bytes,
    )
        .into_response()
}

#[derive(Deserialize)]
struct Message {
    #[serde(default)]
    text: String,
    session_id: Option<String>,
    #[serde(default)]
    images: Vec<String>,
    #[serde(default)]
    audio_refs: Vec<String>,
    #[serde(default)]
    files: Vec<FileReference>,
    choice_selection: Option<Value>,
}

#[derive(Deserialize)]
struct FileReference {
    #[serde(rename = "ref")]
    reference: String,
}

#[derive(Deserialize)]
pub(super) struct ChoiceCallback {
    session_id: String,
    callback_data: String,
}

pub(super) async fn callback(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(input): Json<ChoiceCallback>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let id = match session_id(Some(input.session_id)) {
        Ok(id) => id,
        Err(error) => return failure(error),
    };
    let result = run_blocking(move || {
        let session = engine.agent_session(&format!("compat-{id}"))?;
        crate::agent::choice::Choice::pending(&session)
            .and_then(|choice| choice.resolve(&input.callback_data, &id))
            .ok_or_else(|| {
                AppError::new(
                    "agent_choice",
                    "This choice expired. Ask the assistant again.",
                )
            })
    })
    .await;
    match result {
        Ok(data) => success(data),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

fn attachment(state: &Transport, reference: &str, session: &str) -> Result<Attachment> {
    reference
        .strip_prefix(FILE_ROUTE)
        .and_then(|id| state.web_attachments.get(id))
        .filter(|file| file.session == session)
        .ok_or_else(|| {
            AppError::new(
                "agent_attachments",
                "Upload the attachment again in this conversation.",
            )
        })
}

fn session_id(value: Option<String>) -> Result<String> {
    let value = value
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| format!("web-{}", crate::service::id()));
    if value.len() > 128
        || !value.starts_with("web-")
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(AppError::new(
            "agent_validation",
            "Choose a valid Web assistant session ID.",
        ));
    }
    Ok(value)
}

fn saved_session_id(value: String) -> Result<String> {
    if value.is_empty() {
        return Err(AppError::new(
            "agent_validation",
            "Choose a Web assistant session.",
        ));
    }
    let value = session_id(Some(value))?;
    Ok(format!("compat-{value}"))
}

fn success(data: Value) -> Response {
    Json(json!({"success": true, "message": null, "data": data})).into_response()
}

fn failure(error: AppError) -> Response {
    Json(json!({"success": false, "message": error.message, "data": null})).into_response()
}

const COMMANDS: &[(&str, &str, &str, &str)] = &[
    ("/session_status", "会话状态", "智能体", ""),
    ("/clear_cache", "清理缓存", "管理", ""),
    ("/downloading", "正在下载", "管理", ""),
    ("/mediaserver_sync", "同步媒体服务器", "管理", "scheduler"),
    ("/stop_agent", "停止推理", "管理", ""),
    ("/transfer", "下载文件整理", "管理", "scheduler"),
    ("/version", "当前版本", "管理", ""),
    ("/cookiecloud", "同步站点", "站点", "scheduler"),
];

pub(super) async fn commands(State(state): State<Transport>, headers: HeaderMap) -> Response {
    if let Err(response) = route_api_context(&state, &headers) {
        return *response;
    }
    success(json!(COMMANDS
        .iter()
        .map(|(command, description, category, kind)| {
            json!({"command": command, "description": description, "category": category,
            "type": kind, "pid": null})
        })
        .collect::<Vec<_>>()))
}

#[derive(Deserialize)]
pub(super) struct CommandRequest {
    command: String,
    session_id: Option<String>,
}

pub(super) async fn run_command(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(request): Json<CommandRequest>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let command = request.command.trim();
    let command = if command.starts_with('/') {
        command.to_owned()
    } else {
        format!("/{command}")
    };
    let id = match request.session_id.map(saved_session_id).transpose() {
        Ok(id) => id,
        Err(error) => return failure(error),
    };
    match dispatch_command(&engine, &command, id.as_deref()).await {
        Ok(data) => {
            Json(json!({"success": true, "message": data["message"], "data": data})).into_response()
        }
        Err(error) => failure(error),
    }
}

async fn dispatch_command(
    engine: &Arc<crate::Engine>,
    command: &str,
    session_id: Option<&str>,
) -> Result<Value> {
    let (_, description, _, _) = COMMANDS
        .iter()
        .find(|(name, _, _, _)| *name == command)
        .ok_or_else(|| AppError::new("agent_command", "Choose an available assistant command."))?;
    let message = match command {
        "/downloading" => {
            let downloaders = super::route_downloaders(engine)?;
            let mut rows = Vec::new();
            for (id, name, _) in downloaders {
                let items = engine.downloads_on(Some(&id)).await?;
                rows.extend(
                    items
                        .into_iter()
                        .filter(|item| item.progress < 1.0 && item.speed > 0.0)
                        .map(|item| {
                            format!("{} · {} {:.1}%", name, item.name, item.progress * 100.0)
                        }),
                );
            }
            if rows.is_empty() {
                "没有正在下载的任务！".to_owned()
            } else {
                format!(
                    "共 {} 个任务正在下载：\n{}",
                    rows.len(),
                    rows.into_iter().take(30).collect::<Vec<_>>().join("\n")
                )
            }
        }
        "/stop_agent" | "/session_status" => {
            let session = session_id.map(|id| engine.agent_session(id)).transpose();
            let session = match session {
                Ok(session) => session,
                Err(error) if error.code == "agent_missing" => None,
                Err(error) => return Err(error),
            };
            match session {
                None => "您当前没有活跃的智能体会话".to_owned(),
                Some(session) if command == "/stop_agent" => {
                    let (_, stopped) = engine.stop_current_agent_session(&session.id, None)?;
                    if stopped {
                        "已停止推理".into()
                    } else {
                        "当前没有正在执行的推理".into()
                    }
                }
                Some(session) => {
                    let state = if session.state == AgentState::Running {
                        "正在推理"
                    } else {
                        "等待消息"
                    };
                    format!("{} · {} 条消息", state, session.messages.len())
                }
            }
        }
        "/clear_cache" => {
            engine.clear_memory_cache();
            "缓存已清理".to_owned()
        }
        "/version" => format!("MoviePilot {}", env!("CARGO_PKG_VERSION")),
        "/cookiecloud" => {
            engine.start_cookiecloud(true)?;
            "站点同步已启动".to_owned()
        }
        "/mediaserver_sync" => {
            engine.start_all_server_library_sync()?;
            "媒体服务器同步已启动".to_owned()
        }
        "/transfer" => {
            engine.schedule_postprocessing()?;
            "已检查待整理的下载".to_owned()
        }
        _ => unreachable!(),
    };
    Ok(json!({"command": command, "command_desc": description, "message": message}))
}

#[derive(Deserialize)]
pub(super) struct SessionPage {
    page: Option<u32>,
    count: Option<u32>,
}

pub(super) async fn sessions(
    State(state): State<Transport>,
    Query(query): Query<SessionPage>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = run_blocking(move || {
        engine.agent_sessions_matching(
            query.page.unwrap_or(1),
            query.count.unwrap_or(30),
            SESSION_PREFIX,
        )
    })
    .await;
    match result {
        Ok(page) => success(json!(page.items.into_iter().map(|session| {
            let id = session.id.strip_prefix("compat-").unwrap_or(&session.id);
            json!({"session_id": id, "client_session_id": id, "channel": "web", "title": session.title,
                "message_count": session.message_count, "updated_at": session.updated_at})
        }).collect::<Vec<_>>())),
        Err(error) => failure(error),
    }
}

pub(super) async fn detail(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    session_operation(state, headers, id, |engine, id| {
        let (session, mut messages, offset) = engine.web_agent_display(&id)?;
        let session_id = id.strip_prefix("compat-").unwrap_or(&id);
        let is_processing = session.state == AgentState::Running;
        messages.extend(session.messages.iter().skip(offset).map(|message| {
            let created = chrono::DateTime::parse_from_rfc3339(&message.created_at)
                .map(|time| time.timestamp_millis()).unwrap_or_default();
            let status = if message.incomplete && is_processing { "streaming" } else { "done" };
            let mut display = json!({"id": message.id, "role": message.role, "content": message.text,
                "createdAt": created, "status": status});
            if let Some(choice) = crate::agent::choice::Choice::from_message(message) {
                let mut choice = choice.display();
                choice["status"] = json!(if session.messages.last().is_some_and(|last| last.id == message.id)
                    && crate::agent::choice::Choice::pending(&session).is_some() { "pending" } else { "expired" });
                display["choices"] = json!([choice]);
            }
            display
        }));
        Ok(json!({
            "session_id": session_id, "client_session_id": session_id, "channel": "web",
            "title": session.title, "message_count": messages.len(), "updated_at": session.updated_at,
            "is_processing": is_processing, "messages": messages
        }))
    }).await
}

#[derive(Deserialize)]
pub(super) struct DisplaySnapshot {
    #[serde(default)]
    messages: Vec<Value>,
}

pub(super) async fn save_display(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(snapshot): Json<DisplaySnapshot>,
) -> Response {
    session_operation(state, headers, id, |engine, id| {
        if snapshot.messages.len() > 100
            || snapshot.messages.iter().any(|message| {
                !message["id"].as_str().is_some_and(|id| !id.is_empty())
                    || !matches!(message["role"].as_str(), Some("user" | "assistant"))
                    || !message["createdAt"].is_number()
            })
        {
            return Err(AppError::new(
                "agent_validation",
                "Send valid display messages.",
            ));
        }
        let count = snapshot.messages.len();
        let session = engine.save_web_agent_display(&id, snapshot.messages)?;
        let id = id.strip_prefix("compat-").unwrap_or(&id);
        Ok(
            json!({"session_id": id, "client_session_id": id, "channel": "web",
            "title": session.title, "message_count": count, "updated_at": session.updated_at}),
        )
    })
    .await
}

pub(super) async fn remove(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    session_operation(state, headers, id, |engine, id| {
        let session = engine.agent_session(&id)?;
        engine.delete_agent_session(&id, &session.revision)?;
        Ok(Value::Null)
    })
    .await
}

pub(super) async fn stop(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    session_operation(state, headers, id, |engine, id| {
        let (_, stopped) = engine.stop_current_agent_session(&id, None)?;
        Ok(json!({"stopped": stopped}))
    })
    .await
}

async fn session_operation(
    state: Transport,
    headers: HeaderMap,
    id: String,
    operation: impl FnOnce(&crate::Engine, String) -> Result<Value> + Send + 'static,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    match run_blocking(move || operation(&engine, saved_session_id(id)?)).await {
        Ok(data) => success(data),
        Err(error) => failure(error),
    }
}

pub(super) async fn stream(State(state): State<Transport>, request: Request<Body>) -> Response {
    let (engine, _) = match route_api_context(&state, request.headers()) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(permit) = state.api_requests.clone().try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let bytes = match tokio::time::timeout(
        Duration::from_secs(5),
        to_bytes(request.into_body(), crate::agent::MAX_WEB_MESSAGE_BYTES),
    )
    .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let Ok(message) = serde_json::from_slice::<Message>(&bytes) else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "agent_validation",
            "Send a valid assistant message.",
        );
    };
    if message.files.len() > 4
        || message.audio_refs.len() > 4
        || message.images.len() > 4
        || (message.choice_selection.is_some()
            && !(message.files.is_empty()
                && message.images.is_empty()
                && message.audio_refs.is_empty()))
    {
        return api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "agent_attachments",
            "Send text, images or voice recordings.",
        );
    }
    let client_id = match session_id(message.session_id) {
        Ok(id) => id,
        Err(error) => return api_error(StatusCode::BAD_REQUEST, &error.code, &error.message),
    };
    let id = format!("compat-{client_id}");
    if message.choice_selection.is_none()
        && message.files.is_empty()
        && message.images.is_empty()
        && message.audio_refs.is_empty()
    {
        let command = message.text.trim();
        if command.starts_with('/') && !command.starts_with("//") {
            let reply = dispatch_command(&engine, command, Some(&id)).await;
            let events = match reply {
                Ok(reply) => vec![
                    json!({"type": "start", "session_id": client_id}),
                    json!({"type": "delta", "content": reply["message"]}),
                    json!({"type": "done", "session_id": client_id}),
                ],
                Err(error) => {
                    vec![json!({"type": "error", "message": error.message, "code": error.code})]
                }
            };
            return Sse::new(futures_util::stream::iter(
                events.into_iter().map(sse_event),
            ))
            .into_response();
        }
    }
    let result = async {
        if let Some(selection) = &message.choice_selection {
            return engine.send_web_agent_choice(&id, &message.text, selection);
        }
        let mut images = message.images;
        let mut prompt = message.text;
        for input in message.files {
            let file = attachment(&state, &input.reference, &id)?;
            if file.mime == "text/plain" {
                let text = std::str::from_utf8(&file.bytes)
                    .map_err(|_| AppError::new("agent_attachments", "Choose a UTF-8 text file."))?;
                prompt.push_str(&format!(
                    "\n\nAttached file {}\n{}",
                    file.name,
                    text.replace("\r\n", "\n").replace('\r', "\n")
                ));
                continue;
            }
            if !file.mime.starts_with("image/") {
                return Err(AppError::new(
                    "agent_attachments",
                    "Choose a JPEG or PNG image.",
                ));
            }
            let image = format!("data:{};base64,{}", file.mime, STANDARD.encode(&file.bytes));
            if !images.contains(&image) {
                images.push(image);
            }
        }
        if !message.audio_refs.is_empty() {
            let session = engine.inbound_agent_session(&id, "Web")?;
            for reference in message.audio_refs {
                let file = attachment(&state, &reference, &id)?;
                if !file.mime.starts_with("audio/") {
                    return Err(AppError::new(
                        "agent_audio_input",
                        "Choose a supported audio file.",
                    ));
                }
                let encoded = STANDARD.encode(&file.bytes);
                let transcript = engine
                    .transcribe_agent_audio(&session.provider_id, &encoded, None, None)
                    .await?;
                if !prompt.is_empty() {
                    prompt.push('\n');
                }
                prompt.push_str(&transcript);
            }
        }
        let images: Vec<_> = images.iter().map(String::as_str).collect();
        engine.send_web_agent_stream_message(&id, &prompt, &images)
    }
    .await;
    let session = match result {
        Ok(session) => session,
        Err(error) => {
            let status = if matches!(error.code.as_str(), "agent_busy" | "agent_changed") {
                StatusCode::CONFLICT
            } else {
                StatusCode::UNPROCESSABLE_ENTITY
            };
            return api_error(status, &error.code, &error.message);
        }
    };
    let Some(turn) = session.messages.last().map(|message| message.id.clone()) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let (sender, receiver) = mpsc::channel::<Value>(8);
    tokio::spawn(async move {
        let _permit = permit;
        if sender
            .send(json!({"type": "start", "session_id": client_id}))
            .await
            .is_err()
        {
            return;
        }
        let mut events = engine.events();
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(180);
        let mut previous = String::new();
        loop {
            let session = {
                let engine = engine.clone();
                let id = id.clone();
                run_blocking(move || engine.agent_session(&id)).await
            };
            let Ok(session) = session else {
                let _ = sender
                    .send(json!({"type": "error", "message": "Conversation is unavailable."}))
                    .await;
                return;
            };
            let Some(start) = session
                .messages
                .iter()
                .position(|message| message.id == turn)
            else {
                let _ = sender
                    .send(json!({"type": "error", "message": "Conversation changed."}))
                    .await;
                return;
            };
            let reply: String = session.messages[(start + 1)..]
                .iter()
                .take_while(|message| message.role != "user")
                .filter(|message| message.role == "assistant")
                .map(|message| message.text.as_str())
                .collect();
            if let Some(delta) = reply
                .strip_prefix(&previous)
                .filter(|delta| !delta.is_empty())
            {
                if sender
                    .send(json!({"type": "delta", "content": delta}))
                    .await
                    .is_err()
                {
                    return;
                }
            }
            previous = reply;
            let next_turn = session.messages[(start + 1)..]
                .iter()
                .any(|message| message.role == "user");
            if next_turn || session.state != AgentState::Running {
                if !next_turn {
                    if let Some(choice) = crate::agent::choice::Choice::pending(&session) {
                        if sender
                            .send(json!({"type": "choice", "choice": choice.display()}))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                }
                let event = if next_turn || session.state == AgentState::Completed {
                    json!({"type": "done", "session_id": client_id})
                } else {
                    json!({"type": "error", "message": "The assistant did not finish this reply.", "code": session.error_code})
                };
                let _ = sender.send(event).await;
                return;
            }
            tokio::select! {
                _ = sender.closed() => return,
                _ = tokio::time::sleep_until(deadline) => {
                    let _ = sender.send(json!({"type": "error", "message": "The assistant reply is still in progress."})).await;
                    return;
                }
                _ = tick.tick() => {}
                _ = events.recv() => {}
            }
        }
    });
    let stream = futures_util::stream::unfold(receiver, |mut receiver| async move {
        let payload = receiver.recv().await?;
        Some((sse_event(payload), receiver))
    });
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

fn sse_event(payload: Value) -> std::result::Result<Event, Infallible> {
    Ok(Event::default().data(payload.to_string()))
}
