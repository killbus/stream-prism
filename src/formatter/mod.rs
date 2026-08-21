pub mod m3u;
pub mod rss;

use crate::model::MediaFeed;
use axum::http::Uri;

pub trait Formatter {
    /// Formats the unified MediaFeed into the target protocol's byte payload.
    fn format(&self, feed: &MediaFeed, host_uri: &str) -> Result<String, String>;
}

pub(crate) fn playback_url(host_uri: &str, target_url: &str) -> Result<String, String> {
    let uri = target_url
        .parse::<Uri>()
        .map_err(|_| "item URL is invalid".to_string())?;
    let scheme = uri
        .scheme_str()
        .filter(|scheme| matches!(*scheme, "http" | "https"))
        .ok_or_else(|| "item URL must use http/https".to_string())?;
    let authority = uri
        .authority()
        .filter(|authority| !authority.as_str().contains('@'))
        .ok_or_else(|| "item URL must include a valid host".to_string())?;
    let encoded_authority = urlencoding::encode(authority.as_str());
    let suffix = uri
        .path_and_query()
        .map(|value| value.as_str())
        .unwrap_or("");
    Ok(format!(
        "{host_uri}/v1/play/{scheme}/{encoded_authority}{suffix}"
    ))
}
