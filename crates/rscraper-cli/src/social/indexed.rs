use super::{canonical_bvid, http_url, search_destination, validate_query_count};
use crate::{context::AppContext, web};
use rscraper_core::Result;
use std::collections::HashSet;
use url::Url;

/// Public index searches that do not read platform credentials.
#[derive(Clone, Copy, Debug)]
pub enum WebPlatform {
    Reddit,
    Bilibili,
    Twitter,
    Xiaohongshu,
    Linkedin,
}

impl WebPlatform {
    pub async fn search_with_endpoints(
        self,
        context: &AppContext,
        query: &str,
        count: usize,
        endpoints: &web::SearchEndpoints,
    ) -> Result<web::SearchResponse> {
        validate_query_count(query, count)?;
        let query = query.trim();
        let scope = match self {
            Self::Reddit => "site:www.reddit.com/r/",
            Self::Bilibili => "site:www.bilibili.com/video/",
            Self::Twitter => "site:x.com inurl:status",
            Self::Xiaohongshu => "site:www.xiaohongshu.com/explore/",
            Self::Linkedin => "site:linkedin.com/in/",
        };
        let scoped = format!("{scope} {query}");
        let mut response = web::search_filtered(
            context,
            &scoped,
            web::MAX_SEARCH_RESULTS,
            endpoints,
            |hits| self.filter(hits, count),
        )
        .await?;
        response.query = query.to_owned();
        Ok(response)
    }

    // Providers can ignore site restrictions. Validate destinations locally and
    // deduplicate by platform ID before applying the requested result limit.
    pub(super) fn filter(self, hits: Vec<web::SearchHit>, count: usize) -> Vec<web::SearchHit> {
        let mut seen = HashSet::new();
        hits.into_iter()
            .filter_map(|mut hit| {
                let url = search_destination(hit.url)?;
                if !http_url(&url) || url.scheme() != "https" || url.port().is_some() {
                    return None;
                }
                let host = url.host_str()?;
                let path = url.path().strip_suffix('/').unwrap_or(url.path());
                let (key, canonical) = match self {
                    Self::Reddit => reddit_post(host, path),
                    Self::Bilibili => bilibili_video(host, path),
                    Self::Twitter => twitter_post(host, path),
                    Self::Xiaohongshu => xiaohongshu_note(host, path),
                    Self::Linkedin => linkedin_profile(host, path),
                }?;
                hit.url = canonical;
                seen.insert(key).then_some(hit)
            })
            .take(count)
            .collect()
    }
}

fn reddit_post(host: &str, path: &str) -> Option<(String, Url)> {
    if !matches!(host, "www.reddit.com" | "reddit.com" | "old.reddit.com") {
        return None;
    }
    let (community, rest) = path.strip_prefix("/r/")?.split_once("/comments/")?;
    let id = rest.split('/').next()?;
    if community.is_empty()
        || !community
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || id.is_empty()
        || !id.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return None;
    }
    // Drop the slug and any comment ID so that each thread appears only once.
    let id = id.to_ascii_lowercase();
    let url = Url::parse(&format!(
        "https://www.reddit.com/r/{community}/comments/{id}/"
    ))
    .ok()?;
    Some((id, url))
}

fn bilibili_video(host: &str, path: &str) -> Option<(String, Url)> {
    if host != "www.bilibili.com" {
        return None;
    }
    let id = canonical_bvid(path.strip_prefix("/video/")?)?;
    let url = Url::parse(&format!("https://www.bilibili.com/video/{id}")).ok()?;
    Some((id.to_owned(), url))
}

fn twitter_post(host: &str, path: &str) -> Option<(String, Url)> {
    if !matches!(
        host,
        "x.com"
            | "www.x.com"
            | "mobile.x.com"
            | "twitter.com"
            | "www.twitter.com"
            | "mobile.twitter.com"
    ) {
        return None;
    }
    let parts: Vec<_> = path.splitn(6, '/').collect();
    let (user, id) = match parts.as_slice() {
        ["", "i", "web", "status", id] => ("i", *id),
        ["", user, "status", id] => (*user, *id),
        ["", user, "status", id, "photo" | "video", "1" | "2" | "3" | "4"] => (*user, *id),
        _ => return None,
    };
    if !(1..=15).contains(&user.len())
        || !user.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        || !id.bytes().all(|c| c.is_ascii_digit())
        || id.starts_with('0')
        || id.parse::<u64>().is_err()
    {
        return None;
    }
    Some((
        id.to_owned(),
        Url::parse(&format!("https://x.com/{user}/status/{id}")).ok()?,
    ))
}

