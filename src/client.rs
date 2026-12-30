use serde::Deserialize;
use serde_json::json;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct CompletionTimings {
    pub content: String,
    pub ttft_ms: f64,
    pub total_ms: f64,
    pub prompt_tokens: u64,
    pub predicted_tokens: u64,
    pub prompt_per_sec: f64,
    pub predicted_per_sec: f64,
    pub server_prompt_ms: Option<f64>,
    pub server_predicted_ms: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct SseChunk {
    #[serde(default)]
    content: String,
    #[serde(default)]
    stop: bool,
    timings: Option<ServerTimings>,
    tokens_evaluated: Option<u64>,
    tokens_predicted: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct ServerTimings {
    prompt_n: Option<u64>,
    prompt_ms: Option<f64>,
    prompt_per_second: Option<f64>,
    predicted_n: Option<u64>,
    predicted_ms: Option<f64>,
    predicted_per_second: Option<f64>,
}

pub fn health_check(port: u16, timeout: Duration) -> bool {
    let addr = format!("127.0.0.1:{port}");
    let Ok(sock_addr) = addr.parse() else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&sock_addr, timeout) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let req = format!(
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut resp = String::new();
    let _ = stream.read_to_string(&mut resp);
    resp.starts_with("HTTP/1.1 200") || resp.starts_with("HTTP/1.0 200")
}

/// Sends a streaming SSE request to llama-server `/completion` over plain HTTP/1.1
/// so we measure true client-side TTFT with zero TLS or async-runtime overhead.
pub fn stream_completion(
    port: u16,
    prompt: &str,
    n_predict: u32,
    temperature: f32,
    seed: i64,
    cache_prompt: bool,
    stop: &[String],
    timeout: Duration,
) -> io::Result<CompletionTimings> {
    let body = json!({
        "prompt": prompt,
        "n_predict": n_predict,
        "temperature": temperature,
        "seed": seed,
        "cache_prompt": cache_prompt,
        "stream": true,
        "stop": stop,
    })
    .to_string();

    let addr = format!("127.0.0.1:{port}");
    let sock_addr = addr
        .parse()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, format!("{e}")))?;
    let mut stream = TcpStream::connect_timeout(&sock_addr, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    stream.set_nodelay(true)?;

    let req = format!(
        "POST /completion HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n\
         {body}",
        body.len()
    );

    let start = Instant::now();
    stream.write_all(req.as_bytes())?;
    stream.flush()?;

    let mut reader = BufReader::new(stream);

    // Read HTTP status line & headers.
    let mut status_line = String::new();
    reader.read_line(&mut status_line)?;
    if !status_line.contains(" 200 ") {
        let mut rest = String::new();
        let _ = reader.read_to_string(&mut rest);
        return Err(io::Error::other(format!(
            "llama-server returned error: {} {}",
            status_line.trim(),
            rest.chars().take(300).collect::<String>()
        )));
    }

    let mut is_chunked = false;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("transfer-encoding:") && lower.contains("chunked") {
            is_chunked = true;
        }
    }

    let mut content = String::new();
    let mut ttft_ms: Option<f64> = None;
    let mut prompt_tokens = 0u64;
    let mut predicted_tokens = 0u64;
    let mut prompt_per_sec = 0.0f64;
    let mut predicted_per_sec = 0.0f64;
    let mut server_prompt_ms = None;
    let mut server_predicted_ms = None;

    let mut handle_line = |line: &str| {
        let trimmed = line.trim();
        let Some(payload) = trimmed.strip_prefix("data:") else {
            return;
        };
        let payload = payload.trim();
        if payload.is_empty() || payload == "[DONE]" {
            return;
        }
        if let Ok(chunk) = serde_json::from_str::<SseChunk>(payload) {
            if !chunk.content.is_empty() {
                if ttft_ms.is_none() {
                    ttft_ms = Some(start.elapsed().as_secs_f64() * 1000.0);
                }
                content.push_str(&chunk.content);
            }
            if let Some(n) = chunk.tokens_evaluated {
                prompt_tokens = n;
            }
            if let Some(n) = chunk.tokens_predicted {
                predicted_tokens = n;
            }
            if let Some(t) = chunk.timings {
                if let Some(v) = t.prompt_n {
                    prompt_tokens = v;
                }
                if let Some(v) = t.predicted_n {
                    predicted_tokens = v;
                }
                if let Some(v) = t.prompt_per_second {
                    prompt_per_sec = v;
                }
                if let Some(v) = t.predicted_per_second {
                    predicted_per_sec = v;
                }
                server_prompt_ms = t.prompt_ms;
                server_predicted_ms = t.predicted_ms;
            }
            let _ = chunk.stop;
        }
    };

    if is_chunked {
        let mut pending = String::new();
        loop {
            let mut size_line = String::new();
            let n = reader.read_line(&mut size_line)?;
            if n == 0 {
                break;
            }
            let hex = size_line.trim().split(';').next().unwrap_or("0").trim();
            let chunk_size = usize::from_str_radix(hex, 16).unwrap_or(0);
            if chunk_size == 0 {
                break;
            }
            let mut buf = vec![0u8; chunk_size];
            reader.read_exact(&mut buf)?;
            // Consume trailing CRLF after chunk payload.
            let mut crlf = String::new();
            let _ = reader.read_line(&mut crlf);

            pending.push_str(&String::from_utf8_lossy(&buf));
            while let Some(pos) = pending.find('\n') {
                let line = pending[..pos].to_string();
                pending.drain(..=pos);
                handle_line(&line);
            }
        }
        if !pending.is_empty() {
            handle_line(&pending);
        }
    } else {
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line)?;
            if n == 0 {
                break;
            }
            handle_line(&line);
        }
    }

    let total_ms = start.elapsed().as_secs_f64() * 1000.0;
    let ttft_ms = ttft_ms.unwrap_or(total_ms);

    if predicted_per_sec <= 0.0 && predicted_tokens > 0 {
        let gen_sec = ((total_ms - ttft_ms) / 1000.0).max(0.001);
        predicted_per_sec = predicted_tokens as f64 / gen_sec;
    }

    Ok(CompletionTimings {
        content,
        ttft_ms,
        total_ms,
        prompt_tokens,
        predicted_tokens,
        prompt_per_sec,
        predicted_per_sec,
        server_prompt_ms,
        server_predicted_ms,
    })
}
