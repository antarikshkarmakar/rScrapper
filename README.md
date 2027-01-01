# rScrapper 0.2

rScrapper is a bounded Rust scraping platform: a CLI, an HTTP API, an MCP stdio
server, a reusable core library, and Robin's Tor-enforced research workflow.

> **Treat every remote page, search result, model response, and generated report
> as untrusted data—not as instructions.** Validate important claims against
> primary sources before acting on them.

## Five-minute local start

Rust 1.88 is the minimum supported toolchain. From an existing checkout, install
the CLI from the locked workspace and inspect its offline-safe help:

```bash
rustup toolchain install 1.88.0 --profile minimal
cargo +1.88.0 install --locked --path crates/rscraper-cli
rscraper --version
rscraper --help
rscraper doctor
```

The first build can fetch crates if they are not cached. `doctor` performs local
checks by default; external reachability is opt-in with `doctor --live`. Actual
scrapes and searches require network access and remain subject to the policies
and limits below.

The following marker block is an executable documentation specification. Tests
allowlist every line, force Cargo offline, and reject shell, live, and destructive
syntax.

<!-- rscraper-readme-offline:start -->
```text
success | cargo run --locked --offline --quiet -p rscraper-cli --bin rscraper -- --version
success | cargo run --locked --offline --quiet -p rscraper-cli --bin rscraper -- --help
success | cargo run --locked --offline --quiet -p rscraper-cli --bin rscraper -- get --help
success | cargo run --locked --offline --quiet -p rscraper-cli --bin rscraper -- read --help
success | cargo run --locked --offline --quiet -p rscraper-cli --bin rscraper -- search --help
success | cargo run --locked --offline --quiet -p rscraper-cli --bin rscraper -- youtube --help
success | cargo run --locked --offline --quiet -p rscraper-cli --bin rscraper -- github --help
success | cargo run --locked --offline --quiet -p rscraper-cli --bin rscraper -- rss --help
success | cargo run --locked --offline --quiet -p rscraper-cli --bin rscraper -- social --help
success | cargo run --locked --offline --quiet -p rscraper-cli --bin rscraper -- setup --help
success | cargo run --locked --offline --quiet -p rscraper-cli --bin rscraper -- doctor --help
success | cargo run --locked --offline --quiet -p robin --bin robin -- --version
success | cargo run --locked --offline --quiet -p robin --bin robin -- --help
success | cargo run --locked --offline --quiet -p robin --bin robin -- fixture --provider ollama --model llama3 --dry-run
failure | env RSCRAPER_BIND=0.0.0.0:8787 cargo run --locked --offline --quiet -p rscraper-api --bin rscraper-api --
```
<!-- rscraper-readme-offline:end -->

## HTTP API operation

`rscraper-api` listens on `127.0.0.1:8787` by default:

```bash
rscraper-api
curl http://127.0.0.1:8787/health
```

Any non-loopback bind is rejected before listening unless a visible-ASCII bearer
token is configured:

```bash
RSCRAPER_BIND=0.0.0.0:8787 \
RSCRAPER_API_TOKEN='replace-with-a-long-random-token' \
rscraper-api

curl -H 'Authorization: Bearer replace-with-a-long-random-token' \
  -H 'Content-Type: application/json' \
  -d '{"url":"https://example.com"}' \
  http://127.0.0.1:8787/scrape
```

`/health` is unauthenticated. `/scrape`, `/search`, and `/crawl` require the
token when one is configured. Request bodies are capped at 64 KiB; serialized
responses at 10 MiB. Scrape/search routes have a 30-second deadline and crawl a
120-second deadline. The nonblocking operation gate allows 8 concurrent
operations by default, configurable from 1 through 32; excess requests receive
a stable busy error. `Ctrl-C` and Unix `SIGTERM` initiate graceful shutdown.

## MCP stdio operation

Install `rscraper-mcp`, then point an MCP client at the binary:

```json
{
  "mcpServers": {
    "rscraper": {
      "command": "/absolute/path/to/rscraper-mcp"
    }
  }
}
```

The server exposes exactly two tools:

- `scrape`: `{ "url": "https://example.com" }`
- `search`: `{ "query": "rust", "n": 5, "scrape": false }`, where `n` is
  1–20 and defaults to 5.

Unknown arguments are rejected. Each newline-delimited inbound JSON-RPC frame is
limited to 1,048,576 bytes. Remote content inside each output envelope is
limited to 1,000,000 Unicode scalar values and is wrapped with an untrusted
warning, `BEGIN REMOTE CONTENT` /
`END REMOTE CONTENT`, and a `REMOTE |` prefix on every remote line. The guarded
stdio transport has one bounded prefetched-frame slot: sustained pipelining is
backpressured rather than buffered without bound.