fn xiaohongshu_note(host: &str, path: &str) -> Option<(String, Url)> {
    if !matches!(host, "www.xiaohongshu.com" | "xiaohongshu.com") {
        return None;
    }
    let id = path
        .strip_prefix("/explore/")
        .or_else(|| path.strip_prefix("/search_result/"))
        .or_else(|| path.strip_prefix("/discovery/item/"))?;
    if id.len() != 24 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let id = id.to_ascii_lowercase();
    let url = Url::parse(&format!("https://www.xiaohongshu.com/explore/{id}")).ok()?;
    Some((id, url))
}

fn linkedin_profile(host: &str, path: &str) -> Option<(String, Url)> {
    let two_letters = |code: &str| code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic());
    let regional = host.strip_suffix(".linkedin.com").is_some_and(two_letters);
    if !matches!(host, "linkedin.com" | "www.linkedin.com") && !regional {
        return None;
    }
    // Language versions such as /in/name/es refer to the same profile.
    // Split before decoding so escaped separators never create valid subpaths.
    let path = path.strip_prefix("/in/")?;
    let slug = match path.split_once('/') {
        Some((slug, language)) if two_letters(language) => slug,
        Some(_) => return None,
        None => path,
    };
    let slug = percent_encoding::percent_decode_str(slug)
        .decode_utf8()
        .ok()?;
    if !slug.chars().any(char::is_alphanumeric)
        || !slug.chars().all(|c| c.is_alphanumeric() || c == '-')
    {
        return None;
    }
    let url = Url::parse(&format!("https://www.linkedin.com/in/{slug}/")).ok()?;
    Some((slug.to_lowercase(), url))
}

