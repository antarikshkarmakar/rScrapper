use rscraper_cli::{context::AppContext, github, rss, web, youtube};
use rscraper_core::{Error, FetchClient, NetworkPolicy};
use std::process::Command;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

#[test]
fn review_get_recognizes_uppercase_scheme() {
    // Invalid count stops the search branch without contacting any provider.
    let output = Command::new(env!("CARGO_BIN_EXE_rscraper"))
        .args(["--json", "get", "HTTPS://127.0.0.1/sample", "-n", "0"])
        .output()
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["error"]["code"], "policy_rejected");
}

#[test]
fn review_unrelated_revision_is_not_a_video() {
    for input in [
        "https://example.org/doc?rev=abcdefghijk",
        "https://notyoutube.com/watch?v=abcdefghijk",
        "https://example.org/shorts/abcdefghijk",
        "https://youtube.com/watch?rev=abcdefghijk",
        "https://youtube.com/other?v=abcdefghijk",
        "https://youtube.com/watch?v=abcdefghijk.more",
    ] {
        assert_eq!(youtube::extract_video_id(input), None, "{input}");
    }
    for input in [
        "https://m.youtube.com/watch?x=1&v=abc_def-123",
        "https://www.youtube-nocookie.com/embed/abc_def-123",
        "https://youtube.com/shorts/abc_def-123?t=4",
        "youtu.be/abc_def-123",
    ] {
        assert_eq!(
            youtube::extract_video_id(input).as_deref(),
            Some("abc_def-123"),
            "{input}"
        );
    }
}

#[test]
fn review_feedback_is_not_a_feed() {
    for input in [
        "https://example.org/feedback",
        "https://example.org/?q=/rss",
        "https://feeds.example.org/news",
        "recommend /feed examples",
    ] {
        assert!(!rss::looks_like_feed(input), "{input}");
    }
    for input in [
        "https://example.org/feed/",
        "https://example.org/rss",
        "HTTPS://example.org/news.XML?lang=en",
    ] {
        assert!(rss::looks_like_feed(input), "{input}");
    }
}

#[test]
fn review_github_rejects_dot_segments() {
    for name in ["org/..", "./repo", "org/.", "../repo"] {
        assert!(github::validate_owner_repo(name).is_err(), "{name}");
    }
}

async fn fixture(
    status: &'static str,
    mime: &'static str,
    body: &'static str,
) -> (AppContext, String) {
    let context = AppContext {
        fetch: FetchClient::builder()
            .policy(NetworkPolicy::AllowPrivate)
            .build()
            .unwrap(),
        browser: None,
        config_dir: Default::default(),
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let _ = stream.read(&mut [0u8; 2048]).await.unwrap();
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).await.unwrap();
    });
    (context, url)
}

#[tokio::test]
async fn review_429_is_not_a_successful_feed() {
    let body = r#"<rss version="2.0"><channel><title>test</title><link>https://example.org</link><description>test</description><item><title>test</title><link>https://example.org/post</link></item></channel></rss>"#;
    let (context, url) = fixture("429 Too Many Requests", "application/rss+xml", body).await;
    let result = rss::fetch_feed_items_with_context(&context, &url, 5).await;
    assert!(matches!(result, Err(Error::RateLimited { .. })));
}

#[tokio::test]
async fn review_plain_text_preserves_literal_tags() {
    let (context, url) = fixture("200 OK", "text/plain", "Use <widget> here.\nSecond line.").await;
    let result = web::read(&context, &url).await.unwrap();
    assert_eq!(result.markdown, "Use <widget> here.\nSecond line.");
    let (context, url) = fixture("200 OK", "text/plain", "a🦀bZ").await;
    assert!(matches!(
        web::read_with_max_chars(&context, &url, 3).await,
        Err(Error::BodyLimit { limit: 3 })
    ));
}

#[tokio::test]
async fn review_json_preserves_string_values() {
    let body = r#"{"message":"<b>important</b>"}"#;
    let (context, url) = fixture("200 OK", "application/json", body).await;
    let result = web::read(&context, &url).await.unwrap();
    assert_eq!(result.markdown, body);
}
