//! Sole owner of CLI stdout/stderr presentation.

use crate::{doctor, github, social, web, youtube};
use anyhow::Result as AnyResult;
use rscraper_core::Error;
use serde::Serialize;
use serde_json::json;
use std::io::{self, Write};

pub fn emit_value<T: Serialize>(json_output: bool, value: &T, human: &str) -> AnyResult<()> {
    if json_output {
        writeln!(io::stdout(), "{}", serde_json::to_string(value)?)?;
    } else {
        writeln!(io::stdout(), "{human}")?;
    }
    Ok(())
}

pub fn emit_json_value(json_output: bool, value: &serde_json::Value, human: &str) -> AnyResult<()> {
    emit_value(json_output, value, human)
}

pub fn emit_error(json_output: bool, error: &anyhow::Error) -> AnyResult<()> {
    let (code, message) = error_details(error);
    if json_output {
        writeln!(
            io::stdout(),
            "{}",
            serde_json::to_string(&json!({
                "error": {
                    "code": code,
                    "message": message,
                }
            }))?
        )?;
    } else {
        writeln!(io::stderr(), "error: {message}")?;
    }
    Ok(())
}

fn error_details(error: &anyhow::Error) -> (&'static str, String) {
    if let Some(error) = error.downcast_ref::<Error>() {
        core_error(error)
    } else if let Some(error) = error.downcast_ref::<youtube::CaptionsUnavailable>() {
        ("captions_unavailable", error.to_string())
    } else if let Some(error) = error.downcast_ref::<youtube::TranscriptTooLong>() {
        ("body_limit", error.to_string())
    } else {
        ("operation_failed", "operation failed".into())
    }
}

#[test]
fn bilibili_rejection_never_echoes_search_terms_or_relabels_other_http_errors() {
    let endpoint = "https://api.bilibili.com/x/web-interface/search/type";
    for (status, base, rejected) in [
        (412, endpoint, true),
        (503, endpoint, false),
        (412, "https://api.bilibili.com/other", false),
        (
            412,
            "https://example.org/x/web-interface/search/type",
            false,
        ),
        (
            412,
            "https://api.bilibili.com:8443/x/web-interface/search/type",
            false,
        ),
    ] {
        let error = Error::HttpStatus {
            status,
            url: format!("{base}?keyword=private-sentinel").parse().unwrap(),
        };
        let (code, message) = core_error(&error);
        assert_eq!(code, "http_status");
        assert_eq!(message.contains("setup bilibili"), rejected);
        assert!(message.contains(&status.to_string()));
        assert!(!message.contains("private-sentinel"));
    }
}

#[test]
fn transcript_limit_uses_characters_and_transport_limit_uses_bytes() {
    let (code, message) = error_details(&youtube::TranscriptTooLong.into());
    assert_eq!(code, "body_limit");
    assert!(message.contains("character limit"));
    let (code, message) = error_details(&Error::BodyLimit { limit: 4096 }.into());
    assert_eq!(code, "body_limit");
    assert!(message.contains("4096-byte limit"));
}

#[test]
fn caption_unavailability_is_actionable_without_exposing_error_context() {
    let error = anyhow::Error::new(youtube::CaptionsUnavailable).context("signed-url-sentinel");
    let (code, message) = error_details(&error);
    assert_eq!(code, "captions_unavailable");
    assert!(message.contains("YouTube"));
    assert!(!message.contains("sentinel"));
    assert_eq!(
        error_details(&anyhow::anyhow!("secret-sentinel")).0,
        "operation_failed"
    );
}

pub fn emit_cli_parse_error(json_output: bool, error: &clap::Error) -> AnyResult<()> {
    if json_output && error.exit_code() != 0 {
        let message = match error.kind() {
            clap::error::ErrorKind::InvalidValue
            | clap::error::ErrorKind::ValueValidation
            | clap::error::ErrorKind::NoEquals
            | clap::error::ErrorKind::TooManyValues
            | clap::error::ErrorKind::TooFewValues
            | clap::error::ErrorKind::WrongNumberOfValues => "invalid command-line value",
            clap::error::ErrorKind::MissingRequiredArgument
            | clap::error::ErrorKind::MissingSubcommand => {
                "required command-line argument is missing"
            }
            clap::error::ErrorKind::UnknownArgument | clap::error::ErrorKind::InvalidSubcommand => {
                "unknown command or argument"
            }
            _ => "invalid command line",
        };
        writeln!(
            io::stdout(),
            "{}",
            serde_json::to_string(&json!({
                "error": {
                    "code": "cli_parse",
                    "message": message,
                }
            }))?
        )?;
    } else {
        error.print()?;
    }
    Ok(())
}

pub fn render_read(response: &web::ReadResponse) -> String {
    response.markdown.clone()
}

/// Keep a manual search option separate from the verified index hits.
#[derive(Serialize)]
pub struct IndexedSearch<'a> {
    #[serde(flatten)]
    response: &'a web::SearchResponse,
    #[serde(skip_serializing_if = "Option::is_none")]
    manual_search_url: Option<url::Url>,
}

impl<'a> IndexedSearch<'a> {
    pub fn new(platform: social::WebPlatform, response: &'a web::SearchResponse) -> Self {
        use social::WebPlatform::{Linkedin, Xiaohongshu};
        let manual_search_url = match platform {
            Xiaohongshu if response.results.is_empty() => {
                Some(social::xiaohongshu_search_url(&response.query))
            }
            Linkedin if response.results.is_empty() => {
                Some(social::linkedin_search_url(&response.query))
            }
            _ => None,
        };
        Self {
            response,
            manual_search_url,
        }
    }

