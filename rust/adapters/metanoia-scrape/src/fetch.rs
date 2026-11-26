use std::cell::RefCell;

use crate::error::Result;

/// User agent used by the real fetcher, matching the Kotlin scraper.
pub const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Linux; Android 15; Pixel 9 Pro)";

/// Source of page bodies. Non-2xx responses must come back as `Err(Error::Http)`.
pub trait Fetcher {
    fn get(&self, url: &str) -> Result<String>;
}

#[cfg(feature = "net")]
pub struct ReqwestFetcher {
    client: reqwest::blocking::Client,
}

#[cfg(feature = "net")]
impl ReqwestFetcher {
    pub fn new(user_agent: &str) -> Result<Self> {
        let client = reqwest::blocking::Client::builder()
            .user_agent(user_agent)
            .build()
            .map_err(|e| crate::error::Error::Network {
                url: String::new(),
                message: e.to_string(),
            })?;
        Ok(Self { client })
    }
}

#[cfg(feature = "net")]
impl Fetcher for ReqwestFetcher {
    fn get(&self, url: &str) -> Result<String> {
        use crate::error::Error;
        let network = |e: reqwest::Error| Error::Network {
            url: url.to_string(),
            message: e.to_string(),
        };
        let resp = self.client.get(url).send().map_err(network)?;
        let status = resp.status();
        if !status.is_success() {
            return Err(Error::Http {
                status: status.as_u16(),
                url: url.to_string(),
            });
        }
        resp.text().map_err(network)
    }
}

/// Canned response for tests. Records every URL requested.
#[derive(Debug)]
pub enum Reply {
    Body(String),
    Status(u16),
    Network,
}

#[derive(Debug)]
pub struct FakeFetcher {
    reply: Reply,
    urls: RefCell<Vec<String>>,
}

impl FakeFetcher {
    pub fn body(html: impl Into<String>) -> Self {
        Self::with(Reply::Body(html.into()))
    }

    pub fn status(code: u16) -> Self {
        Self::with(Reply::Status(code))
    }

    pub fn network_failure() -> Self {
        Self::with(Reply::Network)
    }

    fn with(reply: Reply) -> Self {
        Self {
            reply,
            urls: RefCell::new(Vec::new()),
        }
    }

    /// Every URL passed to `get`, in call order.
    pub fn urls(&self) -> Vec<String> {
        self.urls.borrow().clone()
    }
}

impl Fetcher for FakeFetcher {
    fn get(&self, url: &str) -> Result<String> {
        use crate::error::Error;
        self.urls.borrow_mut().push(url.to_string());
        match &self.reply {
            Reply::Body(body) => Ok(body.clone()),
            Reply::Status(status) => Err(Error::Http {
                status: *status,
                url: url.to_string(),
            }),
            Reply::Network => Err(Error::Network {
                url: url.to_string(),
                message: "simulated network failure".to_string(),
            }),
        }
    }
}
