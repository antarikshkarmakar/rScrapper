//! YouTube's public "Show transcript" panel, advertised by the watch page.
use super::{caption_response_bytes, extract_named_json, youtube_document, TranscriptText};
use crate::context::AppContext;
use anyhow::Result;
use rscraper_core::{Error, FetchRequest};
use serde_json::{json, Value};

const PANEL: &str = "PAmodern_transcript_view";

pub(super) async fn fetch(context: &AppContext, html: &str, id: &str) -> Result<Option<String>> {
    let Some(body) = panel_request(html, id)? else {
        return Ok(None);
    };
    let request = FetchRequest::request("https://www.youtube.com/youtubei/v1/get_panel")?;
    let response = context.fetch.post_json_one_hop(request, &body).await?;
    parse_panel_response(&response, id)
}

fn parse_panel_response(response: &rscraper_core::RawResponse, id: &str) -> Result<Option<String>> {
    let bytes = caption_response_bytes(response)?;
    if bytes.is_empty() {
        return Ok(None);
    }
    let data = serde_json::from_slice(bytes).map_err(|_| layout_error())?;
    parse_panel(&data, id)
}

fn panel_request(html: &str, id: &str) -> Result<Option<Value>> {
    let document = youtube_document(html)?;
    let matches_video = |data: &Value| {
        data.pointer("/currentVideoEndpoint/watchEndpoint/videoId")
            .and_then(Value::as_str)
            == Some(id)
    };
    let data = match extract_named_json(html, &document, &["ytInitialData"], |v| {
        Ok(matches_video(v))
    }) {
        Ok(data) if matches_video(&data) => data,
        Ok(_) | Err(Error::UpstreamLayout { .. }) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    // Only copy the public web client version and the command's opaque params.
    // Never send tracking data or use an endpoint supplied by the page.
    let Some(version) = array_at(&data, "/responseContext/serviceTrackingParams")
        .iter()
        .find(|s| s["service"] == "CSI")
        .and_then(|s| array_at(s, "/params").iter().find(|p| p["key"] == "cver"))
        .and_then(|p| p["value"].as_str())
        .filter(|v| {
            !v.is_empty() && v.len() <= 64 && v.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        })
    else {
        return Ok(None);
    };
    for panel in array_at(&data, "/engagementPanels") {
        let renderer = &panel["engagementPanelSectionListRenderer"];
        let chips = array_at(
            renderer,
            "/header/engagementPanelTitleHeaderRenderer/subheader/chipBarViewModel/chips",
        )
        .iter()
        .filter_map(|chip| chip.pointer("/chipViewModel/tapCommand/innertubeCommand"));
        let buttons = array_at(
            renderer,
            "/content/structuredDescriptionContentRenderer/items",
        )
        .iter()
        .filter_map(|item| {
            item.pointer(
                "/videoDescriptionTranscriptSectionRenderer/primaryButton/buttonRenderer/command",
            )
        });
        for action in chips.chain(buttons) {
            for command in array_at(action, "/commandExecutorCommand/commands") {
                let update = &command["updateEngagementPanelContentCommand"];
                let source = &update["contentSourcePanelIdentifier"];
                if source["surface"] != "ENGAGEMENT_PANEL_SURFACE_WATCH" || source["tag"] != PANEL {
                    continue;
                }
                if let Some(params) = update["globalConfiguration"]["params"]
                    .as_str()
                    .filter(|p| {
                        !p.is_empty() && p.len() <= 4096 && p.bytes().all(|b| b.is_ascii_graphic())
                    })
                {
                    return Ok(Some(json!({
                        "context":{"client":{"clientName":"WEB","clientVersion":version}},
                        "panelId": PANEL, "params": params
                    })));
                }
            }
        }
    }
    Ok(None)
}

fn array_at<'a>(value: &'a Value, path: &str) -> &'a [Value] {
    value
        .pointer(path)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn layout_error() -> Error {
    Error::UpstreamLayout {
        service: "youtube transcript panel",
    }
}