    pub fn render(&self) -> String {
        let mut text = render_search(self.response);
        if let Some(url) = &self.manual_search_url {
            text.push_str(&format!(
                "\nSearch in your browser (sign-in may be required)\n{url}"
            ));
        }
        text
    }
}

pub fn render_search(response: &web::SearchResponse) -> String {
    render_search_with_empty_message(response, "No results.")
}

pub fn render_search_with_empty_message(response: &web::SearchResponse, empty: &str) -> String {
    let mut lines = Vec::new();
    if let Some(warning) = &response.fallback_warning {
        lines.push(format!("warning: {warning}"));
    }
    if response.results.is_empty() {
        lines.push(empty.into());
    }
    for (index, hit) in response.results.iter().enumerate() {
        lines.push(format!("{}. {}\n   {}", index + 1, hit.title, hit.url));
        if !hit.snippet.is_empty() {
            lines.push(format!("   {}", hit.snippet));
        }
        if let Some(markdown) = &hit.markdown {
            lines.push(markdown.clone());
        }
        if let Some(error) = &hit.scrape_error {
            lines.push(format!("   scrape error: {error}"));
        }
    }
    lines.join("\n")
}

pub fn render_repo(repo: &github::GithubRepo) -> String {
    format!(
        "{}\n{}\n★ {}  forks {}  lang {}\n{}",
        repo.name,
        repo.description.as_deref().unwrap_or("(no description)"),
        repo.stars,
        repo.forks,
        repo.language.as_deref().unwrap_or("n/a"),
        repo.homepage
    )
}

pub fn render_issues(issues: &github::GithubIssues) -> String {
    if issues.issues.is_empty() {
        return "No open issues.".into();
    }
    issues
        .issues
        .iter()
        .map(|issue| format!("#{} {}\n   {}", issue.number, issue.title, issue.url))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn render_reddit(response: &social::RedditResponse) -> String {
    response
        .results
        .iter()
        .map(|post| format!("{} (▲{})\n   {}", post.title, post.score, post.url))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn render_bilibili(response: &social::BilibiliResponse) -> String {
    let mut lines = Vec::new();
    if let Some(warning) = &response.fallback_warning {
        lines.push(format!("warning: {warning}"));
    }
    if response.provider.is_some() && response.results.is_empty() {
        lines.push("No indexed Bilibili video links found.".into());
    }
    lines.extend(
        response
            .results
            .iter()
            .map(|video| format!("{} — {}", video.title, video.url)),
    );
    lines.join("\n")
}

pub fn render_setup(response: &social::SetupResponse) -> String {
    let mut text = format!(
        "Setup for {} (login required: {})\n\n{}",
        response.platform,
        response.needs_login,
        response.steps.join("\n")
    );
    if let Some(path) = &response.cookie_path {
        text.push_str(&format!("\n\nPrivate cookie file: {}", path.display()));
    }
    text
}

pub fn render_doctor(report: &doctor::DoctorReport) -> String {
    let mut text = String::from("rScrapper doctor\n");
    for check in &report.checks {
        let icon = match check.status {
            doctor::Status::Ok => "✓",
            doctor::Status::Warn => "!",
            doctor::Status::Fail => "✗",
        };
        text.push_str(&format!("  {icon} {}\n     {}\n", check.name, check.detail));
        if let Some(fix) = &check.fix {
            text.push_str(&format!("     fix: {fix}\n"));
        }
    }
    text.push_str(if report.all_ok {
        "\nAll core checks passed; warnings are optional capabilities."
    } else {
        "\nOne or more core checks failed."
    });
    text
}

fn core_error(error: &Error) -> (&'static str, String) {
    match error {
        Error::InvalidInput(message) => ("invalid_input", message.clone()),
        Error::Policy(_) => (
            "policy_rejected",
            "network or filesystem policy rejected the operation".into(),
        ),
        Error::Dns(_) => ("dns_failed", "DNS resolution failed".into()),
        Error::Timeout { operation } => ("timeout", format!("{operation} operation timed out")),
        Error::BodyLimit { limit } => (
            "body_limit",
            format!("response exceeded the {limit}-byte limit"),
        ),
        Error::HttpStatus { .. } if social::bilibili_search_rejected(error) => (
            "http_status",
            "Bilibili rejected this search (HTTP 412). Its security policy can block direct requests. Run `rscraper setup bilibili` for alternatives.".into(),
        ),
        Error::HttpStatus { status, .. } => {
            ("http_status", format!("upstream returned HTTP {status}"))
        }
        Error::Browser(_) => ("browser_failed", "browser rendering failed".into()),
        Error::Parse { kind, .. } => (
            "parse_failed",
            format!("{kind} response could not be parsed"),
        ),
        Error::Authentication(message) => ("authentication", message.clone()),
        Error::RateLimited { retry_after_secs } => (
            "rate_limited",
            retry_after_secs.map_or_else(
                || "upstream rate limit reached".into(),
                |seconds| format!("upstream rate limit reached; retry after {seconds} seconds"),
            ),
        ),
        Error::RobotsDenied(_) => ("robots_denied", "robots policy denied the URL".into()),
        Error::Cancelled => ("cancelled", "operation cancelled".into()),
        Error::UpstreamLayout { service } => (
            "upstream_layout",
            format!("{service} response layout changed"),
        ),
        Error::Io(_) => ("io_failed", "filesystem operation failed".into()),
        Error::Http(_) => ("transport_failed", "HTTP transport failed".into()),
    }
}
