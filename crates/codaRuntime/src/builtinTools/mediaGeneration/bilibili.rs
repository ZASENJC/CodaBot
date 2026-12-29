//! 公开 B 站音源。仅接收视频标识或受限分享链接，下载地址由公开播放接口提供。
use super::super::biliEyes::{buildUrlWithParams, checkedHttpClient, defaultUa, fetchBiliBytes};
use coda_contracts::HostFailure;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;
use coda_kernel::embedded::CancellationToken;
use url::Url;

mod m4a;

const maxBytes: usize = 20 * 1024 * 1024;
const maxSeconds: u64 = 600;
const chunkSize: usize = 1024 * 1024;
static slots: Semaphore = Semaphore::const_new(2);

fn invalid() -> HostFailure {
    super::badRequest("请填写有效的 B 站视频链接、BV 号或 av 号及分 P")
}

fn unavailable() -> HostFailure {
    super::hostFailure(422, "INVALID_INPUT", "该分 P 没有可用的公开 AAC 音频")
}

fn upstream() -> HostFailure {
    super::hostFailure(502, "UPSTREAM_ERROR", "服务暂时不可用，请稍后再试")
}

fn busy() -> HostFailure {
    super::hostFailure(429, "RATE_LIMITED", "B 站请求频繁，请稍后再试")
}

// 本机进程共享并发和频率限制，覆盖画布、工具调用和 MCP。
fn acquire(extract: bool) -> Result<tokio::sync::SemaphorePermit<'static>, HostFailure> {
    static queries: Mutex<VecDeque<Instant>> = Mutex::new(VecDeque::new());
    static downloads: Mutex<VecDeque<Instant>> = Mutex::new(VecDeque::new());
    let permit = slots.try_acquire().map_err(|_| busy())?;
    let (queue, limit) = if extract {
        (&downloads, 3)
    } else {
        (&queries, 10)
    };
    let mut recent = queue.lock().map_err(|_| busy())?;
    recent.retain(|at| at.elapsed() < Duration::from_secs(60));
    if recent.len() >= limit {
        return Err(busy());
    }
    recent.push_back(Instant::now());
    Ok(permit)
}

pub(crate) struct Source {
    id: String,
    page: i64,
}

impl Source {
    pub(crate) fn new(id: &str, page: i64) -> Result<Self, HostFailure> {
        let bv =
            id.len() == 12 && id.starts_with("BV") && id.bytes().all(|c| c.is_ascii_alphanumeric());
        let av = id.strip_prefix("av").is_some_and(|digits| {
            digits.len() <= 20
                && digits.bytes().all(|c| c.is_ascii_digit())
                && digits.parse::<u64>().is_ok_and(|n| n > 0)
        });
        if !(bv || av) || !(1..=1000).contains(&page) {
            return Err(invalid());
        }
        Ok(Self {
            id: id.to_owned(),
            page,
        })
    }

    pub(crate) fn name(&self) -> String {
        format!("{}-p{}.m4a", self.id, self.page)
    }

