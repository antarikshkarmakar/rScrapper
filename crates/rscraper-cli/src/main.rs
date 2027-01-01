use anyhow::Result;
use clap::{Parser, Subcommand};
use rscraper_cli::{context::AppContext, doctor, github, output, rss, social, web, youtube};
use rscraper_core::Error;
use serde_json::json;
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "rscraper", version, about = "Secure bounded web scraping services", long_about = None)]
struct Cli {
    /// Emit compact JSON for agents and scripts.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Route a URL/video/feed/query to the matching service.
    Get {
        target: String,
        #[arg(short = 'n', long, default_value_t = web::DEFAULT_SEARCH_RESULTS)]
        n: usize,
    },
    /// Read a web page as bounded Markdown.
    Read { url: String },
    /// Search DuckDuckGo with a diagnostic-preserving Bing fallback.
    Search {
        query: String,
        #[arg(short = 'n', long, default_value_t = web::DEFAULT_SEARCH_RESULTS)]
        n: usize,
        #[arg(long)]
        scrape: bool,
    },
    /// YouTube subtitles and search.
    #[command(subcommand)]
    Youtube(YoutubeCmd),
    /// Public GitHub repository data.
    #[command(subcommand)]
    Github(GithubCmd),
    /// Parse an RSS, Atom, or JSON feed.
    Rss { url: String },
    /// Public and authenticated social-platform adapters.
    #[command(subcommand)]
    Social(SocialCmd),
    /// Show platform access instructions and create a cookie template when needed.
    Setup { platform: String },
    /// Run deterministic local health checks.
    Doctor {
        /// Opt in to a non-fatal external HTTPS reachability check.
        #[arg(long)]
        live: bool,
    },
}

#[derive(Subcommand)]
enum YoutubeCmd {
    /// Pull subtitles/transcript for a video URL or ID.
    Subs {
        video: String,
        /// After empty captions, try YouTube's transcript panel, then send the video ID to pickscribe.com if needed.
        #[arg(long)]
        web: bool,
    },
    /// Search YouTube videos.
    Search {
        query: String,
        #[arg(short = 'n', long, default_value_t = 5)]
        n: usize,
    },
}

#[derive(Subcommand)]
enum GithubCmd {
    /// Show public repository metadata.
    Repo { owner_repo: String },
    /// Fetch and decode a repository README.
    Readme { owner_repo: String },
    /// List open issues, excluding pull requests.
    Issues {
        owner_repo: String,
        #[arg(short = 'n', long, default_value_t = 10)]
        n: usize,
    },
}

#[derive(clap::Args)]
struct SocialWebOptions {
    /// Search public links via DuckDuckGo and optional Bing fallback without cookies. Requires a query.
    #[arg(long)]
    web: bool,
    /// Maximum indexed results (1–20, default 5).
    #[arg(short = 'n', long, requires = "web")]
    n: Option<usize>,
}

