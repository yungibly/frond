use std::time::Duration;

const AGENT: &str = "terminal-book-reader/0.1";

/// One plain GET. Nothing in leaf talks to the network unless you asked for something.
pub fn get(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    get_within(url, limit, 90)
}

/// The same, for something large enough to need patience.
pub fn get_within(url: &str, limit: u64, secs: u64) -> Result<Vec<u8>, String> {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(secs)))
        .user_agent(AGENT)
        .build();
    let agent: ureq::Agent = config.into();
    let mut resp = agent.get(url).call().map_err(|e| e.to_string())?;
    resp.body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| e.to_string())
}

/// Something fetched, and the address it turned out to live at once any
/// forwarding was done.
pub struct Fetched {
    pub url: String,
    pub bytes: Vec<u8>,
}

/// A GET that says where it ended up, for pages whose links are read
/// from where they stand.
pub fn fetch(url: &str, limit: u64, secs: u64) -> Result<Fetched, String> {
    use ureq::ResponseExt;
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(secs)))
        .user_agent(AGENT)
        .build();
    let agent: ureq::Agent = config.into();
    let mut resp = agent.get(url).call().map_err(|e| e.to_string())?;
    let at = resp.get_uri().to_string();
    let bytes = resp.body_mut().with_config().limit(limit).read_to_vec().map_err(|e| e.to_string())?;
    Ok(Fetched { url: if at.contains("://") { at } else { url.to_string() }, bytes })
}