    fn link(input: &str) -> Result<Url, HostFailure> {
        if input.len() > 2048
            || input.contains(['\\', '@'])
            || input.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(invalid());
        }
        let url = Url::parse(input).map_err(|_| invalid())?;
        if !matches!(url.scheme(), "http" | "https")
            || url.port().is_some()
            || url.password().is_some()
            || !url.username().is_empty()
            || !input.split_once("://").is_some_and(|(_, rest)| {
                rest.split('/')
                    .next()
                    .is_some_and(|host| Some(host.to_ascii_lowercase().as_str()) == url.host_str())
            })
        {
            return Err(invalid());
        }
        Ok(url)
    }

    async fn parse(input: &str) -> Result<Self, HostFailure> {
        let text = input.trim();
        if let Ok(source) = Self::new(text, 1) {
            return Ok(source);
        }
        let mut url = Self::link(text)?;
        if url.host_str() == Some("b23.tv") {
            let key = url.path().trim_matches('/');
            if key.is_empty()
                || !key.bytes().all(|c| c.is_ascii_alphanumeric())
                || url.query().is_some()
                || url.fragment().is_some()
            {
                return Err(invalid());
            }
            // 短链只读取一次 Location，解析白名单视频页，绝不跟随跳转。
            let response = checkedHttpClient("b23.tv", 443)
                .await?
                .get(format!("https://b23.tv/{key}"))
                .header("user-agent", defaultUa)
                .send()
                .await
                .map_err(|_| upstream())?;
            if matches!(response.status().as_u16(), 412 | 429) {
                return Err(busy());
            }
            if !response.status().is_redirection() {
                return Err(invalid());
            }
            url = Self::link(
                response
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(invalid)?,
            )?;
        }
        if !matches!(
            url.host_str(),
            Some("www.bilibili.com" | "m.bilibili.com" | "bilibili.com")
        ) {
            return Err(invalid());
        }
        let id = url.path().strip_prefix("/video/").ok_or_else(invalid)?;
        let mut pages = url.query_pairs().filter(|(key, _)| key == "p");
        let page = match pages.next() {
            None => 1,
            Some((_, value))
                if value.bytes().all(|c| c.is_ascii_digit()) && pages.next().is_none() =>
            {
                value.parse().map_err(|_| invalid())?
            }
            _ => return Err(invalid()),
        };
        Self::new(id.strip_suffix('/').unwrap_or(id), page)
    }

    async fn query(&self, cid: Option<u64>) -> Result<Value, HostFailure> {
        let mut params = match self.id.strip_prefix("av") {
            Some(aid) => vec![(if cid.is_some() { "avid" } else { "aid" }, aid.to_owned())],
            None => vec![("bvid", self.id.clone())],
        };
        let method = if let Some(cid) = cid {
            params.extend([
                ("cid", cid.to_string()),
                ("fnval", "16".into()),
                ("qn", "16".into()),
                ("fourk", "0".into()),
            ]);
            "playurl"
        } else {
            "pagelist"
        };
        let url = buildUrlWithParams(
            &format!("https://api.bilibili.com/x/player/{method}"),
            &params,
        )?;
        let (status, bytes) = fetchBiliBytes(
            &url, defaultUa, None, None, &[], chunkSize, &CancellationToken::new(),
        ).await.map_err(|_| upstream())?;
        if matches!(status, 412 | 429) {
            return Err(busy());
        }
        if status != 200 {
            return Err(upstream());
        }
        let mut value: Value = serde_json::from_slice(&bytes).map_err(|_| upstream())?;
        match value["code"].as_i64() {
            Some(0) => Ok(value["data"].take()),
            Some(-352 | -412 | -799) => Err(busy()),
            _ => Err(unavailable()),
        }
    }

    async fn metadata(&self) -> Result<(u64, Value), HostFailure> {
        let pages = self.query(None).await?;
        let part = pages
            .as_array()
            .and_then(|pages| pages.iter().find(|p| p["page"] == self.page))
            .ok_or_else(unavailable)?;
        let cid = part["cid"]
            .as_u64()
            .filter(|&value| value > 0)
            .ok_or_else(unavailable)?;
        let title = part["part"]
            .as_str()
            .map(str::trim)
            .filter(|title| !title.is_empty() && title.chars().count() <= 300)
            .ok_or_else(unavailable)?;
        let duration = part["duration"]
            .as_u64()
            .filter(|&n| n > 0)
            .ok_or_else(unavailable)?;
        if duration > maxSeconds {
            return Err(super::badRequest("来源音频时长不能超过 600 秒"));
        }
        Ok((
            cid,
            json!({"id": self.id, "page": self.page, "title": title, "durationSeconds": duration}),
        ))
    }

    pub(crate) async fn extract(&self) -> Result<Vec<u8>, HostFailure> {
        let _permit = acquire(true)?;
        tokio::time::timeout(Duration::from_secs(90), async {
            let (cid, _) = self.metadata().await?;
            let data = self.query(Some(cid)).await?;
            if data["timelength"]
                .as_f64()
                .is_some_and(|ms| ms > (maxSeconds * 1000) as f64)
            {
                return Err(unavailable());
            }
            let audio = data["dash"]["audio"].as_array().ok_or_else(unavailable)?;
            let (_, url) = audio
                .iter()
                .filter_map(audioUrl)
                .max_by_key(|(rate, _)| *rate)
                .ok_or_else(unavailable)?;
            let bytes = download(url).await?;
            tokio::task::spawn_blocking(move || m4a::remux(&bytes))
                .await
                .map_err(|_| unavailable())?
                .ok_or_else(unavailable)
        })
        .await
        .map_err(|_| super::hostFailure(504, "TIMEOUT", "B 站音频提取超时"))?
    }
}

