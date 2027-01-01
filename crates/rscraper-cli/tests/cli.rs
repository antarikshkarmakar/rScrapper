use assert_cmd::Command;
use rscraper_cli::{github, output, web};
use serde_json::Value;
use tempfile::TempDir;

#[test]
fn no_arguments_prints_the_cheatsheet_successfully() {
    let output = rscraper().output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("get <url-or-query>"));
    assert!(stdout.contains("doctor"));
    assert!(output.stderr.is_empty());
}

#[test]
fn every_documented_subcommand_has_help_without_network_access() {
    for arguments in [
        vec!["get", "--help"],
        vec!["read", "--help"],
        vec!["search", "--help"],
        vec!["youtube", "--help"],
        vec!["youtube", "subs", "--help"],
        vec!["youtube", "search", "--help"],
        vec!["github", "--help"],
        vec!["github", "repo", "--help"],
        vec!["github", "readme", "--help"],
        vec!["github", "issues", "--help"],
        vec!["rss", "--help"],
        vec!["social", "--help"],
        vec!["social", "twitter", "--help"],
        vec!["social", "reddit", "--help"],
        vec!["social", "bilibili", "--help"],
        vec!["social", "xiaohongshu", "--help"],
        vec!["social", "linkedin", "--help"],
        vec!["setup", "--help"],
        vec!["doctor", "--help"],
    ] {
        let output = rscraper().args(&arguments).output().unwrap();
        assert!(
            output.status.success(),
            "{arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("Usage:"));
    }
}

#[test]
fn json_errors_have_stable_codes_and_messages_on_stdout() {
    for (arguments, expected_fragment) in [
        (vec!["read", "not-a-url"], "invalid URL"),
        (vec!["github", "repo", "owner/repo/extra"], "owner/repo"),
        (vec!["search", "rust", "--n", "21"], "between 1 and 20"),
    ] {
        let output = rscraper().arg("--json").args(&arguments).output().unwrap();
        assert!(!output.status.success(), "{arguments:?}");
        assert!(output.stderr.is_empty(), "{arguments:?}");
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["error"]["code"], "invalid_input");
        assert!(
            value["error"]["message"]
                .as_str()
                .unwrap()
                .contains(expected_fragment),
            "{arguments:?}: {value}"
        );
    }
}

#[test]
fn parser_level_json_errors_are_one_stable_value_on_stdout() {
    for (arguments, expected_message) in [
        (
            vec!["--json", "search", "rust", "--n", "not-a-number"],
            "invalid command-line value",
        ),
        (
            vec!["--json", "read"],
            "required command-line argument is missing",
        ),
        (
            vec!["--json", "not-a-command"],
            "unknown command or argument",
        ),
    ] {
        let output = rscraper().args(&arguments).output().unwrap();
        assert!(!output.status.success(), "{arguments:?}");
        assert!(output.stderr.is_empty(), "{arguments:?}");
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["error"]["code"], "cli_parse");
        assert_eq!(value["error"]["message"], expected_message);
    }
}

#[test]
fn json_pre_detection_stops_at_the_option_terminator_but_accepts_global_positions() {
    let positional = rscraper()
        .args(["read", "--", "--json", "extra"])
        .output()
        .unwrap();
    assert!(!positional.status.success());
    assert!(positional.stdout.is_empty());
    assert!(String::from_utf8_lossy(&positional.stderr).contains("error:"));

    for arguments in [["--json", "read"], ["read", "--json"]] {
        let output = rscraper().args(arguments).output().unwrap();
        assert!(!output.status.success(), "{arguments:?}");
        assert!(output.stderr.is_empty(), "{arguments:?}");
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["error"]["code"], "cli_parse");
        assert_eq!(
            value["error"]["message"],
            "required command-line argument is missing"
        );
    }
}

