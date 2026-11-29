//! Separate socket-free stock source fixture for official MCP SDK contracts.
#![allow(dead_code)]

#[path = "../src/main.rs"]
mod server;
pub use server::{policy, write_journal};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    server::stock_sdk_fixture::run().await
}
