use std::collections::HashMap;
use std::io::Read;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use reqwest::header::HeaderMap;
use serde_json::Value;

#[derive(Clone)]
pub struct HttpClient {
    inner: reqwest::Client,
}

pub struct RawHttpResponse {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

impl HttpClient {
    pub fn new() -> Result<Self> {
        let inner = reqwest::Client::builder()
            .use_rustls_tls()
            .timeout(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(10))
            .pool_max_idle_per_host(8)
            .build()
            .context("building reqwest client")?;
        Ok(Self { inner })
    }

    pub async fn get_json(&self, url: &str, headers: HeaderMap) -> Result<Value> {
        self.request_json(reqwest::Method::GET, url, headers, None)
            .await
    }

    pub async fn post_json(&self, url: &str, headers: HeaderMap, body: &Value) -> Result<Value> {
        self.request_json(reqwest::Method::POST, url, headers, Some(body))
            .await
    }

    /// Perform an HTTP request directly via statically-linked libcurl (OpenSSL TLS 1.3 + HTTP/2),
    /// returning status, lowercase response headers, and body bytes.
    pub async fn curl_raw(
        &self,
        method: &str,
        url: &str,
        headers: &HeaderMap,
        body: Option<Vec<u8>>,
    ) -> Result<RawHttpResponse> {
        let method = method.to_string();
        let url = url.to_string();
        let hdrs: Vec<(String, String)> = headers
            .iter()
            .filter_map(|(k, v)| v.to_str().ok().map(|vs| (k.as_str().to_string(), vs.to_string())))
            .collect();

        tokio::task::spawn_blocking(move || {
            let mut easy = curl::easy::Easy::new();
            easy.url(&url)?;
            easy.http_version(curl::easy::HttpVersion::V2TLS)?;
            easy.timeout(Duration::from_secs(20))?;
            easy.connect_timeout(Duration::from_secs(10))?;
            easy.accept_encoding("")?; // enable automatic gzip/deflate decompression
            easy.follow_location(true)?;

            let mut list = curl::easy::List::new();
            for (k, v) in &hdrs {
                list.append(&format!("{k}: {v}"))?;
            }
            easy.http_headers(list)?;

            let payload = body.unwrap_or_default();
            if method == "POST" {
                easy.post(true)?;
                easy.post_field_size(payload.len() as u64)?;
            } else if method != "GET" {
                easy.custom_request(&method)?;
            }

            let mut resp_body = Vec::new();
            let mut resp_headers: HashMap<String, String> = HashMap::new();
            let mut cursor = std::io::Cursor::new(payload);

            {
                let mut transfer = easy.transfer();
                if method == "POST" {
                    transfer.read_function(|buf| Ok(cursor.read(buf).unwrap_or(0)))?;
                }
                transfer.write_function(|data| {
                    resp_body.extend_from_slice(data);
                    Ok(data.len())
                })?;
                transfer.header_function(|hdr_bytes| {
                    if let Ok(line) = std::str::from_utf8(hdr_bytes)
                        && let Some((k, v)) = line.split_once(':')
                    {
                        resp_headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                    }
                    true
                })?;
                transfer.perform().with_context(|| format!("curl request failed for {url}"))?;
            }

            let status = easy.response_code()? as u16;
            Ok(RawHttpResponse {
                status,
                headers: resp_headers,
                body: resp_body,
            })
        })
        .await
        .context("curl task join failed")?
    }

    async fn request_json(
        &self,
        method: reqwest::Method,
        url: &str,
        headers: HeaderMap,
        body: Option<&Value>,
    ) -> Result<Value> {
        let mut last_err = None;
        for attempt in 0..3u32 {
            if attempt > 0 {
                let backoff = Duration::from_millis(300 * (1 << (attempt - 1)));
                tokio::time::sleep(backoff).await;
            }
            let mut req = self.inner.request(method.clone(), url).headers(headers.clone());
            if let Some(b) = body {
                req = req.json(b);
            }
            match req.send().await {
                Ok(resp) => {
                    let status = resp.status();
                    if status.as_u16() == 403 {
                        // Some CDN WAFs (Cloudflare/Akamai) reject rustls TLS fingerprints;
                        // transparently retry with statically-linked libcurl (OpenSSL).
                        let body_bytes = body.map(|b| serde_json::to_vec(b).unwrap_or_default());
                        let curl_resp = self
                            .curl_raw(method.as_str(), url, &headers, body_bytes)
                            .await?;
                        if (200..300).contains(&curl_resp.status) {
                            let val: Value = serde_json::from_slice(&curl_resp.body)
                                .with_context(|| format!("decoding curl JSON from {url}"))?;
                            return Ok(val);
                        }
                        let txt = String::from_utf8_lossy(&curl_resp.body);
                        bail!(
                            "HTTP {} from {}: {}",
                            curl_resp.status,
                            url,
                            txt.chars().take(240).collect::<String>()
                        );
                    }
                    if status.as_u16() == 429 || status.is_server_error() {
                        let txt = resp.text().await.unwrap_or_default();
                        last_err = Some(anyhow::anyhow!(
                            "HTTP {} from {}: {}",
                            status,
                            url,
                            txt.chars().take(240).collect::<String>()
                        ));
                        continue;
                    }
                    if !status.is_success() {
                        let txt = resp.text().await.unwrap_or_default();
                        bail!(
                            "HTTP {} from {}: {}",
                            status,
                            url,
                            txt.chars().take(240).collect::<String>()
                        );
                    }
                    let val: Value = resp
                        .json()
                        .await
                        .with_context(|| format!("decoding JSON from {url}"))?;
                    return Ok(val);
                }
                Err(e) => {
                    last_err = Some(anyhow::anyhow!("request failed for {url}: {e}"));
                }
            }
        }
        Err(last_err.unwrap_or_else(|| anyhow::anyhow!("unknown HTTP error for {url}")))
    }
}