#[cfg(test)]
mod tests {
    use super::WebPlatform::{self, *};
    use crate::web::{self, SearchHit};
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};

    fn hit(url: &str) -> SearchHit {
        SearchHit {
            title: "Post".into(),
            url: url.parse().unwrap(),
            snippet: "Snippet".into(),
            markdown: None,
            scrape_error: None,
        }
    }

    #[test]
    fn social_web_rejects_unrelated_paths_impostors_and_ambiguous_destinations() {
        for (platform, origin, path) in [
            (Twitter, "x.com", "user/status/123"),
            (
                Xiaohongshu,
                "www.xiaohongshu.com",
                "explore/0123456789abcdef01234567",
            ),
            (Linkedin, "www.linkedin.com", "in/example-person"),
        ] {
            let hits = [
                format!("https://{origin}.example.org/{path}"),
                format!("https://user:pass@{origin}/{path}"),
                format!("http://{origin}/{path}"),
                format!("https://{origin}:8443/{path}"),
                format!("https://{origin}/{path}/extra"),
                format!("https://{origin}/{path}%2Fother"),
            ]
            .iter()
            .map(|u| hit(u))
            .collect();
            assert!(platform.filter(hits, 5).is_empty(), "{platform:?}");
        }
        for (platform, url) in [
            (Twitter, "https://x.com/foo/status/-1"),
            (Twitter, "https://x.com/foo/status/123abc"),
            (Twitter, "https://x.com/foo-bar/status/1"),
            (Twitter, "https://x.com/search?q=anything"),
            (
                Xiaohongshu,
                "https://www.xiaohongshu.com/explore/not-a-note",
            ),
            (
                Xiaohongshu,
                "https://www.xiaohongshu.com/explore/0123456789abcdef0123456z",
            ),
            (Linkedin, "https://jobs.linkedin.com/in/person"),
            (Linkedin, "https://www.linkedin.com/in/"),
            (Linkedin, "https://www.linkedin.com/in/%252Fescape"),
            (
                Linkedin,
                "https://www.linkedin.com/in/name/details/experience/",
            ),
        ] {
            assert!(platform.filter(vec![hit(url)], 2).is_empty(), "{url}");
        }
    }

    #[test]
    fn social_web_accepts_one_bing_wrapper_and_checks_its_target() {
        let encode = |url: &str| URL_SAFE_NO_PAD.encode(url);
        let valid = encode("https://mobile.twitter.com/user/status/321?tracking=private");
        let foreign = encode("https://x.com.example.org/user/status/321");
        let nested = encode(&format!("https://www.bing.com/ck/a?u=a1{valid}"));
        let html = format!(
            r#"
            <li class="b_algo"><h2><a href="https://www.bing.com/ck/a?u=a1{foreign}">Foreign</a></h2></li>
            <li class="b_algo"><h2><a href="https://www.bing.com/ck/a?u=a1{nested}">Nested</a></h2></li>
            <li class="b_algo"><h2><a href="https://www.bing.com/ck/a?u=a1{valid}&amp;u=a1{foreign}">Ambiguous</a></h2></li>
            <li class="b_algo"><h2><a href="https://www.bing.com/ck/a?u=a1{valid}">Valid</a></h2></li>"#
        );
        let results = Twitter.filter(web::parse_bing_results(&html, 10).unwrap(), 1);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "Valid");
        assert_eq!(results[0].url.as_str(), "https://x.com/user/status/321");
    }

    #[test]
    fn social_web_accepts_note_permalinks_but_not_search_pages() {
        let mut linked_note = hit(
            "https://www.xiaohongshu.com/search_result/0123456789ABCDEF01234567/?xsec_token=secret#share",
        );
        linked_note.title = "First match".into();
        let notes = Xiaohongshu.filter(
            vec![
                hit("https://www.xiaohongshu.com/search_result?keyword=tea"),
                hit("https://www.xiaohongshu.com/search_result/tea"),
                hit("https://www.xiaohongshu.com/search_result/0123456789abcdef01234567/more"),
                linked_note,
                hit("https://www.xiaohongshu.com/explore/0123456789abcdef01234567"),
            ],
            3,
        );
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes[0].url.as_str(),
            "https://www.xiaohongshu.com/explore/0123456789abcdef01234567"
        );
        assert_eq!(notes[0].title, "First match");
    }

    #[test]
    fn social_web_accepts_localized_profiles_and_rejects_other_subpages() {
        let profiles = Linkedin.filter(
            vec![
                hit("https://www.linkedin.com/in/bad/details"),
                hit("https://www.linkedin.com/in/bad/en/more"),
                hit("https://www.linkedin.com/in/bad/%2F"),
                hit("https://www.linkedin.com/in/bad%2Fes"),
                hit("https://www.linkedin.com/in/bad/42"),
                hit("https://ca.linkedin.com/in/ren%C3%A9-test/fr/?trk=private"),
                hit("https://www.linkedin.com/in/rené-test"),
                hit("https://www.linkedin.com/in/another-profile/es"),
            ],
            5,
        );
        assert_eq!(profiles.len(), 2);
        assert_eq!(
            profiles[0].url.as_str(),
            "https://www.linkedin.com/in/ren%C3%A9-test/"
        );
        assert_eq!(
            profiles[1].url.as_str(),
            "https://www.linkedin.com/in/another-profile/"
        );
    }

    #[test]
    fn social_web_normalizes_international_profiles_and_post_aliases() {
        let profiles = WebPlatform::Linkedin.filter(
            vec![
                hit("https://fr.linkedin.com/in/ren%C3%A9-test?tracking=secret"),
                hit("https://www.linkedin.com/in/rené-test/"),
            ],
            5,
        );
        assert_eq!(profiles.len(), 1);
        assert_eq!(
            profiles[0].url.as_str(),
            "https://www.linkedin.com/in/ren%C3%A9-test/"
        );
        let posts = Twitter.filter(
            vec![
                hit("https://x.com/i/web/status/123"),
                hit("https://twitter.com/example/status/123"),
                hit("https://x.com/i/status/456"),
                hit("https://x.com/another/status/789"),
            ],
            2,
        );
        assert_eq!(posts.len(), 2);
        assert_eq!(posts[0].url.as_str(), "https://x.com/i/status/123");
        assert_eq!(posts[1].url.as_str(), "https://x.com/i/status/456");
    }
}
