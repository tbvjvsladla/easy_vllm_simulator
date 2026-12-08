//! The NGC PyTorch tags as the registry lists them, newest first (plan_26120817 D4): an anonymous pull token from `nvcr.io/proxy_auth`, then the
//! registry's `tags/list`. Only monthly release tags `YY.MM-py3` are kept (variants such as `-igpu` and point tags are not bases of this track),
//! ordered by `(YY, MM)` descending. The list is data; a read or parse failure is an error the caller fails closed on.

use crate::upstream_http::Fetch;
use agent_runtime_support::serde_json::{self, Value};

const TOKEN_URL: &str = "https://nvcr.io/proxy_auth?scope=repository:nvidia/pytorch:pull";
const TAGS_URL: &str = "https://nvcr.io/v2/nvidia/pytorch/tags/list";

/// `(YY, MM)` of a `YY.MM-py3` tag.
fn month_of(tag: &str) -> Option<(u32, u32)> {
    let body = tag.strip_suffix("-py3")?;
    let (year, month) = body.split_once('.')?;
    let two = |text: &str| {
        (text.len() == 2 && text.bytes().all(|b| b.is_ascii_digit()))
            .then(|| text.parse::<u32>().ok())
            .flatten()
    };
    let (year, month) = (two(year)?, two(month)?);
    (1..=12).contains(&month).then_some((year, month))
}

/// The monthly `YY.MM-py3` tags of a `tags/list` body, newest first.
pub fn monthly_tags(body: &[u8]) -> Result<Vec<String>, String> {
    let document: Value = serde_json::from_slice(body)
        .map_err(|error| format!("NGC tag list is not JSON: {error}"))?;
    let Some(tags) = document.get("tags").and_then(Value::as_array) else {
        return Err("NGC tag list has no tags array".to_owned());
    };
    let mut monthly: Vec<((u32, u32), String)> = tags
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|tag| month_of(tag).map(|month| (month, tag.to_owned())))
        .collect();
    monthly.sort_by(|a, b| b.0.cmp(&a.0));
    if monthly.is_empty() {
        return Err("NGC tag list holds no YY.MM-py3 tag".to_owned());
    }
    Ok(monthly.into_iter().map(|(_, tag)| tag).collect())
}

/// Lists the tags over `fetch`.
pub fn list(fetch: Fetch<'_>) -> Result<Vec<String>, String> {
    let token_body = fetch(TOKEN_URL, &[])?;
    let token: Value = serde_json::from_slice(&token_body)
        .map_err(|error| format!("NGC token reply is not JSON: {error}"))?;
    let Some(token) = token
        .get("token")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_graphic()))
    else {
        return Err("NGC token reply has no usable token".to_owned());
    };
    let bearer = format!("Bearer {token}");
    monthly_tags(&fetch(TAGS_URL, &[("Authorization", &bearer)])?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monthly_tags_are_kept_newest_first() {
        let body = br#"{"name":"nvidia/pytorch","tags":["17.10","25.12-py3","26.11-py3-igpu","26.02-py3","26.11-py3","18.12.1-py3","26.13-py3"]}"#;
        assert_eq!(
            monthly_tags(body).unwrap(),
            ["26.11-py3", "26.02-py3", "25.12-py3"]
        );
        assert!(monthly_tags(b"{}").is_err());
        assert!(monthly_tags(br#"{"tags":["latest"]}"#).is_err());
    }

    #[test]
    fn the_token_then_the_list_are_read_and_failures_surface() {
        let fetch = |url: &str, headers: &[(&str, &str)]| -> Result<Vec<u8>, String> {
            if url == TOKEN_URL {
                return Ok(br#"{"token":"abc"}"#.to_vec());
            }
            assert_eq!(headers, [("Authorization", "Bearer abc")]);
            Ok(br#"{"tags":["26.10-py3","26.11-py3"]}"#.to_vec())
        };
        assert_eq!(list(&fetch).unwrap(), ["26.11-py3", "26.10-py3"]);
        let down = |url: &str, _: &[(&str, &str)]| -> Result<Vec<u8>, String> {
            Err(format!("{url}: timed out"))
        };
        assert!(list(&down).is_err());
    }
}
