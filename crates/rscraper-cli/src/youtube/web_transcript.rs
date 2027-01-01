//! Opt-in public transcripts. Only a validated video ID leaves the YouTube flow.
use super::{is_valid_video_id, CaptionsUnavailable, TranscriptTooLong, MAX_CAPTION_CHARS};
use crate::{context::AppContext, web};
use anyhow::Result;
use rscraper_core::{Error, FetchRequest, FetchStep};
use scraper::{Html, Selector};
use serde_json::Value;
use url::Url;

pub(super) async fn fetch(context: &AppContext, id: &str) -> Result<(Url, String)> {
    if !is_valid_video_id(id) {
        return Err(Error::InvalidInput("Invalid YouTube video ID".into()).into());
    }
    let request = FetchRequest::request(&format!("https://pickscribe.com/v/{id}"))?;
    let FetchStep::Response(page) = context.fetch.fetch_request_one_hop(request).await? else {
        return Err(Error::Policy("Scribe transcript redirects are not allowed".into()).into());
    };
    if matches!(page.status, 404 | 410) {
        return Err(CaptionsUnavailable.into());
    }
    web::ensure_success(page.status, &page.url, None)?;
    let text = parse_transcript(&page.html, id)?;
    Ok((page.url, text))
}

fn parse_transcript(html: &str, id: &str) -> Result<String> {
    let document = Html::parse_document(html);
    let layout_error = || Error::UpstreamLayout {
        service: "pickscribe",
    };
    let metadata = Selector::parse(r#"script[type="application/ld+json"]"#)
        .expect("valid video metadata selector");
    let mut scripts = document.select(&metadata);
    let script = scripts.next().ok_or_else(layout_error)?;
    let video: Value = serde_json::from_str(&script.inner_html()).map_err(|_| layout_error())?;
    if scripts.next().is_some()
        || video["@type"] != "VideoObject"
        || video["contentUrl"] != format!("https://www.youtube.com/watch?v={id}")
        || video["embedUrl"] != format!("https://www.youtube.com/embed/{id}")
    {
        return Err(layout_error().into());
    }

    // Scribe also renders a description, controls and related videos. Only
    // accept plain paragraphs inside its transcript container.
    let paragraphs =
        Selector::parse(".prose .whitespace-pre-line .overflow-auto > div.your-tailwind-classes")
            .expect("valid transcript selector");
    let mut text = String::new();
    let mut chars = 0;
    for block in document.select(&paragraphs) {
        if block.child_elements().next().is_some() {
            return Err(layout_error().into());
        }
        let mut separator = if text.is_empty() { "" } else { "\n" };
        for word in block.text().flat_map(str::split_whitespace) {
            chars += separator.len() + word.chars().count();
            if chars > MAX_CAPTION_CHARS {
                return Err(TranscriptTooLong.into());
            }
            text.push_str(separator);
            text.push_str(word);
            separator = " ";
        }
    }
    if text.is_empty() {
        return Err(CaptionsUnavailable.into());
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "abc_def-123";

    fn page(id: &str, paragraphs: &str) -> String {
        format!(
            r#"
            <script type="application/ld+json">{{
              "@type":"VideoObject",
              "contentUrl":"https://www.youtube.com/watch?v={id}",
              "embedUrl":"https://www.youtube.com/embed/{id}"
            }}</script>
            <div class="overflow-auto"><div class="your-tailwind-classes">Decoy</div></div>
            <div class="prose"><div class="whitespace-pre-line"><div class="overflow-auto">
                {paragraphs}
            </div></div></div>
            <button>Show full transcript</button><p>Related videos</p>"#
        )
    }

    #[test]
    fn extracts_only_transcript_paragraphs_for_the_requested_video() {
        let html = page(
            ID,
            r#"
            <div class="your-tailwind-classes text-md py-1"> One &amp; two. </div>
            <div class="your-tailwind-classes text-md py-1"> 第二  段 </div>"#,
        );
        assert_eq!(parse_transcript(&html, ID).unwrap(), "One & two.\n第二 段");
        for invalid in [
            html.replace(ID, "abc_def-124"),
            html.replace("embed/abc_def-123", "embed/abc_def-124"),
            html.replace("www.youtube.com", "www.youtube.com.example.org"),
            html.replace("VideoObject", "Article"),
            html.replace("One", "<button>More</button>"),
            format!("{html}{html}"),
        ] {
            assert!(parse_transcript(&invalid, ID).is_err());
        }
    }

    #[test]
    fn missing_or_blank_transcripts_never_return_page_text() {
        for body in [
            "",
            "<p>Video summary</p>",
            r#"<div class="your-tailwind-classes">  </div>"#,
        ] {
            let error = parse_transcript(&page(ID, body), ID).unwrap_err();
            assert!(error.is::<CaptionsUnavailable>());
        }
    }

    #[test]
    fn transcript_limit_counts_unicode_characters_and_paragraph_separators() {
        let prefix = "字".repeat(MAX_CAPTION_CHARS - 2);
        let transcript = |tail: &str| {
            let body = format!(
                r#"<div class="your-tailwind-classes">{prefix}</div>
                   <div class="your-tailwind-classes">{tail}</div>"#
            );
            parse_transcript(&page(ID, &body), ID)
        };
        assert_eq!(transcript("終").unwrap(), format!("{prefix}\n終"));
        assert!(transcript("終字").unwrap_err().is::<TranscriptTooLong>());
    }
}
