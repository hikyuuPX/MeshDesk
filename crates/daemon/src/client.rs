//! 极简本地 HTTP 客户端，供 `meshd inject` / `meshd clip` 调用正在运行的守护进程。
//!
//! 只用标准库：本机回环、请求体很小，不值得为此引入 reqwest。

use std::io::{Read, Write};
use std::net::TcpStream;

use anyhow::{Context, Result};
use meshdesk_core::config::Config;

use crate::util;

pub struct Client {
    addr: String,
    token: String,
}

impl Client {
    pub fn connect() -> Result<Self> {
        let dir = util::state_dir()?;
        let config_path = dir.join("config.toml");
        let raw = std::fs::read_to_string(&config_path)
            .with_context(|| format!("无法读取 {}，请先启动 meshd serve", config_path.display()))?;
        let config = Config::from_toml(&raw)?;
        let token = std::fs::read_to_string(dir.join("token"))
            .context("无法读取 token，请先启动 meshd serve")?
            .trim()
            .to_string();
        Ok(Self {
            addr: config.listen,
            token,
        })
    }

    pub fn get(&self, path: &str) -> Result<(u16, String)> {
        self.request("GET", path, None)
    }

    pub fn post_json(&self, path: &str, body: &str) -> Result<(u16, String)> {
        self.request("POST", path, Some(body))
    }

    pub fn put_json(&self, path: &str, body: &str) -> Result<(u16, String)> {
        self.request("PUT", path, Some(body))
    }

    pub fn delete(&self, path: &str) -> Result<(u16, String)> {
        self.request("DELETE", path, None)
    }

    fn request(&self, method: &str, path: &str, body: Option<&str>) -> Result<(u16, String)> {
        let mut stream = TcpStream::connect(&self.addr)
            .with_context(|| format!("无法连接 {}，meshd 是否在运行？", self.addr))?;
        let payload = body.unwrap_or("");
        let request = format!(
            "{method} {path} HTTP/1.1\r\n\
             Host: {}\r\n\
             Authorization: Bearer {}\r\n\
             Content-Type: application/json\r\n\
             Content-Length: {}\r\n\
             Connection: close\r\n\
             \r\n\
             {payload}",
            self.addr,
            self.token,
            payload.len()
        );
        stream.write_all(request.as_bytes())?;
        let mut raw = String::new();
        stream.read_to_string(&mut raw)?;

        let mut parts = raw.splitn(2, "\r\n\r\n");
        let head = parts.next().unwrap_or_default();
        let body = parts.next().unwrap_or_default().to_string();
        let status = head
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap_or(0);
        Ok((status, body))
    }
}
