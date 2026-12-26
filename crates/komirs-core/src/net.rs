use anyhow::{Context, Result};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, COOKIE, REFERER, USER_AGENT};
use reqwest::Client;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

pub const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Clone)]
pub struct NetClient {
    client: Client,
    rate_gate: Arc<Mutex<HashMap<String, Instant>>>,
}

impl NetClient {
    pub fn new() -> Result<Self> {
        let client = Client::builder()
            .cookie_store(true)
            .connect_timeout(Duration::from_secs(12))
            .timeout(Duration::from_secs(25))
            .pool_max_idle_per_host(4)
            .user_agent(DEFAULT_USER_AGENT)
            .build()
            .context("gagal membuat HTTP client")?;

        Ok(Self {
            client,
            rate_gate: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    /// Enforces a light per-host spacing (~250ms) to avoid hammering comic backends.
    async fn pace_host(&self, url: &str) {
        let host = url::Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_else(|| "default".to_string());

        let wait_duration = {
            let mut gate = self.rate_gate.lock().await;
            let now = Instant::now();
            let min_gap = Duration::from_millis(220);
            if let Some(last) = gate.get(&host).copied() {
                let elapsed = now.saturating_duration_since(last);
                if elapsed < min_gap {
                    let next_slot = last + min_gap;
                    gate.insert(host, next_slot);
                    Some(min_gap - elapsed)
                } else {
                    gate.insert(host, now);
                    None
                }
            } else {
                gate.insert(host, now);
                None
            }
        };

        if let Some(delay) = wait_duration {
            tokio::time::sleep(delay).await;
        }
    }

    pub async fn get_text(
        &self,
        url: &str,
        user_agent: Option<&str>,
        referer: Option<&str>,
        cookie: Option<&str>,
        extra_headers: &[(&str, &str)],
    ) -> Result<String> {
        self.pace_host(url).await;
        let headers = build_headers(user_agent, referer, cookie, extra_headers)?;
        let resp = self
            .client
            .get(url)
            .headers(headers)
            .send()
            .await
            .with_context(|| format!("gagal menghubungi {url}"))?;

        let status = resp.status();
        if !status.is_success() {
            let snippet = resp.text().await.unwrap_or_default();
            let preview: String = snippet.chars().take(180).collect();
            anyhow::bail!("HTTP {} dari {} ({})", status.as_u16(), url, preview);
        }

        resp.text()
            .await
            .with_context(|| format!("gagal membaca respons teks dari {url}"))
    }

    pub async fn get_bytes(
        &self,
        url: &str,
        user_agent: Option<&str>,
        referer: Option<&str>,
        cookie: Option<&str>,
        extra_headers: &[(&str, &str)],
    ) -> Result<Vec<u8>> {
        self.pace_host(url).await;
        let headers = build_headers(user_agent, referer, cookie, extra_headers)?;
        let resp = self
            .client
            .get(url)
            .headers(headers)
            .send()
            .await
            .with_context(|| format!("gagal mengunduh {url}"))?;

        let status = resp.status();
        if !status.is_success() {
            anyhow::bail!("HTTP {} saat mengunduh gambar {}", status.as_u16(), url);
        }

        let bytes = resp
            .bytes()
            .await
            .with_context(|| format!("gagal membaca byte gambar dari {url}"))?;
        Ok(bytes.to_vec())
    }

    /// Sends an HTTP POST request with a JSON body and returns the response body as text.
    pub async fn post_json_text(
        &self,
        url: &str,
        json_body: &str,
        user_agent: Option<&str>,
        referer: Option<&str>,
        cookie: Option<&str>,
        extra_headers: &[(&str, &str)],
    ) -> Result<String> {
        self.pace_host(url).await;
        let headers = build_headers(user_agent, referer, cookie, extra_headers)?;
        let resp = self
            .client
            .post(url)
            .headers(headers)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(json_body.to_string())
            .send()
            .await
            .with_context(|| format!("gagal mengirim POST ke {url}"))?;

        let status = resp.status();
        if !status.is_success() {
            let snippet = resp.text().await.unwrap_or_default();
            let preview: String = snippet.chars().take(180).collect();
            anyhow::bail!("HTTP {} dari {} ({})", status.as_u16(), url, preview);
        }

        resp.text()
            .await
            .with_context(|| format!("gagal membaca respons POST dari {url}"))
    }
}

fn build_headers(
    user_agent: Option<&str>,
    referer: Option<&str>,
    cookie: Option<&str>,
    extra_headers: &[(&str, &str)],
) -> Result<HeaderMap> {
    let mut map = HeaderMap::new();
    let ua = user_agent
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_USER_AGENT);
    if let Ok(val) = HeaderValue::from_str(ua) {
        map.insert(USER_AGENT, val);
    }
    if let Some(r) = referer.map(str::trim).filter(|s| !s.is_empty()) {
        let ascii_ref = url::Url::parse(r)
            .map(|u| u.to_string())
            .unwrap_or_else(|_| r.to_string());
        if let Ok(val) = HeaderValue::from_str(&ascii_ref) {
            map.insert(REFERER, val);
        }
    }
    if let Some(c) = cookie.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(val) = HeaderValue::from_str(c) {
            map.insert(COOKIE, val);
        }
    }
    map.insert(ACCEPT, HeaderValue::from_static("*/*"));
    for (k, v) in extra_headers {
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            map.insert(name, val);
        }
    }
    Ok(map)
}