#[derive(Subcommand)]
enum SocialCmd {
    /// Search Twitter/X posts or read the timeline (timeline requires cookies).
    Twitter {
        query: Option<String>,
        #[command(flatten)]
        options: SocialWebOptions,
    },
    /// Search Reddit. See `rscraper setup reddit` for OAuth configuration.
    Reddit {
        query: String,
        #[arg(short = 'n', long, default_value_t = 10)]
        n: usize,
        /// Search indexed posts via DuckDuckGo and optional Bing fallback without Reddit credentials.
        #[arg(long)]
        web: bool,
    },
    /// Public Bilibili video search.
    Bilibili {
        query: String,
        #[arg(short = 'n', long, default_value_t = 5)]
        n: usize,
        /// Search indexed videos via DuckDuckGo and optional Bing fallback instead of Bilibili.
        #[arg(long)]
        web: bool,
    },
    /// Search Xiaohongshu notes using local cookies or the public web index.
    Xiaohongshu {
        query: String,
        #[command(flatten)]
        options: SocialWebOptions,
    },
    /// Search LinkedIn profiles using local cookies or the public web index.
    Linkedin {
        query: String,
        #[command(flatten)]
        options: SocialWebOptions,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    let json_requested = std::env::args_os()
        .skip(1)
        .take_while(|argument| argument != "--")
        .any(|argument| argument == "--json");
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            let exit_code = error.exit_code();
            if output::emit_cli_parse_error(json_requested, &error).is_err() {
                return ExitCode::FAILURE;
            }
            return if exit_code == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(u8::try_from(exit_code).unwrap_or(1))
            };
        }
    };
    match run(&cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if output::emit_error(cli.json, &error).is_err() {
                return ExitCode::FAILURE;
            }
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: &Cli) -> Result<()> {
    let Some(command) = &cli.command else {
        return print_cheatsheet(cli.json);
    };

    if let Cmd::Doctor { live } = command {
        let local_context = AppContext::try_diagnostic()?;
        let live_context = if *live {
            Some(AppContext::try_default()?)
        } else {
            None
        };
        let report = doctor::run(
            &local_context,
            live_context.as_ref(),
            doctor::DoctorOptions::standard(*live),
        )
        .await?;
        let human = output::render_doctor(&report);
        return output::emit_value(cli.json, &report, &human);
    }

    let context = AppContext::try_default()?;
    match command {
        Cmd::Get { target, n } => smart_get(&context, target, *n, cli.json).await,
        Cmd::Read { url } => {
            let response = web::read(&context, url).await?;
            let human = output::render_read(&response);
            output::emit_value(cli.json, &response, &human)
        }
        Cmd::Search { query, n, scrape } => {
            let response = web::search(&context, query, *n, *scrape).await?;
            let human = output::render_search(&response);
            output::emit_value(cli.json, &response, &human)
        }
        Cmd::Youtube(command) => match command {
            YoutubeCmd::Subs { video, web } => {
                youtube::subs_with_options(&context, video, cli.json, *web).await
            }
            YoutubeCmd::Search { query, n } => {
                validate_count(*n, 100, "YouTube result count")?;
                youtube::search_with_context(&context, query, *n, cli.json).await
            }
        },
        Cmd::Github(command) => match command {
            GithubCmd::Repo { owner_repo } => {
                let response = github::repo(&context, owner_repo).await?;
                let human = output::render_repo(&response);
                output::emit_value(cli.json, &response, &human)
            }
            GithubCmd::Readme { owner_repo } => {
                let response = github::readme(&context, owner_repo).await?;
                let human = response.readme.clone();
                output::emit_value(cli.json, &response, &human)
            }
            GithubCmd::Issues { owner_repo, n } => {
                let response = github::issues(&context, owner_repo, *n).await?;
                let human = output::render_issues(&response);
                output::emit_value(cli.json, &response, &human)
            }
        },
        Cmd::Rss { url } => rss::parse_with_context(&context, url, cli.json).await,
        Cmd::Social(command) => match command {
            SocialCmd::Twitter { query, options } => {
                if options.web {
                    let query = query.as_deref().ok_or_else(|| {
                        Error::InvalidInput("Twitter --web requires a search query".into())
                    })?;
                    return indexed_social(
                        &context,
                        social::WebPlatform::Twitter,
                        query,
                        options,
                        cli.json,
                    )
                    .await;
                }
                let response = social::twitter(&context, query.as_deref()).await?;
                let human = response.content.clone();
                output::emit_value(cli.json, &response, &human)
            }
            SocialCmd::Reddit {
                query,
                n,
                web: true,
            } => {
                let response = social::reddit_web(&context, query, *n).await?;
                let human = if response.results.is_empty() {
                    "No indexed Reddit posts found.".into()
                } else {
                    output::render_search(&response)
                };
                output::emit_value(cli.json, &response, &human)
            }
            SocialCmd::Reddit {
                query,
                n,
                web: false,
            } => {
                let response = social::reddit(&context, query, *n).await?;
                let human = output::render_reddit(&response);
                output::emit_value(cli.json, &response, &human)
            }
            SocialCmd::Bilibili { query, n, web } => {
                let response = if *web {
                    social::bilibili_web(&context, query, *n).await?
                } else {
                    social::bilibili(&context, query, *n).await?
                };
                let human = if *web && response.results.is_empty() {
                    "No indexed Bilibili video links found.".into()
                } else {
                    output::render_bilibili(&response)
                };
                output::emit_value(cli.json, &response, &human)
            }
            SocialCmd::Xiaohongshu { query, options } => {
                if options.web {
                    return indexed_social(
                        &context,
                        social::WebPlatform::Xiaohongshu,
                        query,
                        options,
                        cli.json,
                    )
                    .await;
                }
                let response = social::xiaohongshu(&context, query).await?;
                let human = response.content.clone();
                output::emit_value(cli.json, &response, &human)
            }
            SocialCmd::Linkedin { query, options } => {
                if options.web {
                    return indexed_social(
                        &context,
                        social::WebPlatform::Linkedin,
                        query,
                        options,
                        cli.json,
                    )
                    .await;
                }
                let response = social::linkedin(&context, query).await?;
                let human = response.content.clone();
                output::emit_value(cli.json, &response, &human)
            }
        },
        Cmd::Setup { platform } => {
            let response = social::setup(&context, platform)?;
            let human = output::render_setup(&response);
            output::emit_value(cli.json, &response, &human)
        }
        Cmd::Doctor { .. } => unreachable!("doctor was handled before default context creation"),
    }
}

