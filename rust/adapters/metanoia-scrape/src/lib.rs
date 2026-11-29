//! Scrapers for Bible study sources. Pure HTML parsing plus a swappable
//! `Fetcher` so tests run against checked-in fixtures without the network.

pub mod biblehub;
pub mod error;
pub mod fetch;
pub mod gateway;
pub mod routing;
pub mod wikisource;