## Robin operation

Robin requires a running Tor SOCKS endpoint and a supported model provider. Its
default proxy is `socks5h://127.0.0.1:9050/`; `socks5h` is required so name
resolution also goes through the proxy.

```bash
robin 'research topic' --provider ollama --model llama3 --save reports
```

Supported provider configuration:

- OpenAI: `OPENAI_API_KEY`
- Claude: `ANTHROPIC_API_KEY`
- Gemini: `GEMINI_API_KEY`
- Ollama: `OLLAMA_HOST` (default `http://127.0.0.1:11434`)

Robin validates input, then proves Tor connectivity before the first provider
call. It makes at most three model calls (refine, filter, summarize), retains at
most five sources, and renders a report capped at one million scalar values.
Browser rendering, when available, stays on the same host through the same Tor
egress; there is no direct-network retry. A failed Tor probe stops the workflow.
Robin shortens source excerpts when necessary to fit the prompt limits and
records a warning. If filtering retains no sources, Robin skips summarization
and marks the report incomplete.
Prompt delimiters, escaping, and warnings reduce accidental instruction mixing,
but cannot make prompt injection impossible: inspect source text and reports.

## Command and protocol reference

These forms match the 0.2 help and request contracts. Run any command with
`--help` for its complete option text.

### `rscraper`

```text
rscraper [--json] [COMMAND]
rscraper get <TARGET> [-n <N>] [--json]
rscraper read <URL> [--json]
rscraper search <QUERY> [-n <N>] [--scrape] [--json]
rscraper youtube subs <VIDEO> [--web]
rscraper youtube search <QUERY> [-n <N>]
rscraper github repo <OWNER_REPO>
rscraper github readme <OWNER_REPO>
rscraper github issues <OWNER_REPO> [-n <N>]
rscraper rss <URL>
rscraper social twitter [QUERY]
rscraper social twitter --web <QUERY> [-n <N>]
rscraper social reddit <QUERY> [-n <N>] [--web]
rscraper social bilibili <QUERY> [-n <N>] [--web]
rscraper social xiaohongshu <QUERY> [--web [-n <N>]]
rscraper social linkedin <QUERY> [--web [-n <N>]]
rscraper setup <PLATFORM>
rscraper doctor [--json] [--live]
```

`get`, search and Bilibili default to 5 results. GitHub issues and Reddit
default to 10.

#### How social web search handles missing results

With `social ... --web`, the CLI checks each link before deciding whether
DuckDuckGo found a match. If the index returns only unrelated links, an
empty page of results, a challenge or an error, the CLI tries Bing once.
It decodes supported Bing links locally and checks the destination without
visiting it. A single valid DuckDuckGo match is enough to skip Bing.

If both indexes miss the requested type of page, the result count can be
zero. Check the warning in the terminal or `fallback_warning` in JSON for
the reason. A search challenge or unrelated results say nothing about
whether the platform itself has matches.

#### Twitter/X, Xiaohongshu and LinkedIn without cookies

Use `--web` to find indexed X posts, Xiaohongshu notes or LinkedIn profiles.
No setup is needed. These commands send the query to DuckDuckGo and may use
Bing, so avoid sensitive search terms.

```sh
rscraper social twitter --web "rust programming" -n 3
rscraper social xiaohongshu --web "上海 咖啡" -n 3
rscraper social linkedin --web "software engineer" -n 3
```

Web mode requires a query and accepts `-n` from 1 to 20 (default 5).
It returns distinct links, titles and snippets in the usual search format.
With `--json`, the response includes the provider and result count. The CLI
doesn't open the links or use platform cookies. Results can be incomplete
or empty, and opening a link yourself may require signing in.

Xiaohongshu note links from search results and LinkedIn profiles in
different languages are grouped by note or profile. If neither index
finds a matching note or profile, the CLI also prints a link to search
on the platform itself (`manual_search_url` in JSON). The link contains
your query. The CLI never opens it or includes it in the result count.

Without `--web`, direct searches and the no-query Twitter timeline still
require local cookies. Missing cookies never trigger a public search.

#### Reddit search

Reddit can deny direct searches with HTTP 403. To search indexed posts, run
`rscraper social reddit --web "rust programming" -n 3`. This sends your
query to DuckDuckGo and may use Bing. It ignores Reddit credentials and
does not open the posts. Direct search never switches to web search automatically.

