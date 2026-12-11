use super::DirectSite;
use crate::{
    metadata::bounded_bytes,
    models::{Site, SiteKind},
    providers::{checked, SiteProvider},
    AppError, Engine, Result,
};
use reqwest::{
    cookie::{CookieStore, Jar},
    header, Client, Response, Url,
};
use scraper::{Html, Selector};
use std::{sync::Arc, time::Duration};

fn sign_in_error() -> AppError {
    AppError::new("site_login", "The site could not confirm sign-in. Check the credentials or sign in through the browser window.")
}

fn same_origin(base: &Url, current: &Url, path: &str) -> Result<Url> {
    let next = current.join(path).map_err(|_| sign_in_error())?;
    if next.origin() != base.origin() || !next.username().is_empty() || next.password().is_some() {
        return Err(sign_in_error());
    }
    Ok(next)
}

async fn get_page(client: &Client, base: &Url, mut url: Url) -> Result<(Url, Response)> {
    for _ in 0..5 {
        let response = client
            .get(url.clone())
            .send()
            .await
            .map_err(|_| sign_in_error())?;
        if !response.status().is_redirection() || response.status().as_u16() == 304 {
            return Ok((url, checked(response).await.map_err(|_| sign_in_error())?));
        }
        let location = response
            .headers()
            .get(header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .ok_or_else(sign_in_error)?;
        url = same_origin(base, &url, location)?;
    }
    Err(sign_in_error())
}

fn login_form(
    body: &str,
    base: &Url,
    page: &Url,
    username: &str,
    password: &str,
    code: Option<&str>,
) -> Result<(Url, Vec<(String, String)>)> {
    let form_selector = Selector::parse("form[method]").map_err(|_| sign_in_error())?;
    let input_selector = Selector::parse("input[name]").map_err(|_| sign_in_error())?;
    let page_html = Html::parse_document(body);
    for form in page_html.select(&form_selector) {
        let value = form.value();
        if !value
            .attr("method")
            .is_some_and(|method| method.eq_ignore_ascii_case("post"))
        {
            continue;
        }
        let mut user = false;
        let mut pass = false;
        let mut fields = Vec::new();
        for input in form.select(&input_selector).take(64) {
            let input = input.value();
            let name = input.attr("name").unwrap_or_default();
            if input.attr("disabled").is_some() || name.len() > 128 {
                continue;
            }
            let field = match (name, input.attr("type").unwrap_or("text")) {
                ("username", "text" | "email") => {
                    user = true;
                    username
                }
                ("password", "password") => {
                    pass = true;
                    password
                }
                ("otp" | "2fa" | "two_step_code" | "totp", "text" | "number" | "tel") => {
                    code.unwrap_or_default()
                }
                (_, "hidden") if name != "username" && name != "password" => {
                    input.attr("value").unwrap_or_default()
                }
                _ => continue,
            };
            if field.len() > 2048 {
                return Err(sign_in_error());
            }
            fields.push((name.to_owned(), field.to_owned()));
        }
        if user && pass {
            let action = same_origin(base, page, value.attr("action").unwrap_or_default())?;
            return Ok((action, fields));
        }
    }
    Err(sign_in_error())
}

impl Engine {
    pub(crate) async fn login_site(
        &self,
        site: Site,
        username: &str,
        password: &str,
        code: Option<&str>,
    ) -> Result<()> {
        if site.config.kind != SiteKind::NexusPhp
            || [username, password].into_iter().any(|value| {
                value.is_empty() || value.len() > 1024 || value.chars().any(char::is_control)
            })
            || code.is_some_and(|value| {
                value.len() > 16 || !value.bytes().all(|byte| byte.is_ascii_digit())
            })
        {
            return Err(sign_in_error());
        }
        let base = Url::parse(&format!("{}/", site.config.url.trim_end_matches('/')))
            .map_err(|_| sign_in_error())?;
        if base.scheme() != "https" || base.host_str().is_none() {
            return Err(sign_in_error());
        }
        let jar = Arc::new(Jar::default());
        let user_agent = if site.config.user_agent.is_empty() {
            "MoviePilot-Desktop/0.1"
        } else {
            &site.config.user_agent
        };
        let client = Client::builder()
            .cookie_provider(jar.clone())
            .user_agent(user_agent)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(u64::from(site.config.timeout_seconds)))
            .build()
            .map_err(|_| sign_in_error())?;
        let entry = same_origin(&base, &base, "login.php")?;
        let (page, response) = get_page(&client, &base, entry).await?;
        let bytes = bounded_bytes(response, 512 * 1024)
            .await
            .map_err(|_| sign_in_error())?;
        let (action, fields) = login_form(
            &String::from_utf8_lossy(&bytes),
            &base,
            &page,
            username,
            password,
            code,
        )?;
        let response = client
            .post(action.clone())
            .header(header::REFERER, page.as_str())
            .form(&fields)
            .send()
            .await
            .map_err(|_| sign_in_error())?;
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get(header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or_else(sign_in_error)?;
            let next = same_origin(&base, &action, location)?;
            get_page(&client, &base, next).await?;
        } else {
            checked(response).await.map_err(|_| sign_in_error())?;
        }
        let listing = same_origin(&base, &base, "torrents.php")?;
        let cookie_header = jar.cookies(&listing).ok_or_else(sign_in_error)?;
        let cookie = cookie_header.to_str().map_err(|_| sign_in_error())?;
        DirectSite::new(site.config.clone(), Some(cookie.to_owned()))?
            .search_page("", 0)
            .await
            .map_err(|_| sign_in_error())?;
        self.save_site_cookie(&site.config.id, &site.revision, cookie, None)?;
        Ok(())
    }
}