#[test]
fn unknown_setup_platform_reports_the_actual_name_before_filesystem_mutation() {
    let directory = TempDir::new().unwrap();
    let state = directory.path().join("state");
    let output = rscraper()
        .env("RSCRAPER_HOME", &state)
        .args(["--json", "setup", "mystery-platform"])
        .output()
        .unwrap();

    assert!(!output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["error"]["code"], "invalid_input");
    assert!(value["error"]["message"]
        .as_str()
        .unwrap()
        .contains("mystery-platform"));
    assert!(!state.exists());
}

#[test]
fn youtube_subs_web_rejects_invalid_video_without_exposing_input() {
    let output = rscraper()
        .args([
            "--json",
            "youtube",
            "subs",
            "--web",
            "https://youtube.com.example.org/watch?v=abc_def-123&token=private-sentinel",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["error"]["code"], "invalid_input");
    assert!(!value.to_string().contains("private-sentinel"));
    assert!(output.stderr.is_empty());
}

#[test]
fn youtube_subs_discloses_the_optional_transcript_provider() {
    let output = rscraper()
        .args(["youtube", "subs", "--help"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    assert!(help.contains("--web") && help.contains("pickscribe.com"));
}

#[test]
fn social_web_validates_queries_and_counts_without_creating_cookie_files() {
    let directory = TempDir::new().unwrap();
    let state = directory.path().join("unused");
    for platform in ["twitter", "xiaohongshu", "linkedin"] {
        for (query, count) in [("   ", "1"), ("rust", "0"), ("rust", "21")] {
            let output = rscraper()
                .env("RSCRAPER_HOME", &state)
                .args(["--json", "social", platform, "--web", query, "-n", count])
                .output()
                .unwrap();
            assert!(!output.status.success());
            let value: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(value["error"]["code"], "invalid_input", "{platform}");
            assert!(output.stderr.is_empty());
        }
    }
    assert!(!state.exists());
}

#[test]
fn social_web_requires_an_explicit_query_for_twitter_and_preserves_the_private_timeline() {
    let directory = TempDir::new().unwrap();
    for (args, code) in [
        (vec!["twitter", "--web"], "invalid_input"),
        (vec!["twitter"], "authentication"),
        (vec!["twitter", "rust"], "authentication"),
        (vec!["xiaohongshu", "rust"], "authentication"),
        (vec!["linkedin", "rust"], "authentication"),
    ] {
        let output = rscraper()
            .env("RSCRAPER_HOME", directory.path())
            .args(["--json", "social"])
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["error"]["code"], code);
        assert!(output.stderr.is_empty());
    }
}

#[test]
fn social_web_is_disclosed_in_help_and_setup_alongside_direct_cookie_setup() {
    let directory = TempDir::new().unwrap();
    for platform in ["twitter", "xiaohongshu", "linkedin"] {
        let help = rscraper()
            .args(["social", platform, "--help"])
            .output()
            .unwrap();
        assert!(help.status.success());
        let output = rscraper()
            .env("RSCRAPER_HOME", directory.path().join("state"))
            .args(["--json", "setup", platform])
            .output()
            .unwrap();
        assert!(output.status.success());
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        for text in [
            String::from_utf8(help.stdout).unwrap(),
            value["steps"].to_string(),
        ] {
            assert!(
                text.contains("--web") && text.contains("DuckDuckGo") && text.contains("Bing"),
                "{platform}"
            );
        }
        assert_eq!(value["needs_login"], "optional");
        assert!(value["cookie_path"]
            .as_str()
            .unwrap()
            .ends_with(&format!("{platform}.cookies.txt")));
    }
}

#[test]
fn reddit_setup_explains_oauth_without_installing_placeholder_credentials() {
    let directory = TempDir::new().unwrap();
    let output = rscraper()
        .env("RSCRAPER_HOME", directory.path())
        .args(["--json", "setup", "reddit"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let steps = value["steps"].to_string();
    assert!(steps.contains("RSCRAPER_REDDIT_ACCESS_TOKEN"));
    assert!(steps.contains("RSCRAPER_REDDIT_USERNAME"));
    assert!(steps.contains("--web"));
    assert!(steps.contains("DuckDuckGo") && steps.contains("Bing"));
    assert!(!directory.path().join("reddit.cookies.txt").exists());
}

#[test]
fn reddit_web_validates_input_without_requiring_reddit_credentials() {
    for (query, count, expected) in [
        ("   ", "2", "query cannot be empty"),
        ("rust", "0", "result count"),
        ("rust", "21", "result count"),
    ] {
        let output = rscraper()
            .env("RSCRAPER_REDDIT_ACCESS_TOKEN", "token-sentinel")
            .env_remove("RSCRAPER_REDDIT_USERNAME")
            .args(["--json", "social", "reddit", "--web", query, "-n", count])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["error"]["code"], "invalid_input");
        assert!(value["error"]["message"]
            .as_str()
            .unwrap()
            .contains(expected));
        assert!(!value.to_string().contains("token-sentinel"));
        assert!(output.stderr.is_empty());
    }
}

#[test]
fn partial_reddit_oauth_configuration_fails_without_printing_the_token() {
    let directory = TempDir::new().unwrap();
    let output = rscraper()
        .env("RSCRAPER_HOME", directory.path())
        .env("RSCRAPER_REDDIT_ACCESS_TOKEN", "token-sentinel")
        .env_remove("RSCRAPER_REDDIT_USERNAME")
        .args(["--json", "social", "reddit", "rust"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["error"]["code"], "invalid_input");
    assert!(value["error"]["message"]
        .as_str()
        .unwrap()
        .contains("RSCRAPER_REDDIT_USERNAME"));
    assert!(!value.to_string().contains("token-sentinel"));
    assert!(output.stderr.is_empty());
}

#[test]
fn fixture_free_setup_json_keeps_the_documented_output_shape() {
    let directory = TempDir::new().unwrap();
    let output = rscraper()
        .env("RSCRAPER_HOME", directory.path().join("state"))
        .args(["--json", "setup", "bilibili"])
        .output()
        .unwrap();

    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["platform"], "bilibili");
    assert_eq!(value["needs_login"], "no");
    assert!(value["steps"].to_string().contains("--web"));
    assert!(value["cookie_path"].is_null());
    assert!(value["steps"]
        .as_array()
        .is_some_and(|steps| !steps.is_empty()));
}

#[test]
fn bilibili_web_validates_before_sending_a_search() {
    for args in [
        ["social", "bilibili", "--web", "rust", "-n", "0"],
        ["social", "bilibili", "--web", "   ", "-n", "3"],
    ] {
        let output = rscraper().arg("--json").args(args).output().unwrap();
        assert!(!output.status.success());
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["error"]["code"], "invalid_input");
    }
}

#[test]
fn sanitized_fixtures_produce_stable_typed_cli_output_shapes() {
    let repo = github::parse_repo_response(include_bytes!("fixtures/github-repo.json")).unwrap();
    let repo_json = serde_json::to_value(&repo).unwrap();
    assert_eq!(repo_json["name"], "acme/widget");
    assert!(repo_json["stars"].is_u64());
    assert!(repo_json["homepage"].is_string());
    assert!(output::render_repo(&repo).contains("acme/widget"));

    let hits = web::parse_duckduckgo_results(include_str!("fixtures/ddg-results.html"), 2).unwrap();
    let search = web::SearchResponse {
        query: "fixture".into(),
        count: hits.len(),
        results: hits,
        provider: "duckduckgo",
        fallback_warning: None,
    };
    let search_json = serde_json::to_value(&search).unwrap();
    assert_eq!(search_json["provider"], "duckduckgo");
    assert_eq!(search_json["results"].as_array().unwrap().len(), 2);
    assert!(output::render_search(&search).contains("Alpha & Beta"));
}

fn rscraper() -> Command {
    Command::cargo_bin("rscraper").unwrap()
}