async fn indexed_social(
    context: &AppContext,
    platform: social::WebPlatform,
    query: &str,
    options: &SocialWebOptions,
    json: bool,
) -> Result<()> {
    let count = options.n.unwrap_or(web::DEFAULT_SEARCH_RESULTS);
    let response = platform
        .search_with_endpoints(context, query, count, &web::SearchEndpoints::default())
        .await?;
    let human = output::render_search(&response);
    output::emit_value(json, &response, &human)
}

async fn smart_get(
    context: &AppContext,
    target: &str,
    count: usize,
    json_output: bool,
) -> Result<()> {
    let target = target.trim();
    if let Some(video_id) = youtube::extract_video_id(target) {
        return youtube::subs_with_context(context, &video_id, json_output).await;
    }
    if target.split_once(':').is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    }) {
        if rss::looks_like_feed(target) {
            return rss::parse_with_context(context, target, json_output).await;
        }
        let response = web::read(context, target).await?;
        let human = output::render_read(&response);
        return output::emit_value(json_output, &response, &human);
    }
    let response = web::search(context, target, count, false).await?;
    let human = output::render_search(&response);
    output::emit_value(json_output, &response, &human)
}

fn validate_count(value: usize, maximum: usize, name: &str) -> Result<()> {
    if !(1..=maximum).contains(&value) {
        return Err(Error::InvalidInput(format!("{name} must be between 1 and {maximum}")).into());
    }
    Ok(())
}

fn print_cheatsheet(json_output: bool) -> Result<()> {
    let text = r#"rScrapper — secure bounded internet services

  get <url-or-query>        Smart router: page / YouTube / RSS / search
  read <url>                Web page to bounded Markdown
  search <query> [-n N]     DuckDuckGo search with Bing fallback
  youtube subs <video> [--web]  Subtitles with optional public transcript fallback
  youtube search <query>    Search YouTube videos
  github repo <owner/repo>  Repository metadata
  github readme <owner/repo> Decode a README
  github issues <owner/repo> Open issues excluding pull requests
  rss <feed-url>            Parse RSS/Atom/JSON Feed
  social <platform> ...     Reddit, Bilibili, and authenticated adapters
  setup <platform>          Create private cookie setup instructions
  doctor [--live]           Local checks; external reachability is opt-in

Flags: --json   Environment: RSCRAPER_HOME"#;
    output::emit_json_value(json_output, &json!({ "commands": text }), text)
}
