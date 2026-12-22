use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const AGENT: &str = "terminal-book-reader/0.1";

/// A long answer may take its time, but one that has not begun by now is
/// not coming.
fn agent(secs: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(secs)))
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(20)))
        .user_agent(AGENT)
        .build()
        .into()
}

/// One plain GET. Nothing in frond talks to the network unless you asked for something.
pub fn get(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    get_within(url, limit, 90)
}

/// The same, for something large enough to need patience.
pub fn get_within(url: &str, limit: u64, secs: u64) -> Result<Vec<u8>, String> {
    let mut resp = agent(secs).get(url).call().map_err(|e| e.to_string())?;
    resp.body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| e.to_string())
}

/// The same as `get`, telling how much of it has come as it comes.
pub fn get_telling(url: &str, limit: u64, so_far: &AtomicU64) -> Result<Vec<u8>, String> {
    let mut resp = agent(90).get(url).call().map_err(|e| e.to_string())?;
    let mut from = resp.body_mut().with_config().limit(limit).reader();
    let (mut all, mut part) = (Vec::new(), [0; 16 << 10]);
    loop {
        match from.read(&mut part) {
            Ok(0) => return Ok(all),
            Ok(n) => all.extend_from_slice(&part[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.to_string()),
        }
        so_far.store(all.len() as u64, Ordering::Relaxed);
    }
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
    let mut resp = agent(secs).get(url).call().map_err(|e| e.to_string())?;
    let at = resp.get_uri().to_string();
    let bytes = resp.body_mut().with_config().limit(limit).read_to_vec().map_err(|e| e.to_string())?;
    Ok(Fetched { url: if at.contains("://") { at } else { url.to_string() }, bytes })
}
