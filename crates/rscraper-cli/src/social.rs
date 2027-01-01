//! Typed public and authenticated social-platform adapters.

mod indexed;
pub use indexed::WebPlatform;

use crate::context::AppContext;
use crate::cookies::{
    create_private_file_if_missing, ensure_private_directory, load_platform_cookies,
};
use crate::web::{self, ensure_success};
use reqwest::cookie::CookieStore;
use reqwest::header::{HeaderValue, ACCEPT, AUTHORIZATION, COOKIE, USER_AGENT};
use rscraper_core::{truncate_chars, Error, FetchHostRestriction, FetchRequest, FetchStep, Result};
use scraper::{ElementRef, Html, Selector};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use url::Url;

pub const MAX_SOCIAL_RESULTS: usize = 20;
const MAX_TEXT_CHARS: usize = 8_192;

#[derive(Debug, Clone, Serialize)]
pub struct RedditPost {
    pub title: String,
    pub url: Url,
    pub score: i64,
    pub author: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RedditResponse {
    pub query: String,
    pub count: usize,
    pub results: Vec<RedditPost>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BilibiliVideo {
    pub title: String,
    pub url: Url,
    pub author: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct BilibiliResponse {
    pub query: String,
    pub count: usize,
    pub results: Vec<BilibiliVideo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_warning: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TwitterPost {
    pub author: String,
    pub text: String,
    pub url: Url,
    pub published_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TwitterResponse {
    pub platform: &'static str,
    pub query: Option<String>,
    pub count: usize,
    pub results: Vec<TwitterPost>,
    pub content: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct XiaohongshuNote {
    pub id: String,
    pub title: String,
    pub author: String,
    pub url: Url,
}

#[derive(Debug, Clone, Serialize)]
pub struct XiaohongshuResponse {
    pub platform: &'static str,
    pub query: String,
    pub count: usize,
    pub results: Vec<XiaohongshuNote>,
    pub content: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LinkedinPerson {
    pub name: String,
    pub headline: String,
    pub url: Url,
}

#[derive(Debug, Clone, Serialize)]
pub struct LinkedinResponse {
    pub platform: &'static str,
    pub query: String,
    pub count: usize,
    pub results: Vec<LinkedinPerson>,
    pub content: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SetupResponse {
    pub platform: String,
    pub needs_login: &'static str,
    pub steps: Vec<String>,
    pub cookie_path: Option<PathBuf>,
}

#[derive(Deserialize)]
struct RedditWire {
    data: Option<RedditListing>,
}

#[derive(Deserialize)]
struct RedditListing {
    children: Option<Vec<RedditChild>>,
}

#[derive(Deserialize)]
struct RedditChild {
    data: Option<RedditPostWire>,
}

#[derive(Deserialize)]
struct RedditPostWire {
    #[serde(default)]
    title: String,
    #[serde(default)]
    permalink: String,
    #[serde(default)]
    score: i64,
    #[serde(default)]
    author: String,
    #[serde(default)]
    selftext: String,
}

#[derive(Deserialize)]
struct BilibiliWire {
    code: i64,
    data: Option<BilibiliData>,
}

#[derive(Deserialize)]
struct BilibiliData {
    result: Option<Vec<BilibiliItemWire>>,
}

#[derive(Deserialize)]
struct BilibiliItemWire {
    #[serde(default)]
    title: String,
    #[serde(default)]
    bvid: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    description: String,
}

#[derive(Deserialize)]
struct XiaohongshuState {
    search: XiaohongshuSearch,
}

#[derive(Deserialize)]
struct XiaohongshuSearch {
    #[serde(default)]
    notes: Vec<XiaohongshuNoteWire>,
}

#[derive(Deserialize)]
struct XiaohongshuNoteWire {
    id: String,
    title: String,
    #[serde(default)]
    author: String,
    url: String,
}

pub fn parse_reddit_response(bytes: &[u8], query: &str, limit: usize) -> Result<RedditResponse> {
    validate_query_count(query, limit)?;
    let wire: RedditWire =
        serde_json::from_slice(bytes).map_err(|error| json_error("reddit", error))?;
    let children = wire
        .data
        .and_then(|data| data.children)
        .ok_or(Error::UpstreamLayout { service: "reddit" })?;
    let raw_count = children.len();
    let base = Url::parse("https://www.reddit.com/").expect("static Reddit URL is valid");
    let results = children
        .into_iter()
        .filter_map(|child| {
            let item = child.data?;
            if item.title.trim().is_empty() || item.permalink.trim().is_empty() {
                return None;
            }
            let url = base
                .join(item.permalink.trim())
                .ok()
                .filter(|url| platform_url(url, &["reddit.com"]))?;
            Some(RedditPost {
                title: bounded(&item.title),
                url,
                score: item.score,
                author: bounded(&item.author),
                text: bounded(&item.selftext),
            })
        })
        .take(limit.min(MAX_SOCIAL_RESULTS))
        .collect::<Vec<_>>();
    if raw_count != 0 && results.is_empty() {
        return Err(Error::UpstreamLayout { service: "reddit" });
    }
    Ok(RedditResponse {
        query: query.trim().to_string(),
        count: results.len(),
        results,
    })
}

pub fn parse_bilibili_response(
    bytes: &[u8],
    query: &str,
    limit: usize,
) -> Result<BilibiliResponse> {
    validate_query_count(query, limit)?;
    let wire: BilibiliWire =
        serde_json::from_slice(bytes).map_err(|error| json_error("bilibili", error))?;
    if wire.code != 0 {
        return Err(Error::Parse {
            kind: "bilibili",
            message: "upstream returned a non-success result code".into(),
        });
    }
    let items = wire
        .data
        .and_then(|data| data.result)
        .ok_or(Error::UpstreamLayout {
            service: "bilibili",
        })?;
    let raw_count = items.len();
    let results = items
        .into_iter()
        .filter_map(|item| {
            let bvid = canonical_bvid(&item.bvid)?;
            let title = bounded(&strip_keyword_markup(&item.title));
            if title.is_empty() {
                return None;
            }
            let mut url = Url::parse("https://www.bilibili.com/video/")
                .expect("static Bilibili video URL is valid");
            url.path_segments_mut().ok()?.pop_if_empty().push(bvid);
            Some(BilibiliVideo {
                title,
                url,
                author: bounded(&item.author),
                description: bounded(&item.description),
            })
        })
        .take(limit.min(MAX_SOCIAL_RESULTS))
        .collect::<Vec<_>>();
    if raw_count != 0 && results.is_empty() {
        return Err(Error::UpstreamLayout {
            service: "bilibili",
        });
    }
    Ok(BilibiliResponse {
        query: query.trim().to_string(),
        count: results.len(),
        results,
        provider: None,
        fallback_warning: None,
    })
}

pub fn parse_twitter_response(html: &str, query: Option<&str>) -> Result<TwitterResponse> {
    reject_auth_page("twitter", html)?;
    let document = Html::parse_document(html);
    let article_selector = selector("article", "twitter")?;
    let text_selector = selector("[data-testid='tweetText']", "twitter")?;
    let author_selector = selector("[data-testid='User-Name']", "twitter")?;
    let status_selector = selector("a[href*='/status/']", "twitter")?;
    let time_selector = selector("time", "twitter")?;
    let base = Url::parse("https://x.com/").expect("static X URL is valid");
    let mut results = Vec::new();

    for article in document.select(&article_selector).take(MAX_SOCIAL_RESULTS) {
        let Some(text) = article.select(&text_selector).next().map(text_of) else {
            continue;
        };
        let Some(url) = article
            .select(&status_selector)
            .find_map(|anchor| anchor.value().attr("href"))
            .and_then(|href| base.join(href).ok())
            .filter(|url| platform_url(url, &["x.com", "twitter.com"]))
        else {
            continue;
        };
        let author = article
            .select(&author_selector)
            .next()
            .map(text_of)
            .unwrap_or_default();
        let published_at = article
            .select(&time_selector)
            .next()
            .and_then(|time| time.value().attr("datetime"))
            .map(str::to_string);
        results.push(TwitterPost {
            author,
            text,
            url,
            published_at,
        });
    }
    if results.is_empty() {
        return Err(Error::UpstreamLayout { service: "twitter" });
    }
    let content = results
        .iter()
        .map(|post| format!("{}\n{}\n{}", post.author, post.text, post.url))
        .collect::<Vec<_>>()
        .join("\n\n");
    Ok(TwitterResponse {
        platform: "twitter",
        query: query.map(str::to_string),
        count: results.len(),
        results,
        content,
    })
}

pub fn parse_xiaohongshu_response(html: &str, query: &str) -> Result<XiaohongshuResponse> {
    reject_auth_page("xiaohongshu", html)?;
    let document = Html::parse_document(html);
    let script_selector = selector("script#__INITIAL_STATE__", "xiaohongshu")?;
    let script = document
        .select(&script_selector)
        .next()
        .map(|script| script.text().collect::<String>())
        .ok_or(Error::UpstreamLayout {
            service: "xiaohongshu",
        })?;
    let state: XiaohongshuState =
        serde_json::from_str(&script).map_err(|error| json_error("xiaohongshu", error))?;
    let base = Url::parse("https://www.xiaohongshu.com/").expect("static Xiaohongshu URL is valid");
    let results = state
        .search
        .notes
        .into_iter()
        .filter_map(|note| {
            let url = base
                .join(&note.url)
                .ok()
                .filter(|url| platform_url(url, &["xiaohongshu.com"]))?;
            Some(XiaohongshuNote {
                id: bounded(&note.id),
                title: bounded(&note.title),
                author: bounded(&note.author),
                url,
            })
        })
        .take(MAX_SOCIAL_RESULTS)
        .collect::<Vec<_>>();
    if results.is_empty() {
        return Err(Error::UpstreamLayout {
            service: "xiaohongshu",
        });
    }
    let content = results
        .iter()
        .map(|note| format!("{} — {}\n{}", note.title, note.author, note.url))
        .collect::<Vec<_>>()
        .join("\n\n");
    Ok(XiaohongshuResponse {
        platform: "xiaohongshu",
        query: query.to_string(),
        count: results.len(),
        results,
        content,
    })
}

pub fn parse_linkedin_response(html: &str, query: &str) -> Result<LinkedinResponse> {
    reject_auth_page("linkedin", html)?;
    let document = Html::parse_document(html);
    let result_selector = selector(".reusable-search__result-container", "linkedin")?;
    let title_selector = selector(".entity-result__title-text a", "linkedin")?;
    let headline_selector = selector(".entity-result__primary-subtitle", "linkedin")?;
    let base = Url::parse("https://www.linkedin.com/").expect("static LinkedIn URL is valid");
    let mut results = Vec::new();
    for result in document.select(&result_selector).take(MAX_SOCIAL_RESULTS) {
        let Some(anchor) = result.select(&title_selector).next() else {
            continue;
        };
        let Some(url) = anchor
            .value()
            .attr("href")
            .and_then(|href| base.join(href).ok())
            .filter(|url| platform_url(url, &["linkedin.com"]))
        else {
            continue;
        };
        let headline = result
            .select(&headline_selector)
            .next()
            .map(text_of)
            .unwrap_or_default();
        results.push(LinkedinPerson {
            name: text_of(anchor),
            headline,
            url,
        });
    }
    if results.is_empty() {
        return Err(Error::UpstreamLayout {
            service: "linkedin",
        });
    }
    let content = results
        .iter()
        .map(|person| format!("{} — {}\n{}", person.name, person.headline, person.url))
        .collect::<Vec<_>>()
        .join("\n\n");
    Ok(LinkedinResponse {
        platform: "linkedin",
        query: query.to_string(),
        count: results.len(),
        results,
        content,
    })
}

pub async fn reddit(context: &AppContext, query: &str, count: usize) -> Result<RedditResponse> {
    validate_query_count(query, count)?;
    let token = std::env::var_os("RSCRAPER_REDDIT_ACCESS_TOKEN");
    let username = std::env::var_os("RSCRAPER_REDDIT_USERNAME");
    let request = reddit_request(
        &context.config_dir,
        query,
        count,
        token.as_deref(),
        username.as_deref(),
    )?;
    // Never forward OAuth credentials or fall back to an anonymous request.
    let page =
        if request.headers.contains_key(AUTHORIZATION) {
            match context.fetch.fetch_request_one_hop(request).await? {
                FetchStep::Response(page) => page,
                FetchStep::Redirect(_) => return Err(Error::Authentication(
                    "Reddit redirected the OAuth request. Check the access token and app approval."
                        .into(),
                )),
            }
        } else {
            context.fetch.fetch_request(request).await?
        };
    parse_reddit_page(page.status, &page.url, &page.html, query, count)
}

/// Search the public web index without reading Reddit credentials or opening posts.
pub async fn reddit_web(
    context: &AppContext,
    query: &str,
    count: usize,
) -> Result<web::SearchResponse> {
    WebPlatform::Reddit
        .search_with_endpoints(context, query, count, &web::SearchEndpoints::default())
        .await
}

// Decode at most one Bing link locally, then validate it like a direct result.
fn search_destination(url: Url) -> Option<Url> {
    use base64::{engine::general_purpose::URL_SAFE_PAD_INDIFFERENT, Engine as _};

    if url.host_str() != Some("www.bing.com") {
        return Some(url);
    }
    if !http_url(&url) || url.scheme() != "https" || url.port().is_some() || url.path() != "/ck/a" {
        return None;
    }
    let mut targets = url.query_pairs().filter(|(key, _)| key == "u");
    let (_, value) = targets.next()?;
    if targets.next().is_some() {
        return None;
    }
    let bytes = URL_SAFE_PAD_INDIFFERENT
        .decode(value.strip_prefix("a1")?)
        .ok()?;
    Url::parse(std::str::from_utf8(&bytes).ok()?).ok()
}

fn reddit_request(
    config_dir: &std::path::Path,
    query: &str,
    count: usize,
    token: Option<&std::ffi::OsStr>,
    username: Option<&std::ffi::OsStr>,
) -> Result<FetchRequest> {
    let app = format!(
        "{}:rscraper:{}",
        std::env::consts::OS,
        env!("CARGO_PKG_VERSION")
    );
    let mut request = match (token, username) {
        (None, None) => {
            let mut request = FetchRequest::request("https://www.reddit.com/search.json")?;
            request.headers.insert(
                USER_AGENT,
                HeaderValue::from_str(&app)
                    .expect("static application identifier is a valid header"),
            );
            let path = config_dir.join("reddit.cookies.txt");
            if path.try_exists()? {
                let origin = request.url.clone();
                attach_cookie(&mut request, &path, &origin)?;
            }
            request
        }
        (Some(token), Some(username)) => {
            let invalid = || {
                Error::InvalidInput(
                    "Invalid Reddit OAuth configuration. Run `rscraper setup reddit`.".into(),
                )
            };
            let token = token
                .to_str()
                .filter(|t| {
                    (1..=8192).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_graphic())
                })
                .ok_or_else(invalid)?;
            let username = username
                .to_str()
                .filter(|u| {
                    (1..=64).contains(&u.len())
                        && u.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                })
                .ok_or_else(invalid)?;
            let mut request = FetchRequest::request("https://oauth.reddit.com/search")?;
            let mut auth =
                HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| invalid())?;
            auth.set_sensitive(true);
            request.headers.insert(AUTHORIZATION, auth);
            request.headers.insert(
                USER_AGENT,
                HeaderValue::from_str(&format!("{app} (by /u/{username})"))
                    .map_err(|_| invalid())?,
            );
            request
        }
        _ => return Err(Error::InvalidInput(
            "Set both RSCRAPER_REDDIT_ACCESS_TOKEN and RSCRAPER_REDDIT_USERNAME for Reddit OAuth."
                .into(),
        )),
    };
    request
        .headers
        .insert(ACCEPT, HeaderValue::from_static("application/json"));
    request
        .url
        .query_pairs_mut()
        .append_pair("raw_json", "1")
        .append_pair("q", query.trim())
        .append_pair("limit", &count.to_string());
    Ok(request)
}

fn parse_reddit_page(
    status: u16,
    url: &Url,
    body: &str,
    query: &str,
    count: usize,
) -> Result<RedditResponse> {
    if matches!(status, 401 | 403) {
        let reason = if status == 403 && body.to_ascii_lowercase().contains("network security") {
            "Reddit blocked this request under its network security policy"
        } else if url.host_str() == Some("oauth.reddit.com") {
            "Reddit denied API access. Check app approval and the access token's expiry and read scope"
        } else {
            "Reddit denied this search. Configure approved OAuth access"
        };
        return Err(Error::Authentication(format!(
            "{reason} (HTTP {status}). Run `rscraper setup reddit`."
        )));
    }
    ensure_success(status, url, None)?;
    parse_reddit_response(body.as_bytes(), query, count)
}

pub async fn twitter(context: &AppContext, query: Option<&str>) -> Result<TwitterResponse> {
    let mut url = if query.is_some() {
        Url::parse("https://x.com/search").expect("static X search URL is valid")
    } else {
        Url::parse("https://x.com/home").expect("static X home URL is valid")
    };
    if let Some(query) = query {
        if query.trim().is_empty() {
            return Err(Error::InvalidInput("query cannot be empty".into()));
        }
        url.query_pairs_mut().append_pair("q", query.trim());
    }
    let mut request = FetchRequest::request(url.as_str())?;
    attach_cookie(
        &mut request,
        &context.config_dir.join("twitter.cookies.txt"),
        &Url::parse("https://x.com/").expect("static X origin is valid"),
    )?;
    let page = context.fetch.fetch_request(request).await?;
    ensure_authenticated_success("twitter", page.status, &page.url)?;
    parse_twitter_response(&page.html, query)
}

pub(crate) fn xiaohongshu_search_url(query: &str) -> Url {
    let mut url = Url::parse("https://www.xiaohongshu.com/search_result")
        .expect("static Xiaohongshu search URL is valid");
    url.query_pairs_mut().append_pair("keyword", query.trim());
    url
}

pub async fn xiaohongshu(context: &AppContext, query: &str) -> Result<XiaohongshuResponse> {
    if query.trim().is_empty() {
        return Err(Error::InvalidInput("query cannot be empty".into()));
    }
    let url = xiaohongshu_search_url(query);
    let mut request = FetchRequest::request(url.as_str())?;
    attach_cookie(
        &mut request,
        &context.config_dir.join("xiaohongshu.cookies.txt"),
        &Url::parse("https://www.xiaohongshu.com/").expect("static Xiaohongshu origin is valid"),
    )?;
    let page = context.fetch.fetch_request(request).await?;
    ensure_authenticated_success("xiaohongshu", page.status, &page.url)?;
    parse_xiaohongshu_response(&page.html, query.trim())
}

pub(crate) fn linkedin_search_url(query: &str) -> Url {
    let mut url = Url::parse("https://www.linkedin.com/search/results/people/")
        .expect("static LinkedIn search URL is valid");
    url.query_pairs_mut().append_pair("keywords", query.trim());
    url
}

pub async fn linkedin(context: &AppContext, query: &str) -> Result<LinkedinResponse> {
    if query.trim().is_empty() {
        return Err(Error::InvalidInput("query cannot be empty".into()));
    }
    let url = linkedin_search_url(query);
    let mut request = FetchRequest::request(url.as_str())?;
    attach_cookie(
        &mut request,
        &context.config_dir.join("linkedin.cookies.txt"),
        &Url::parse("https://www.linkedin.com/").expect("static LinkedIn origin is valid"),
    )?;
    let page = context.fetch.fetch_request(request).await?;
    ensure_authenticated_success("linkedin", page.status, &page.url)?;
    parse_linkedin_response(&page.html, query.trim())
}

pub fn setup(context: &AppContext, platform: &str) -> Result<SetupResponse> {
    let requested = platform.trim();
    if requested.is_empty()
        || requested.chars().count() > 64
        || requested.chars().any(char::is_control)
    {
        return Err(Error::InvalidInput("platform name is invalid".into()));
    }
    let normalized = requested.to_ascii_lowercase();
    let canonical = match normalized.as_str() {
        "twitter" | "x" => "twitter",
        "reddit" => "reddit",
        "bilibili" => "bilibili",
        "xiaohongshu" | "xhs" => "xiaohongshu",
        "linkedin" => "linkedin",
        _ => {
            return Err(Error::InvalidInput(format!(
                "unknown platform `{requested}`; supported platforms: twitter, reddit, bilibili, xiaohongshu, linkedin"
            )))
        }
    };

    let web_step = || {
        format!("For public search without cookies, use `rscraper social {canonical} --web <QUERY>`. This sends the query to DuckDuckGo and may use Bing.")
    };
    let (needs_login, steps, file_name, template): (
        &'static str,
        Vec<String>,
        Option<&'static str>,
        Option<&'static [u8]>,
    ) = match canonical {
        "twitter" => (
            "optional",
            vec![
                web_step(),
                "For your timeline or direct search, log in to X/Twitter in your normal browser.".into(),
                "Export only the cookies needed for x.com.".into(),
                "Save them as name=value lines in the private file shown below.".into(),
            ],
            Some("twitter.cookies.txt"),
            Some(b"# Replace placeholders, then keep this file mode 0600\nauth_token=<paste>\nct0=<paste>\n"),
        ),
        "reddit" => (
            "optional",
            vec![
                "For indexed posts, use `rscraper social reddit --web <QUERY>`. This sends the query to DuckDuckGo and may use Bing. No Reddit credentials are needed.".into(),
                "Reddit may block direct search (HTTP 403). For OAuth, use an approved Reddit Data API application.".into(),
                "Set RSCRAPER_REDDIT_ACCESS_TOKEN to an OAuth access token with read scope.".into(),
                "Set RSCRAPER_REDDIT_USERNAME to the app developer's username without /u/.".into(),
            ],
            None,
            None,
        ),
        "bilibili" => (
            "no",
            vec![
                "Direct search can be blocked by Bilibili's security policy (HTTP 412).".into(),
                "For indexed videos, use `rscraper social bilibili --web <QUERY>`. This sends the query to DuckDuckGo and may use Bing.".into(),
                "For direct access, use https://search.bilibili.com/ in your browser. No cookie file is created.".into(),
            ],
            None,
            None,
        ),
        "xiaohongshu" => (
            "optional",
            vec![
                web_step(),
                "For direct search, log in to Xiaohongshu in your normal browser.".into(),
                "Export the web_session cookie into the private file.".into(),
            ],
            Some("xiaohongshu.cookies.txt"),
            Some(b"# Replace the placeholder\nweb_session=<paste>\n"),
        ),
        "linkedin" => (
            "optional",
            vec![
                web_step(),
                "For direct search, log in to LinkedIn in your normal browser.".into(),
                "Export li_at and JSESSIONID into the private file.".into(),
            ],
            Some("linkedin.cookies.txt"),
            Some(b"# Replace placeholders\nli_at=<paste>\nJSESSIONID=<paste>\n"),
        ),
        _ => unreachable!("canonical platform is exhaustive"),
    };

    let cookie_path = if let (Some(file_name), Some(template)) = (file_name, template) {
        ensure_private_directory(&context.config_dir)?;
        let path = context.config_dir.join(file_name);
        create_private_file_if_missing(&path, template)?;
        Some(path)
    } else {
        None
    };

    Ok(SetupResponse {
        platform: canonical.to_string(),
        needs_login,
        steps,
        cookie_path,
    })
}

pub async fn bilibili(context: &AppContext, query: &str, count: usize) -> Result<BilibiliResponse> {
    validate_query_count(query, count)?;
    let page = context
        .fetch
        .fetch_request(bilibili_request(query)?)
        .await?;
    parse_bilibili_page(page.status, page.url, page.html.as_bytes(), query, count)
}

fn bilibili_request(query: &str) -> Result<FetchRequest> {
    let mut request =
        FetchRequest::request("https://api.bilibili.com/x/web-interface/search/type")?;
    request.host_restriction = Some(FetchHostRestriction::https_label_suffixes([
        "api.bilibili.com",
    ])?);
    request
        .url
        .query_pairs_mut()
        .append_pair("search_type", "video")
        .append_pair("keyword", query.trim());
    Ok(request)
}

fn parse_bilibili_page(
    status: u16,
    mut url: Url,
    body: &[u8],
    query: &str,
    count: usize,
) -> Result<BilibiliResponse> {
    url.set_query(None);
    url.set_fragment(None);
    ensure_success(status, &url, None)?;
    parse_bilibili_response(body, query, count)
}

/// Only a 412 at the video search endpoint is a known Bilibili rejection.
pub fn bilibili_search_rejected(error: &Error) -> bool {
    matches!(error, Error::HttpStatus { status: 412, url }
        if url.origin().ascii_serialization() == "https://api.bilibili.com"
            && url.path() == "/x/web-interface/search/type")
}

/// Explicit web search only. Direct searches never forward queries to another provider.
pub async fn bilibili_web(
    context: &AppContext,
    query: &str,
    count: usize,
) -> Result<BilibiliResponse> {
    let response = WebPlatform::Bilibili
        .search_with_endpoints(context, query, count, &web::SearchEndpoints::default())
        .await?;
    Ok(bilibili_web_results(response))
}

fn bilibili_web_results(response: web::SearchResponse) -> BilibiliResponse {
    let results = response
        .results
        .into_iter()
        .map(|hit| BilibiliVideo {
            title: hit.title,
            url: hit.url,
            author: String::new(),
            description: hit.snippet,
        })
        .collect();
    BilibiliResponse {
        query: response.query,
        count: response.count,
        results,
        provider: Some(response.provider),
        fallback_warning: response.fallback_warning,
    }
}

fn reject_auth_page(service: &'static str, html: &str) -> Result<()> {
    let lower = html.to_ascii_lowercase();
    let authentication_marker = match service {
        "twitter" => {
            lower.contains("/i/flow/login")
                || lower.contains("log in to x")
                || lower.contains("login to twitter")
                || lower.contains("consent.twitter.com")
        }
        "xiaohongshu" => {
            lower.contains("login-container")
                || lower.contains("passport.xiaohongshu.com")
                || lower.contains("请登录")
        }
        "linkedin" => {
            lower.contains("/checkpoint/")
                || lower.contains("security verification")
                || lower.contains("/uas/login")
                || lower.contains("authwall")
        }
        _ => false,
    };
    if authentication_marker {
        return Err(Error::Authentication(format!(
            "{service} session is missing, expired, or requires verification"
        )));
    }
    Ok(())
}

fn attach_cookie(request: &mut FetchRequest, path: &std::path::Path, origin: &Url) -> Result<()> {
    if matches!(
        std::fs::symlink_metadata(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound
    ) {
        return Err(Error::Authentication(
            "platform cookies are not configured; run the matching setup command".into(),
        ));
    }
    let jar = load_platform_cookies(path, origin)?;
    let mut header = jar.cookies(&request.url).ok_or_else(|| {
        Error::Authentication("cookie file has no cookies scoped to this platform request".into())
    })?;
    header.set_sensitive(true);
    request.headers.insert(COOKIE, header);
    Ok(())
}

fn ensure_authenticated_success(service: &'static str, status: u16, url: &Url) -> Result<()> {
    if (200..300).contains(&status) {
        return Ok(());
    }
    if matches!(status, 401 | 403) {
        return Err(Error::Authentication(format!(
            "{service} session is missing, expired, or requires verification"
        )));
    }
    ensure_success(status, url, None)
}

fn validate_query_count(query: &str, count: usize) -> Result<()> {
    if query.trim().is_empty() {
        return Err(Error::InvalidInput("query cannot be empty".into()));
    }
    if !(1..=MAX_SOCIAL_RESULTS).contains(&count) {
        return Err(Error::InvalidInput(format!(
            "result count must be between 1 and {MAX_SOCIAL_RESULTS}"
        )));
    }
    Ok(())
}

fn selector(css: &str, service: &'static str) -> Result<Selector> {
    Selector::parse(css).map_err(|_| Error::Parse {
        kind: service,
        message: "internal result selector is invalid".into(),
    })
}

fn text_of(element: ElementRef<'_>) -> String {
    bounded(&element.text().collect::<Vec<_>>().join(" "))
}

fn bounded(value: &str) -> String {
    truncate_chars(
        &value.split_whitespace().collect::<Vec<_>>().join(" "),
        MAX_TEXT_CHARS,
    )
}

fn strip_keyword_markup(value: &str) -> String {
    Html::parse_fragment(value)
        .root_element()
        .text()
        .collect::<Vec<_>>()
        .join(" ")
}

fn canonical_bvid(value: &str) -> Option<&str> {
    (value.len() == 12
        && value.starts_with("BV")
        && value[2..].bytes().all(|byte| byte.is_ascii_alphanumeric()))
    .then_some(value)
}

fn http_url(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
}

fn platform_url(url: &Url, allowed_suffixes: &[&str]) -> bool {
    if !http_url(url) {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    allowed_suffixes
        .iter()
        .any(|suffix| host == *suffix || host.ends_with(&format!(".{suffix}")))
}

fn json_error(kind: &'static str, error: serde_json::Error) -> Error {
    Error::Parse {
        kind,
        message: format!(
            "invalid JSON at line {} column {}",
            error.line(),
            error.column()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn direct_bilibili_search_restricts_redirects_to_https_api_hosts() {
        let request = bilibili_request(" rust & c++ ").unwrap();
        assert_eq!(
            request.url.as_str(),
            "https://api.bilibili.com/x/web-interface/search/type?search_type=video&keyword=rust+%26+c%2B%2B"
        );
        let restriction = request
            .host_restriction
            .expect("restrict direct search redirects");
        restriction.validate(&request.url).unwrap();
        for target in [
            "https://api.bilibili.com.evil.example/",
            "https://www.bing.com/search",
            "http://api.bilibili.com/",
            "https://api.bilibili.com:8443/",
        ] {
            assert!(matches!(
                restriction.validate(&Url::parse(target).unwrap()),
                Err(Error::Policy(_))
            ));
        }
    }

    #[test]
    fn bilibili_rejection_precedes_json_parsing_and_keeps_queries_private() {
        let url: Url =
            "https://api.bilibili.com/x/web-interface/search/type?keyword=private-sentinel"
                .parse()
                .unwrap();
        let body = b"<html>412 - request rejected by security policy. body-sentinel</html>";
        let error = parse_bilibili_page(412, url.clone(), body, "rust", 3).unwrap_err();
        assert!(bilibili_search_rejected(&error));
        assert!(!format!("{error:?} {error}").contains("sentinel"));
        assert!(matches!(
            parse_bilibili_page(429, url.clone(), body, "rust", 3),
            Err(Error::RateLimited { .. })
        ));
        assert!(matches!(
            parse_bilibili_page(200, url, body, "rust", 3),
            Err(Error::Parse {
                kind: "bilibili",
                ..
            })
        ));
    }

    #[test]
    fn social_web_validates_wrapped_bilibili_links_before_limiting() {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
        let wrapped = |target: &str| {
            format!(
                "https://www.bing.com/ck/a?u=a1{}",
                URL_SAFE_NO_PAD.encode(target)
            )
        };
        let valid = wrapped("https://www.bilibili.com/video/BV1fixture01/?tracking=secret");
        let urls = [
            wrapped("https://www.bilibili.com.example.org/video/BV1fixture01"),
            wrapped("https://user:secret@www.bilibili.com/video/BV1fixture01"),
            wrapped(&valid),
            format!("{valid}&amp;u=a1other"),
            valid,
            "https://www.bilibili.com/video/BV1fixture01".into(),
            "https://www.bilibili.com/video/BV1fixture02".into(),
        ];
        let html: String = urls
            .iter()
            .enumerate()
            .map(|(i, url)| {
                format!(r#"<li class="b_algo"><h2><a href="{url}">Video {i}</a></h2></li>"#)
            })
            .collect();
        let hits = web::parse_bing_results(&html, 20).unwrap();
        let results = WebPlatform::Bilibili.filter(hits, 2);
        let response = bilibili_web_results(web::SearchResponse {
            query: "rust".into(),
            count: results.len(),
            results,
            provider: "bing",
            fallback_warning: Some("DuckDuckGo returned a challenge page".into()),
        });
        assert_eq!(response.provider, Some("bing"));
        let json = serde_json::to_value(&response).unwrap();
        assert_eq!(json["provider"], "bing");
        assert_eq!(
            json["fallback_warning"],
            "DuckDuckGo returned a challenge page"
        );
        assert!(crate::output::render_bilibili(&response).contains("challenge"));
        assert_eq!(response.count, 2);
        assert_eq!(response.results[0].title, "Video 4");
        assert_eq!(
            response.results[0].url.as_str(),
            "https://www.bilibili.com/video/BV1fixture01"
        );
        assert_eq!(response.results[1].title, "Video 6");
    }

    #[test]
    fn bilibili_web_filters_and_deduplicates_before_limiting_results() {
        let urls = [
            "https://www.bilibili.com.evil.example/video/BV1fixture01",
            "https://www.bilibili.com:8443/video/BV1fixture01",
            "https://www.bilibili.com/video/BV1fixture01/more",
            "https://www.bilibili.com/video/not-a-bvid",
            "https://www.bilibili.com/video/BV1fixture01/?tracking=secret#fragment",
            "https://www.bilibili.com/video/BV1fixture01",
            "https://www.bilibili.com/video/BV1fixture02/",
            "https://www.bilibili.com/video/BV1fixture03",
        ];
        let hits = urls
            .into_iter()
            .enumerate()
            .map(|(i, url)| crate::web::SearchHit {
                title: format!("Video {i}"),
                url: url.parse().unwrap(),
                snippet: "Search snippet".into(),
                markdown: None,
                scrape_error: None,
            });
        let results = WebPlatform::Bilibili.filter(hits.collect(), 2);
        let result = bilibili_web_results(web::SearchResponse {
            query: "rust".into(),
            count: results.len(),
            results,
            provider: "duckduckgo",
            fallback_warning: None,
        });
        assert_eq!(result.count, 2);
        assert_eq!(result.results.len(), 2);
        assert_eq!(result.results[0].title, "Video 4");
        assert_eq!(
            result.results[0].url.as_str(),
            "https://www.bilibili.com/video/BV1fixture01"
        );
        assert_eq!(result.results[1].title, "Video 6");
        assert_eq!(result.results[1].description, "Search snippet");
        assert!(result.results[1].author.is_empty());
    }

    #[test]
    fn reddit_web_keeps_distinct_posts_in_search_order_before_applying_limit() {
        let html = r#"
            <div class="result"><a class="result__a" href="https://www.reddit.com/r/rust/hot/">Listing</a></div>
            <div class="result"><a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fwww.reddit.com%2Fr%2Frust%2Fcomments%2Fabc123%2Fpost%2F%3Futm_source%3Dtracking%23fragment">First</a><div class="result__snippet">A snippet.</div></div>
            <div class="result"><a class="result__a" href="https://old.reddit.com/r/rust/comments/abc123/post/xyz/">Comment on first</a></div>
            <div class="result"><a class="result__a" href="https://reddit.com/r/learn_rust/comments/def456/">Second</a></div>
            <div class="result"><a class="result__a" href="https://www.reddit.com/r/rust/comments/ghi789/">Third</a></div>
        "#;
        let hits = web::parse_duckduckgo_results(html, web::MAX_SEARCH_RESULTS).unwrap();
        let posts = WebPlatform::Reddit.filter(hits, 2);
        assert_eq!(posts.len(), 2);
        assert_eq!(posts[0].title, "First");
        assert_eq!(posts[0].snippet, "A snippet.");
        assert_eq!(
            posts[0].url.as_str(),
            "https://www.reddit.com/r/rust/comments/abc123/"
        );
        assert_eq!(posts[1].title, "Second");
        assert_eq!(
            posts[1].url.as_str(),
            "https://www.reddit.com/r/learn_rust/comments/def456/"
        );
        assert!(posts.iter().all(|post| post.markdown.is_none()));
    }

    #[test]
    fn reddit_web_checks_the_destination_of_bing_links_without_following_them() {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};

        let post = URL_SAFE_NO_PAD
            .encode("https://www.reddit.com/r/rust/comments/abc123/topic/?tracking=1");
        let foreign =
            URL_SAFE_NO_PAD.encode("https://www.reddit.com.example.org/r/rust/comments/abc123/");
        let html = format!(
            r#"
            <li class="b_algo"><h2><a href="https://example.com/ck/a?u=a1{post}">Impostor</a></h2></li>
            <li class="b_algo"><h2><a href="https://www.bing.com/ck/a?u=a1{foreign}">Foreign</a></h2></li>
            <li class="b_algo"><h2><a href="https://www.bing.com/ck/a?u=a1{post}&amp;u=a1{foreign}">Ambiguous</a></h2></li>
            <li class="b_algo"><h2><a href="https://www.bing.com/ck/a?u=a1!!">Malformed</a></h2></li>
            <li class="b_algo"><h2><a href="https://www.bing.com/ck/a?!&amp;u=a1{post}&amp;ntb=1">Indexed post</a></h2></li>
        "#
        );
        let hits = web::parse_bing_results(&html, 10).unwrap();
        let posts = WebPlatform::Reddit.filter(hits, 3);
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].title, "Indexed post");
        assert_eq!(
            posts[0].url.as_str(),
            "https://www.reddit.com/r/rust/comments/abc123/"
        );
    }

    #[test]
    fn reddit_web_rejects_spoofed_origins_non_posts_and_malformed_ids() {
        let urls = [
            "https://www.reddit.com.example.org/r/rust/comments/abc123/",
            "https://untrusted.reddit.com/r/rust/comments/abc123/",
            "https://user:secret@www.reddit.com/r/rust/comments/abc123/",
            "https://www.reddit.com:8443/r/rust/comments/abc123/",
            "http://www.reddit.com/r/rust/comments/abc123/",
            "https://www.reddit.com/r/rust/",
            "https://www.reddit.com/r/rust/comments/",
            "https://www.reddit.com/r/rust/comments/abc%2Fdef/",
            "https://www.reddit.com/r/rust/comments/abc.json",
            "https://www.reddit.com/r//comments/abc/",
            "https://www.reddit.com/r/a+b/comments/abc/",
            "https://www.reddit.com/user/profile/comments/abc/",
        ];
        let hits = urls.into_iter().map(|url| web::SearchHit {
            title: "Invalid".into(),
            url: url.parse().unwrap(),
            snippet: String::new(),
            markdown: None,
            scrape_error: None,
        });
        assert!(WebPlatform::Reddit.filter(hits.collect(), 10).is_empty());
    }

    #[test]
    fn reddit_oauth_uses_only_the_api_origin_and_never_mixes_cookie_credentials() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("reddit.cookies.txt"), "invalid cookie").unwrap();
        let request = reddit_request(
            dir.path(),
            " rust & c++ ",
            3,
            Some(OsStr::new("token-sentinel")),
            Some(OsStr::new("demo_user")),
        )
        .unwrap();
        assert_eq!(
            request.url.as_str(),
            "https://oauth.reddit.com/search?raw_json=1&q=rust+%26+c%2B%2B&limit=3"
        );
        assert_eq!(request.headers[AUTHORIZATION], "Bearer token-sentinel");
        assert!(request.headers[AUTHORIZATION].is_sensitive());
        assert!(!request.headers.contains_key(COOKIE));
        assert!(request.headers[USER_AGENT]
            .to_str()
            .unwrap()
            .ends_with("(by /u/demo_user)"));
        assert!(!format!("{request:?} {:?}", request.headers).contains("token-sentinel"));
    }

    #[test]
    fn invalid_reddit_credentials_cannot_fall_back_or_inject_headers() {
        let dir = tempfile::tempdir().unwrap();
        for (token, user) in [
            ("", "demo"),
            ("token-sentinel\r\nX-Fake: 1", "demo"),
            ("token-sentinel", "bad\nuser"),
        ] {
            let err = reddit_request(
                dir.path(),
                "rust",
                3,
                Some(OsStr::new(token)),
                Some(OsStr::new(user)),
            )
            .unwrap_err();
            assert!(matches!(err, Error::InvalidInput(_)));
            assert!(!err.to_string().contains("token-sentinel"));
        }
    }

    #[test]
    fn reddit_public_denial_is_actionable_and_distinct_from_rate_limiting() {
        let dir = tempfile::tempdir().unwrap();
        let request = reddit_request(dir.path(), "rust", 3, None, None).unwrap();
        assert_eq!(request.url.host_str(), Some("www.reddit.com"));
        assert!(!request.headers.contains_key(AUTHORIZATION));
        let body = "<html>You've been blocked by Network Security. secret-sentinel</html>";
        let err = parse_reddit_page(403, &request.url, body, "rust", 3).unwrap_err();
        assert!(matches!(err, Error::Authentication(_)));
        assert!(err.to_string().contains("network security"));
        assert!(err.to_string().contains("setup reddit"));
        assert!(!err.to_string().contains("secret-sentinel"));
        assert!(matches!(
            parse_reddit_page(429, &request.url, body, "rust", 3),
            Err(Error::RateLimited { .. })
        ));
        assert!(matches!(
            parse_reddit_page(503, &request.url, body, "rust", 3),
            Err(Error::HttpStatus { status: 503, .. })
        ));
    }
}