fn matches_marker(marker: &Value, id: &str) -> bool {
    marker["panelId"] == PANEL
        && marker
            .pointer("/onTap/innertubeCommand/watchEndpoint/videoId")
            .and_then(Value::as_str)
            == Some(id)
}

fn parse_panel(value: &Value, id: &str) -> Result<Option<String>> {
    let sections = value
        .pointer("/content/engagementPanelSectionListRenderer/content/sectionListRenderer/contents")
        .and_then(Value::as_array)
        .ok_or_else(layout_error)?;
    let mut text = TranscriptText::default();
    // Chapter headers and framework updates can also contain text. Only the
    // timeline entries whose watch links point to this video are captions.
    for section in sections {
        let renderer = &section["itemSectionRenderer"];
        let header = &renderer["header"]["macroMarkersPanelItemViewModel"];
        // A chapter without speech can have a header but no contents key.
        if renderer.get("contents").is_none()
            && matches_marker(header, id)
            && header["item"]["timelineChapterViewModel"].is_object()
        {
            continue;
        }
        let entries = renderer["contents"].as_array().ok_or_else(layout_error)?;
        for entry in entries {
            let marker = &entry["macroMarkersPanelItemViewModel"];
            if !matches_marker(marker, id) {
                return Err(layout_error().into());
            }
            let items = marker
                .pointer("/item/timelineItemViewModel/contentItems")
                .and_then(Value::as_array)
                .ok_or_else(layout_error)?;
            for item in items {
                let segment = item["transcriptSegmentViewModel"]["simpleText"]
                    .as_str()
                    .ok_or_else(layout_error)?;
                text.push(segment.split_whitespace())?;
            }
        }
    }
    Ok(text.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::youtube::{TranscriptTooLong, MAX_CAPTION_CHARS};

    const ID: &str = "M7lc1UVf-VE";

    #[test]
    fn only_successful_empty_panel_bodies_allow_the_next_source() {
        let mut response = rscraper_core::RawResponse {
            url: "https://www.youtube.com/youtubei/v1/get_panel"
                .parse()
                .unwrap(),
            status: 200,
            content_type: Some("application/json".into()),
            bytes: Vec::new(),
            via: rscraper_core::FetchVia::Test,
            rate_limit: Default::default(),
        };
        assert!(parse_panel_response(&response, ID).unwrap().is_none());
        response.bytes = b"\xef\xbb\xbf \r\n".to_vec();
        assert!(parse_panel_response(&response, ID).unwrap().is_none());
        response.status = 429;
        assert!(matches!(
            parse_panel_response(&response, ID)
                .unwrap_err()
                .downcast_ref::<Error>(),
            Some(Error::RateLimited { .. })
        ));
        response.status = 200;
        response.bytes = b"{".to_vec();
        assert!(matches!(
            parse_panel_response(&response, ID)
                .unwrap_err()
                .downcast_ref::<Error>(),
            Some(Error::UpstreamLayout { .. })
        ));
    }

    fn watch() -> String {
        let command = json!({"updateEngagementPanelContentCommand":{
            "contentSourcePanelIdentifier":{"surface":"ENGAGEMENT_PANEL_SURFACE_WATCH","tag":"PAmodern_transcript_view"},
            "globalConfiguration":{"params":"opaque-test-params"}
        }});
        let data = json!({
            "currentVideoEndpoint":{"watchEndpoint":{"videoId":ID}},
            "responseContext":{"serviceTrackingParams":[{"service":"CSI","params":[
                {"key":"c","value":"WEB"},{"key":"cver","value":"2.20261222.00.00"},
                {"key":"secret","value":"must-not-send"}
            ]}]},
            "engagementPanels":[{"engagementPanelSectionListRenderer":{"header":{
                "engagementPanelTitleHeaderRenderer":{"subheader":{"chipBarViewModel":{"chips":[
                    {"chipViewModel":{"tapCommand":{"innertubeCommand":{"commandExecutorCommand":{"commands":[command]}}}}}
                ]}}}
            }}}]
        });
        format!("<script>var ytInitialData = {data};</script>")
    }

    #[test]
    fn panel_request_uses_only_the_matching_watch_transcript_command() {
        assert_eq!(
            panel_request(&watch(), ID).unwrap(),
            Some(json!({
                "context":{"client":{"clientName":"WEB","clientVersion":"2.20261222.00.00"}},
                "panelId":"PAmodern_transcript_view","params":"opaque-test-params"
            }))
        );
        for other in [
            watch().replace(ID, "abc_def-123"),
            watch().replace("PAmodern_transcript_view", "comments"),
            watch().replace("opaque-test-params", ""),
            watch().replace("engagementPanels", "unrelated"),
            "<script>var ytInitialData = {};</script>".into(),
        ] {
            assert!(panel_request(&other, ID).unwrap().is_none());
        }
    }

    fn section(id: &str, text: &str) -> Value {
        json!({"itemSectionRenderer":{
            "header":{"simpleText":"Chapter title"},
            "contents":[{"macroMarkersPanelItemViewModel":{
                "panelId":"PAmodern_transcript_view",
                "onTap":{"innertubeCommand":{"watchEndpoint":{"videoId":id}}},
                "item":{"timelineItemViewModel":{"contentItems":[
                    {"transcriptSegmentViewModel":{"simpleText":text,"timestamp":"1:00","accessibilityHint":"Jump"}}
                ]}}
            }}]
        }})
    }

    fn response(sections: Vec<Value>) -> Value {
        json!({
            "content":{"engagementPanelSectionListRenderer":{
                "content":{"sectionListRenderer":{"contents":sections}}
            }},
            "frameworkUpdates":{"transcriptSegmentViewModel":{"simpleText":"Decoy"}}
        })
    }

    #[test]
    fn panel_collects_every_section_without_titles_timestamps_or_decoys() {
        let page = response(vec![section(ID, "  First  line  "), section(ID, "第二段")]);
        assert_eq!(
            parse_panel(&page, ID).unwrap().as_deref(),
            Some("First line\n第二段")
        );
        for empty in [response(vec![]), response(vec![section(ID, "  ")])] {
            assert!(parse_panel(&empty, ID).unwrap().is_none());
        }
    }

    #[test]
    fn a_chapter_without_speech_does_not_discard_the_other_segments() {
        let id = "jNQXAC9IVRw";
        let chapter = json!({"itemSectionRenderer":{"header":{"macroMarkersPanelItemViewModel":{
            "panelId":"PAmodern_transcript_view",
            "onTap":{"innertubeCommand":{"watchEndpoint":{"videoId":id}}},
            "item":{"timelineChapterViewModel":{"title":"Closing credits"}}
        }}}});
        let page = response(vec![section(id, "Last spoken words."), chapter.clone()]);
        assert_eq!(
            parse_panel(&page, id).unwrap().as_deref(),
            Some("Last spoken words.")
        );
        assert!(parse_panel(&response(vec![chapter]), ID).is_err());
        assert!(parse_panel(&response(vec![json!({"itemSectionRenderer":{}})]), id).is_err());
    }

    #[test]
    fn panel_rejects_mixed_videos_malformed_data_and_oversized_transcripts() {
        for invalid in [
            response(vec![section(ID, "First"), section("abc_def-123", "Other")]),
            response(vec![
                section(ID, "First"),
                json!({"continuationItemRenderer":{}}),
            ]),
            json!({"error":{"message":"unavailable"}}),
        ] {
            assert!(parse_panel(&invalid, ID).is_err());
        }
        let page = response(vec![section(ID, &"字".repeat(MAX_CAPTION_CHARS + 1))]);
        assert!(parse_panel(&page, ID)
            .unwrap_err()
            .is::<TranscriptTooLong>());
    }
}
