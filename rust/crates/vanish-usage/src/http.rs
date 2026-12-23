//! The two requests this crate makes: the public price table and a user's own quota source.

use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(10);

/// The body of a 2xx answer no longer than `limit` bytes.
pub(crate) fn get(
    url: &str,
    headers: &[(&str, &str)],
    redirects: u32,
    limit: u64,
) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .max_redirects(redirects)
        .max_redirects_will_error(false)
        .user_agent("vanish")
        .build()
        .into();
    let mut request = agent.get(url);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let mut response = request.call().map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status()));
    }
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|error| error.to_string())
}
