use super::{
    auth::{
        account_context, api_error, forbidden, json_content_type, server_context, unauthorized,
    },
    transport::Transport,
};
use crate::{
    accounts::{Access, Accounts, Principal, Role},
    control::Response as ControlResponse,
    db::run_blocking,
    AppError, Engine, Result,
};
use axum::{
    body::to_bytes,
    extract::{Path, Request, State},
    http::{header::CACHE_CONTROL, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use chrono::TimeDelta;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{sync::Arc, time::Duration};
use tokio::sync::Semaphore;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credentials {
    username: String,
    password: String,
}

impl Drop for Credentials {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    username: String,
    password: String,
    role: Role,
}

impl Drop for Create {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    role: Role,
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Issue {
    access: Access,
    days: u16,
}

fn response<T: Serialize>(result: Result<T>) -> Response {
    let result = result.and_then(|value| serde_json::to_value(value).map_err(AppError::from));
    let mut response = match result {
        Ok(value) => {
            let value = if value.is_null() {
                serde_json::json!({})
            } else {
                value
            };
            Json(ControlResponse::from_result(Ok(value))).into_response()
        }
        Err(error) => {
            let status = match error.code.as_str() {
                "invalid_login" => StatusCode::UNAUTHORIZED,
                "forbidden" => StatusCode::FORBIDDEN,
                "account_unknown" => StatusCode::NOT_FOUND,
                "last_super_admin" | "username_exists" => StatusCode::CONFLICT,
                "database" | "database_conflict" | "token_generation" | "password_hash" => {
                    StatusCode::SERVICE_UNAVAILABLE
                }
                _ => StatusCode::BAD_REQUEST,
            };
            api_error(status, &error.code, &error.message)
        }
    };
    response
        .headers_mut()
        .insert(CACHE_CONTROL, "no-store".parse().expect("static header"));
    response
}

async fn json<T: DeserializeOwned>(request: Request) -> std::result::Result<T, Box<Response>> {
    if request.uri().query().is_some() || !json_content_type(request.headers()) {
        return Err(Box::new(api_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "remote_content_type",
            "Send an application/json request with no query.",
        )));
    }
    let bytes = tokio::time::timeout(
        Duration::from_secs(5),
        to_bytes(request.into_body(), 128 * 1024),
    )
    .await
    .map_err(|_| {
        Box::new(api_error(
            StatusCode::REQUEST_TIMEOUT,
            "remote_timeout",
            "The request body did not arrive in time.",
        ))
    })?
    .map_err(|_| {
        Box::new(api_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "remote_input_limit",
            "The request body exceeds the size limit.",
        ))
    })?;
    // Own a mutable buffer so the form data can be cleared after parsing.
    let bytes = Zeroizing::new(
        bytes
            .try_into_mut()
            .map_or_else(|bytes| bytes.to_vec(), Vec::from),
    );
    serde_json::from_slice(&bytes).map_err(|_| {
        Box::new(api_error(
            StatusCode::BAD_REQUEST,
            "remote_arguments",
            "The request body does not match the expected fields.",
        ))
    })
}

pub(super) async fn login(State(state): State<Transport>, request: Request) -> Response {
    let (engine, _) = match server_context(&state, request.headers()) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let credentials: Credentials = match json(request).await {
        Ok(credentials) => credentials,
        Err(response) => return *response,
    };
    if credentials.username.len() > 128 || credentials.password.len() > 1024 {
        return unauthorized();
    }
    let name = state
        .login_names
        .get_with(credentials.username.to_lowercase(), || {
            Arc::new(Semaphore::new(1))
        });
    let (Ok(_attempt), Ok(_concurrency)) = (name.try_acquire(), state.login_requests.try_acquire())
    else {
        return api_error(
            StatusCode::TOO_MANY_REQUESTS,
            "login_busy",
            "Wait before making another sign-in attempt.",
        );
    };
    let result = run_blocking(move || {
        let accounts = Accounts::new(&engine.db);
        let account = accounts.authenticate(&credentials.username, &credentials.password)?;
        accounts.issue_token(account.id, Access::Desktop, TimeDelta::hours(24))
    })
    .await;
    if result
        .as_ref()
        .is_err_and(|error| error.code == "invalid_login")
    {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    response(result)
}

async fn desktop(
    state: &Transport,
    headers: &HeaderMap,
) -> std::result::Result<(Arc<Engine>, Principal), Box<Response>> {
    let (engine, principal) = account_context(state, headers).await?;
    if principal.token.access != Access::Desktop {
        return Err(Box::new(forbidden()));
    }
    Ok((engine, principal))
}

async fn administrator(
    state: &Transport,
    headers: &HeaderMap,
) -> std::result::Result<Arc<Engine>, Box<Response>> {
    let (engine, principal) = desktop(state, headers).await?;
    if principal.account.role != Role::SuperAdmin {
        return Err(Box::new(forbidden()));
    }
    Ok(engine)
}

pub(super) async fn session(State(state): State<Transport>, headers: HeaderMap) -> Response {
    match desktop(&state, &headers).await {
        Ok((_, principal)) => response(Ok(principal.account)),
        Err(response) => *response,
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum NotificationRequest {
    Poll {},
    Confirm { id: Uuid, shown: bool },
}

pub(super) async fn notifications(State(state): State<Transport>, request: Request) -> Response {
    let headers = request.headers().clone();
    let (engine, principal) = match desktop(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return *error,
    };
    if !matches!(principal.account.role, Role::SuperAdmin | Role::Admin) {
        return forbidden();
    }
    let session = Some(principal.token.id);
    match json(request).await {
        Err(error) => *error,
        Ok(NotificationRequest::Confirm { id, shown }) => response(
            engine
                .desktop_notifications
                .confirm(&id.to_string(), shown, session),
        ),
        Ok(NotificationRequest::Poll {}) => {
            let Ok(_permit) = state.notification_requests.try_acquire() else {
                return api_error(
                    StatusCode::TOO_MANY_REQUESTS,
                    "remote_busy",
                    "Too many desktop polls are running.",
                );
            };
            let result = engine.desktop_notifications.next(session).await;
            // A session can expire or lose privileges while the long poll is waiting.
            if matches!(result, Ok(Some(_))) {
                match desktop(&state, &headers).await {
                    Ok((_, current))
                        if matches!(current.account.role, Role::SuperAdmin | Role::Admin) => {}
                    Ok(_) => return forbidden(),
                    Err(error) => return *error,
                }
            }
            response(result.map(|notification| serde_json::json!({"notification":notification})))
        }
    }
}

pub(super) async fn logout(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, principal) = match desktop(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return *response,
    };
    response(
        run_blocking(move || {
            Accounts::new(&engine.db).revoke_token(principal.account.id, principal.token.id)
        })
        .await,
    )
}

pub(super) async fn list(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let engine = match administrator(&state, &headers).await {
        Ok(engine) => engine,
        Err(response) => return *response,
    };
    response(run_blocking(move || Accounts::new(&engine.db).list()).await)
}

pub(super) async fn create(State(state): State<Transport>, request: Request) -> Response {
    let engine = match administrator(&state, request.headers()).await {
        Ok(engine) => engine,
        Err(response) => return *response,
    };
    let create: Create = match json(request).await {
        Ok(create) => create,
        Err(response) => return *response,
    };
    response(
        run_blocking(move || {
            Accounts::new(&engine.db).create(&create.username, &create.password, create.role)
        })
        .await,
    )
}

pub(super) async fn set_access(
    State(state): State<Transport>,
    Path(id): Path<Uuid>,
    request: Request,
) -> Response {
    let engine = match administrator(&state, request.headers()).await {
        Ok(engine) => engine,
        Err(response) => return *response,
    };
    let update: Update = match json(request).await {
        Ok(update) => update,
        Err(response) => return *response,
    };
    response(
        run_blocking(move || Accounts::new(&engine.db).set_access(id, update.role, update.enabled))
            .await,
    )
}

pub(super) async fn list_tokens(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, principal) = match desktop(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return *response,
    };
    response(run_blocking(move || Accounts::new(&engine.db).tokens(principal.account.id)).await)
}

pub(super) async fn issue_token(State(state): State<Transport>, request: Request) -> Response {
    let (engine, principal) = match desktop(&state, request.headers()).await {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let issue: Issue = match json(request).await {
        Ok(issue) => issue,
        Err(response) => return *response,
    };
    if issue.access == Access::Desktop {
        return forbidden();
    }
    response(
        run_blocking(move || {
            Accounts::new(&engine.db).issue_token(
                principal.account.id,
                issue.access,
                TimeDelta::days(issue.days.into()),
            )
        })
        .await,
    )
}

pub(super) async fn revoke_token(
    State(state): State<Transport>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
) -> Response {
    let (engine, principal) = match desktop(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return *response,
    };
    response(
        run_blocking(move || Accounts::new(&engine.db).revoke_token(principal.account.id, id))
            .await,
    )
}
