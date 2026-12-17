use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    time::Duration,
};

use futures_util::StreamExt;
use reqwest::{StatusCode, header};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::{
    fs::{self, OpenOptions},
    io::AsyncWriteExt,
    sync::mpsc,
    time::sleep,
};
use tokio_util::sync::CancellationToken;

const STATE_VERSION: u8 = 1;
const RETRY_BASE_DELAY: Duration = Duration::from_millis(250);

#[derive(Debug, Clone)]
pub struct DownloadOptions {
    pub url: String,
    pub destination: PathBuf,
    pub max_retries: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadProgress {
    pub received_bytes: u64,
    pub total_bytes: Option<u64>,
}

#[derive(Debug, Error)]
pub enum DownloadError {
    #[error("download was cancelled")]
    Cancelled,
    #[error("destination already exists: {0}")]
    DestinationExists(PathBuf),
    #[error("HTTP request failed: {0}")]
    Request(#[from] reqwest::Error),
    #[error("invalid download URL: {0}")]
    InvalidUrl(String),
    #[error("server returned HTTP status {0}")]
    HttpStatus(StatusCode),
    #[error("partial download does not match the requested URL")]
    StateMismatch,
    #[error("server returned an invalid Content-Range for a resumed download")]
    InvalidContentRange,
    #[error("download failed after {attempts} attempts: {source}")]
    RetriesExhausted {
        attempts: u32,
        #[source]
        source: Box<DownloadError>,
    },
    #[error("filesystem operation failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("download state is invalid: {0}")]
    State(#[from] serde_json::Error),
}

#[derive(Debug, Serialize, Deserialize)]
struct DownloadState {
    version: u8,
    url: String,
}

pub async fn download(
    options: DownloadOptions,
    cancellation: CancellationToken,
    progress: Option<mpsc::Sender<DownloadProgress>>,
) -> Result<PathBuf, DownloadError> {
    if options.destination.exists() {
        return Err(DownloadError::DestinationExists(options.destination));
    }

    validate_http_url(&options.url)?;
    let parent = options
        .destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).await?;

    let part_path = append_suffix(&options.destination, ".part");
    let state_path = append_suffix(&options.destination, ".download.json");
    prepare_state(&options.url, &part_path, &state_path).await?;

    let client = reqwest::Client::builder().build()?;
    let mut attempt = 0;
    loop {
        if cancellation.is_cancelled() {
            return Err(DownloadError::Cancelled);
        }

        match transfer_once(
            &client,
            &options.url,
            &part_path,
            &cancellation,
            progress.as_ref(),
        )
        .await
        {
            Ok(()) => {
                if cancellation.is_cancelled() {
                    return Err(DownloadError::Cancelled);
                }
                fs::rename(&part_path, &options.destination).await?;
                fs::remove_file(state_path).await?;
                return Ok(options.destination);
            }
            Err(error) if matches!(error, DownloadError::Cancelled) => return Err(error),
            Err(error) if !is_retryable(&error) => return Err(error),
            Err(error) => {
                if attempt >= options.max_retries {
                    return Err(DownloadError::RetriesExhausted {
                        attempts: attempt.saturating_add(1),
                        source: Box::new(error),
                    });
                }
                tokio::select! {
                    _ = cancellation.cancelled() => return Err(DownloadError::Cancelled),
                    _ = sleep(retry_delay(attempt)) => {}
                }
                attempt += 1;
            }
        }
    }
}

async fn transfer_once(
    client: &reqwest::Client,
    url: &str,
    part_path: &Path,
    cancellation: &CancellationToken,
    progress: Option<&mpsc::Sender<DownloadProgress>>,
) -> Result<(), DownloadError> {
    let existing_len = match fs::metadata(part_path).await {
        Ok(metadata) => metadata.len(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
        Err(error) => return Err(error.into()),
    };

    let mut request = client.get(url);
    if existing_len > 0 {
        request = request.header(header::RANGE, format!("bytes={existing_len}-"));
    }

    let response = tokio::select! {
        _ = cancellation.cancelled() => return Err(DownloadError::Cancelled),
        result = request.send() => result?,
    };

    let response_offset = match (existing_len, response.status()) {
        (0, StatusCode::OK) => 0,
        (0, StatusCode::PARTIAL_CONTENT) => return Err(DownloadError::InvalidContentRange),
        (offset, StatusCode::PARTIAL_CONTENT) => {
            let range_length = validate_content_range(response.headers(), offset)?;
            if response
                .content_length()
                .is_some_and(|length| length != range_length)
            {
                return Err(DownloadError::InvalidContentRange);
            }
            offset
        }
        (_, StatusCode::OK) => 0,
        (_, status) if !status.is_success() => return Err(DownloadError::HttpStatus(status)),
        (_, _) => return Err(DownloadError::InvalidContentRange),
    };

    let response_len = response.content_length();
    let total_bytes = response_len.map(|length| response_offset.saturating_add(length));
    let mut received_bytes = response_offset;
    let mut output = if response_offset == 0 {
        OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(part_path)
            .await?
    } else {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(part_path)
            .await?
    };
    let mut body = response.bytes_stream();

    loop {
        let next = tokio::select! {
            _ = cancellation.cancelled() => return Err(DownloadError::Cancelled),
            item = body.next() => item,
        };
        let Some(chunk) = next else {
            break;
        };
        let chunk = chunk?;
        output.write_all(&chunk).await?;
        received_bytes = received_bytes.saturating_add(chunk.len() as u64);
        if let Some(sender) = progress {
            let _ = sender.try_send(DownloadProgress {
                received_bytes,
                total_bytes,
            });
        }
    }

    output.flush().await?;
    Ok(())
}

async fn prepare_state(
    url: &str,
    part_path: &Path,
    state_path: &Path,
) -> Result<(), DownloadError> {
    match fs::read(state_path).await {
        Ok(bytes) => {
            let state: DownloadState = serde_json::from_slice(&bytes)?;
            if state.version != STATE_VERSION || state.url != url {
                return Err(DownloadError::StateMismatch);
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match fs::metadata(part_path).await {
                Ok(_) => return Err(DownloadError::StateMismatch),
                Err(metadata_error) if metadata_error.kind() == std::io::ErrorKind::NotFound => {}
                Err(metadata_error) => return Err(metadata_error.into()),
            }
            let state = DownloadState {
                version: STATE_VERSION,
                url: url.to_owned(),
            };
            let bytes = serde_json::to_vec(&state)?;
            let temporary_state = append_suffix(state_path, ".tmp");
            fs::write(&temporary_state, bytes).await?;
            fs::rename(temporary_state, state_path).await?;
        }
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

fn validate_http_url(url: &str) -> Result<(), DownloadError> {
    let parsed =
        reqwest::Url::parse(url).map_err(|error| DownloadError::InvalidUrl(error.to_string()))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(DownloadError::InvalidUrl(
            "only HTTP and HTTPS URLs with a host are supported".to_owned(),
        ));
    }
    Ok(())
}

fn validate_content_range(headers: &header::HeaderMap, offset: u64) -> Result<u64, DownloadError> {
    let value = headers
        .get(header::CONTENT_RANGE)
        .and_then(|value| value.to_str().ok())
        .ok_or(DownloadError::InvalidContentRange)?;
    let (range, total) = value
        .strip_prefix("bytes ")
        .and_then(|value| value.split_once('/'))
        .ok_or(DownloadError::InvalidContentRange)?;
    let (start, end) = range
        .split_once('-')
        .and_then(|(start, end)| Some((start.parse::<u64>().ok()?, end.parse::<u64>().ok()?)))
        .ok_or(DownloadError::InvalidContentRange)?;
    let range_length = end
        .checked_sub(start)
        .and_then(|length| length.checked_add(1))
        .ok_or(DownloadError::InvalidContentRange)?;
    let total_length = if total == "*" {
        None
    } else {
        Some(
            total
                .parse::<u64>()
                .map_err(|_| DownloadError::InvalidContentRange)?,
        )
    };
    if start != offset || total_length.is_some_and(|total| end >= total) {
        return Err(DownloadError::InvalidContentRange);
    }
    Ok(range_length)
}

fn is_retryable(error: &DownloadError) -> bool {
    match error {
        DownloadError::Request(_) => true,
        DownloadError::HttpStatus(status) => {
            *status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
        }
        _ => false,
    }
}

fn retry_delay(attempt: u32) -> Duration {
    RETRY_BASE_DELAY
        .checked_mul(2_u32.saturating_pow(attempt.min(16)))
        .unwrap_or(Duration::from_secs(30))
        .min(Duration::from_secs(30))
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name: OsString = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    fn test_directory() -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        std::env::temp_dir().join(format!(
            "hypervault-download-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ))
    }

    async fn serve_once(response: &'static [u8]) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            loop {
                let count = socket.read(&mut buffer).await.unwrap();
                request.extend_from_slice(&buffer[..count]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            socket.write_all(response).await.unwrap();
            String::from_utf8(request).unwrap()
        });
        (format!("http://{address}/file.bin"), task)
    }

    async fn seed_resume_files(destination: &Path, url: &str, partial: &[u8]) {
        fs::create_dir_all(destination.parent().unwrap())
            .await
            .unwrap();
        fs::write(append_suffix(destination, ".part"), partial)
            .await
            .unwrap();
        let state = DownloadState {
            version: STATE_VERSION,
            url: url.to_owned(),
        };
        fs::write(
            append_suffix(destination, ".download.json"),
            serde_json::to_vec(&state).unwrap(),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn resumes_partial_file_using_validated_range() {
        let (url, server) = serve_once(
            b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 4-7/8\r\nContent-Length: 4\r\nConnection: close\r\n\r\nefgh",
        )
        .await;
        let directory = test_directory();
        let destination = directory.join("file.bin");
        seed_resume_files(&destination, &url, b"abcd").await;

        let result = download(
            DownloadOptions {
                url,
                destination: destination.clone(),
                max_retries: 0,
            },
            CancellationToken::new(),
            None,
        )
        .await
        .unwrap();

        let request = server.await.unwrap();
        assert!(request.to_ascii_lowercase().contains("range: bytes=4-"));
        assert_eq!(fs::read(result).await.unwrap(), b"abcdefgh");
        assert!(!append_suffix(&destination, ".download.json").exists());
        fs::remove_dir_all(directory).await.unwrap();
    }

    #[tokio::test]
    async fn refuses_to_append_when_server_returns_wrong_range() {
        let (url, server) = serve_once(
            b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-3/8\r\nContent-Length: 4\r\nConnection: close\r\n\r\nwxyz",
        )
        .await;
        let directory = test_directory();
        let destination = directory.join("file.bin");
        seed_resume_files(&destination, &url, b"abcd").await;

        let error = download(
            DownloadOptions {
                url,
                destination,
                max_retries: 0,
            },
            CancellationToken::new(),
            None,
        )
        .await
        .unwrap_err();

        assert!(matches!(error, DownloadError::InvalidContentRange));
        server.await.unwrap();
        fs::remove_dir_all(directory).await.unwrap();
    }

    #[tokio::test]
    async fn retries_server_errors_before_succeeding() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for response in [
                &b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"[..],
                &b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndata"[..],
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                let mut buffer = [0; 1024];
                loop {
                    let count = socket.read(&mut buffer).await.unwrap();
                    request.extend_from_slice(&buffer[..count]);
                    if request.windows(4).any(|window| window == b"\r\n\r\n") {
                        break;
                    }
                }
                socket.write_all(response).await.unwrap();
            }
        });
        let directory = test_directory();
        let destination = directory.join("file.bin");

        download(
            DownloadOptions {
                url: format!("http://{address}/file.bin"),
                destination: destination.clone(),
                max_retries: 1,
            },
            CancellationToken::new(),
            None,
        )
        .await
        .unwrap();

        server.await.unwrap();
        assert_eq!(fs::read(destination).await.unwrap(), b"data");
        fs::remove_dir_all(directory).await.unwrap();
    }
}
