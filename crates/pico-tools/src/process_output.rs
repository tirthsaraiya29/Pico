use std::io;
use std::process::ExitStatus;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Child;

#[derive(Debug)]
pub struct CapturedOutput {
    pub bytes: Vec<u8>,
    pub truncated: bool,
}

#[derive(Debug)]
pub struct ProcessOutput {
    pub status: ExitStatus,
    pub stdout: CapturedOutput,
    pub stderr: CapturedOutput,
}

/// Reads a child pipe to EOF while retaining at most `limit` bytes.
/// Excess bytes are drained (rather than buffered) so a noisy child cannot exhaust memory
/// or deadlock by filling a pipe.
pub async fn read_bounded<R>(mut reader: R, limit: usize) -> io::Result<CapturedOutput>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    let mut bytes = Vec::with_capacity(limit.min(16 * 1024));
    let mut buffer = [0u8; 8192];
    let mut truncated = false;
    loop {
        let count = reader.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        let remaining = limit.saturating_sub(bytes.len());
        let retained = remaining.min(count);
        if retained > 0 {
            bytes.extend_from_slice(&buffer[..retained]);
        }
        if retained < count {
            truncated = true;
        }
    }
    Ok(CapturedOutput { bytes, truncated })
}

async fn finish_reader(
    mut task: tokio::task::JoinHandle<io::Result<CapturedOutput>>,
) -> io::Result<CapturedOutput> {
    match tokio::time::timeout(Duration::from_secs(1), &mut task).await {
        Ok(Ok(result)) => result,
        Ok(Err(error)) => Err(io::Error::other(format!(
            "output reader task failed: {}",
            error
        ))),
        Err(_) => {
            task.abort();
            Ok(CapturedOutput {
                bytes: Vec::new(),
                truncated: true,
            })
        }
    }
}

/// Waits for a child with a hard deadline and bounded stdout/stderr capture.
/// On timeout the child is killed and reader tasks are aborted.
pub async fn wait_with_bounded_output(
    child: &mut Child,
    timeout: Duration,
    max_bytes_per_stream: usize,
) -> io::Result<Option<ProcessOutput>> {
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "child stdout is not piped"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "child stderr is not piped"))?;
    let stdout_task = tokio::spawn(read_bounded(stdout, max_bytes_per_stream));
    let stderr_task = tokio::spawn(read_bounded(stderr, max_bytes_per_stream));

    let status = match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(status)) => status,
        Ok(Err(error)) => {
            let _ = child.kill().await;
            stdout_task.abort();
            stderr_task.abort();
            return Err(error);
        }
        Err(_) => {
            let _ = child.kill().await;
            stdout_task.abort();
            stderr_task.abort();
            return Ok(None);
        }
    };

    let stdout = finish_reader(stdout_task).await?;
    let stderr = finish_reader(stderr_task).await?;

    Ok(Some(ProcessOutput {
        status,
        stdout,
        stderr,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    #[tokio::test]
    async fn zero_limit_discards_all_bytes_and_marks_truncation() {
        let (mut writer, reader) = tokio::io::duplex(16);
        let write_task = tokio::spawn(async move {
            writer.write_all(b"payload").await.unwrap();
        });
        let captured = read_bounded(reader, 0).await.unwrap();
        write_task.await.unwrap();
        assert!(captured.bytes.is_empty());
        assert!(captured.truncated);
    }

    #[tokio::test]
    async fn bounded_reader_drains_but_never_retains_more_than_limit() {
        let (mut writer, reader) = tokio::io::duplex(1024);
        let payload = vec![b'x'; 64 * 1024];
        let write_task = tokio::spawn(async move {
            writer.write_all(&payload).await.unwrap();
        });
        let captured = read_bounded(reader, 128).await.unwrap();
        write_task.await.unwrap();
        assert_eq!(captured.bytes.len(), 128);
        assert!(captured.truncated);
    }
}