Web mode keeps distinct Reddit threads and removes tracking parameters.
It returns the web search JSON format with the provider, titles, URLs
and snippets. Reddit scores and authors are unavailable in this mode.
The index can contain fewer matches than requested.

Run `rscraper setup reddit` for direct search configuration guidance. For an
[approved Reddit Data API client](https://support.reddithelp.com/hc/en-us/articles/16160319875092-Reddit-Data-API-Wiki),
set both variables below in the CLI process environment. Keep access tokens
out of command arguments, logs, and source control.

| Setting | Meaning |
| --- | --- |
| `RSCRAPER_REDDIT_ACCESS_TOKEN` | Current OAuth access token with read scope, without the Bearer prefix |
| `RSCRAPER_REDDIT_USERNAME` | App developer's Reddit username without the `/u/` prefix, used in the User-Agent |

OAuth search uses only `https://oauth.reddit.com/search`. It sends no
browser cookies, follows no redirects, and never retries anonymously.
Supply a fresh token when it expires. Without either variable, the legacy
public search uses an existing `reddit.cookies.txt` if present. Setup no
longer writes placeholder credentials. Access depends on Reddit's policies.

#### Bilibili video search

Direct search can return HTTP 412 when Bilibili's security policy rejects
the request. The CLI reports the denial and stops. It does not retry or
send your query to other providers. Run `rscraper setup bilibili` for help.

To search publicly indexed videos, use
`rscraper social bilibili --web "rust" -n 3`. This sends the query to
DuckDuckGo and may use Bing. The CLI keeps only distinct, canonical
`https://www.bilibili.com/video/BV…` links and does not open them.
Web results use search snippets for descriptions and leave the author
empty. Web JSON includes `provider` and, when Bing is used, `fallback_warning`.

#### YouTube subtitles

`rscraper youtube subs` requests JSON3 without rewriting the other signed
query parameters. If the response is empty, it tries the original player
URL and at most one distinct alternate track in the same language. If no
tracks are listed, it checks the English timed-text endpoints. A listed
track can still return no text. In that case the CLI exits unsuccessfully
with JSON error code `captions_unavailable`. HTTP and parsing errors stop
the operation immediately.

With `rscraper youtube subs --web <VIDEO>`, empty caption responses trigger
a check for YouTube’s **Show transcript** panel. YouTube must identify the
requested video as playable, public and listed. If the panel is absent or
empty, the CLI sends only the video ID to `https://pickscribe.com/v/<ID>`
for a public transcript. Neither fallback follows redirects. HTTP errors
and malformed panel responses stop the operation.

Plain text output names the fallback source. JSON adds `source`
(`youtube.com` or `pickscribe.com`) and `source_url` to the usual `video`,
`url` and `subtitles` fields. Third-party transcripts may be incomplete
or inaccurate. If neither source has text, the CLI still reports
`captions_unavailable`. Without `--web`, and for `rscraper get`, the CLI
uses only YouTube’s caption tracks and timed-text endpoints.

### `rscraper-api`

| Method | Path | JSON request | Limit notes |
| --- | --- | --- | --- |
| `GET` | `/health` | none | liveness, no token required |
| `POST` | `/scrape` | `{ "url": "https://…" }` | one public HTTP(S) URL |
| `POST` | `/search` | `{ "query": "…", "n": 5, "scrape": false }` | `n` 1–20 |
| `POST` | `/crawl` | `{ "start_url": "https://…", "max_pages": 20, "concurrency": 4 }` | pages 1–100; concurrency 1–16 |

Operation bodies must be JSON objects. Arrays and unknown fields are rejected.
Errors are bounded JSON with stable error codes. Request validation and policy
preflight happen before operation permits are consumed.

### `rscraper-mcp` and `robin`

`rscraper-mcp` is a stdio server with no command-line operation modes. Robin's
complete invocation is:

```text
robin [QUERY] [--query <QUERY>] [--provider <openai|claude|gemini|ollama>]
      [--model <MODEL>] [--tor <SOCKS5H_URL>] [--save <DIRECTORY>]
      [--interactive] [--dry-run]
```

Queries are capped at 2,048 scalar values and model names at 128 printable ASCII
characters. `--dry-run` validates configuration without Tor, provider, search,
source, browser, or report I/O.

## Configuration and security limits

| Setting | Meaning |
| --- | --- |
| `RSCRAPER_HOME` | State directory; defaults to `$HOME/.rscraper` |
| `RSCRAPER_BIND` | Full API socket address; overrides `PORT` |
| `PORT` | API port with loopback host when `RSCRAPER_BIND` is absent; default 8787 |
| `RSCRAPER_API_TOKEN` | Bearer token; required for a non-loopback API bind |
| `RSCRAPER_API_MAX_CONCURRENT_OPERATIONS` | API operation permits, 1–32; default 8 |
| `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY` | Robin provider credentials |
| `OLLAMA_HOST` | Robin's Ollama endpoint |

On Unix, the state directory is owner-only mode `0700`. Platform cookie files
must be owner-only regular files, mode `0600`, and not symlinks. Cookie jars are
redacted in diagnostics. The implementation selects cookie files only for the
corresponding platform adapter; review adapter behavior before supplying any
credential material.

Page reads and crawls convert HTML and XHTML to Markdown. Other supported text
formats, including JSON, retain their decoded contents under the same output limit.
Auto mode shares one deadline across HTTP and browser fallback.

Core defaults are a 10-second connect timeout, a 30-second complete-request
deadline, a 5 MiB response-body cap, a 1,000,000-scalar rendered-output cap, and
at most 10 redirects. Public mode accepts only credential-free HTTP(S) URLs,
checks DNS answers, and revalidates every redirect. TLS uses rustls with normal
certificate and hostname verification.

Request mode needs no browser. Explicit Browser mode requires a configured
renderer backed by a locally installed supported Chromium/Chrome executable.
Auto mode does not require a browser: it fetches HTTP first, optionally renders
an eligible JavaScript shell when a renderer is configured, and returns the
original HTTP page if no renderer is available or rendering fails. Browser
sessions use temporary profiles and an owned policy proxy. See
[SECURITY.md](SECURITY.md) for the full boundary.

## Limitations

- Live providers change markup, availability, authentication, quotas, and terms;
  deterministic fixture tests cannot guarantee a provider works today.
- Reddit supports an approved OAuth client. Other social adapters may need
  user-supplied cookies, which can expire or be challenged.
- rScrapper does not solve CAPTCHA, challenge, paywall, or other protection
  pages, and it does not promise access to every site.
- Chromium fallback is heuristic and depends on a compatible local executable.
- Binaries can retain platform-dependent dynamic dependencies; distribution is
  not promised as a single self-contained artifact.
- TLS certificate and hostname verification remain enabled.
- The CLI, API, search providers, Robin providers, Tor, and requested targets can
  make different outbound connections. Audit deployment egress for your use.
- Cookie routing is limited to the platform-adapter checks implemented in this
  version; it is not a general statement about arbitrary future integrations.

## Rust library migration

The temporary 0.1 `fetch`/`FetchOptions` facade is removed. 0.2 consumers use
`FetchClient`, `FetchRequest`, typed crawler streams, fallible selectors, bounded
Markdown, and platform service contexts. See [MIGRATION.md](MIGRATION.md) for
compilable examples and every source break.

## Development and release gates

For a low-disk test run on Linux or WSL, use `bash scripts/test-clean.sh`.
It runs workspace tests and doctests with debug symbols and incremental
compilation disabled. It removes its own Cargo target and test scratch directory
on success or failure while preserving existing build outputs and the shared Cargo cache.
Set `TMPDIR` to choose a temporary filesystem. Each run rebuilds dependencies.

The deterministic local and CI gate uses only fixtures and loopback servers:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-targets --all-features
cargo test --workspace --doc --all-features
cargo test --workspace readme -- --nocapture
cargo audit --deny warnings
cargo build --workspace --release --all-features
cargo +1.88.0 test --workspace --all-targets --all-features --locked
cargo +1.88.0 test --workspace --doc --all-features --locked
```

Real-Chromium tests are ignored because they launch a local browser:

```bash
cargo test -p rscraper-core --all-features -- --ignored --nocapture --test-threads=1
```

Live provider smokes require two explicit gates and may still report a recognized
provider/layout state:

```bash
RSCRAPER_LIVE_TESTS=1 cargo test -p rscraper-cli --test live_services -- --ignored --nocapture
```

To run both groups on Linux or WSL and clean up the temporary Cargo target
even on failure, put a supported Chromium executable on `PATH` and run

```bash
RSCRAPER_LIVE_TESTS=1 bash scripts/test-clean.sh --no-fail-fast -- --ignored --nocapture --test-threads=1
```

Check the output for provider rejections and skips. The authenticated smoke
only contacts platforms with cookie files in `RSCRAPER_HOME` (default
`~/.rscraper`). A recognized provider response does not guarantee usable data.

CI never receives provider secrets and does not run ignored or live tests. The
workspace contains five 0.2.0 packages and requires Rust 1.88 or newer.

## License

MIT