pub(crate) async fn resolve(input: &str) -> Result<Value, HostFailure> {
    let _permit = acquire(false)?;
    tokio::time::timeout(Duration::from_secs(30), async {
        let source = Source::parse(input).await?;
        source.metadata().await.map(|(_, video)| video)
    })
    .await
    .map_err(|_| super::hostFailure(504, "TIMEOUT", "B 站视频解析超时"))?
}

fn audioUrl(item: &Value) -> Option<(u64, Url)> {
    let mime = item
        .get("mimeType")
        .or_else(|| item.get("mime_type"))?
        .as_str()?;
    if mime != "audio/mp4" || !item["codecs"].as_str()?.starts_with("mp4a.") {
        return None;
    }
    let raw = item
        .get("baseUrl")
        .or_else(|| item.get("base_url"))?
        .as_str()?;
    let url = Url::parse(raw).ok()?;
    let host = url.host_str()?;
    if raw.len() > 8192
        || raw.contains('\\')
        || url.scheme() != "https"
        || url.port().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || !(matches!(
            host,
            "bilivideo.com" | "bilivideo.cn" | "upos-hz-mirrorakam.akamaized.net"
        ) || host.ends_with(".bilivideo.com")
            || host.ends_with(".bilivideo.cn"))
    {
        return None;
    }
    Some((item["bandwidth"].as_u64().unwrap_or_default(), url))
}

async fn download(url: Url) -> Result<Vec<u8>, HostFailure> {
    let client = checkedHttpClient(url.host_str().ok_or_else(unavailable)?, 443).await?;
    let mut bytes = Vec::new();
    let mut total = None;
    while bytes.len() < total.unwrap_or(maxBytes) {
        let start = bytes.len();
        let last = (start + chunkSize).min(total.unwrap_or(maxBytes)) - 1;
        let mut response = client
            .get(url.clone())
            .header("user-agent", defaultUa)
            .header("referer", "https://www.bilibili.com/")
            .header("accept-encoding", "identity")
            .header("range", format!("bytes={start}-{last}"))
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(|_| upstream())?;
        if matches!(response.status().as_u16(), 412 | 429) {
            return Err(busy());
        }
        if response.status().as_u16() != 206 {
            return Err(upstream());
        }
        let range = response
            .headers()
            .get("content-range")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(unavailable)?;
        let size = range
            .split_once('/')
            .and_then(|(_, n)| n.parse::<usize>().ok())
            .ok_or_else(unavailable)?;
        if size <= start
            || size > maxBytes
            || total.is_some_and(|prior| prior != size)
        {
            return Err(unavailable());
        }
        total = Some(size);
        let end = last.min(size - 1);
        if range != format!("bytes {start}-{end}/{size}") {
            return Err(unavailable());
        }
        while let Some(chunk) = response.chunk().await.map_err(|_| upstream())? {
            if chunk.len() > end + 1 - bytes.len() {
                return Err(unavailable());
            }
            bytes.extend_from_slice(&chunk);
        }
        if bytes.len() != end + 1 {
            return Err(unavailable());
        }
    }
    Ok(bytes)
}
