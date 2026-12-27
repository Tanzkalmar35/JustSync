use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};

/// Maximum accepted size of a single LSP message body, in bytes.
pub const MAX_LSP_MESSAGE_BYTES: usize = 64 * 1024 * 1024;

/// Maximum accepted size of a single LSP header line, in bytes.
pub const MAX_LSP_HEADER_LINE_BYTES: usize = 16 * 1024;

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LspHeader {
    pub jsonrpc: String,
    pub method: Option<String>,
    pub id: Option<serde_json::Value>,
    pub params: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DidOpenParams {
    pub text_document: TextDocumentItem,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextDocumentItem {
    pub uri: String,
    pub text: String,
    pub version: i32,
    pub language_id: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DidChangeParams {
    pub text_document: VersionedTextDocumentIdentifier,
    pub content_changes: Vec<TextDocumentContentChangeEvent>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DidCloseParams {
    pub text_document: TextDocumentIdentifier,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextDocumentIdentifier {
    pub uri: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionedTextDocumentIdentifier {
    pub uri: String,
    pub version: i32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextDocumentContentChangeEvent {
    pub range: Option<Range>,
    pub text: String,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Position {
    pub line: usize,
    pub character: usize,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TextEdit {
    pub range: Range,
    pub new_text: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CursorPositionParams {
    pub text_document: TextDocumentIdentifier,
    pub position: Position,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    pub root_uri: Option<String>,
}

/// Waits for and reads a new message from the given reader.
///
/// # Arguments
///
/// * `reader` - The reader to receive the message from
///
/// # Errors
///
/// Returns an error if the header is truncated, a header line or message body
/// exceeds the configured limits, `Content-Length` is missing or invalid, the
/// body cannot be read completely, or the body is not valid UTF-8.
pub async fn read_message<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
) -> Result<Option<String>> {
    let mut content_length: Option<usize> = None;
    let mut header_lines_read = 0;

    loop {
        let mut line = String::new();
        let bytes_read = reader.read_line(&mut line).await?;

        if bytes_read == 0 {
            if header_lines_read > 0 {
                return Err(anyhow!("connection closed mid-header"));
            }
            return Ok(None);
        }

        header_lines_read += 1;

        if line.len() > MAX_LSP_HEADER_LINE_BYTES {
            bail!("LSP header line exceeds maximum length of {MAX_LSP_HEADER_LINE_BYTES} bytes");
        }

        if line.trim().is_empty() {
            break;
        }

        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("content-length") {
            let parsed = value
                .trim()
                .parse()
                .context("Content-Length header is not a number")?;
            if parsed > MAX_LSP_MESSAGE_BYTES {
                bail!(
                    "LSP message length {parsed} exceeds maximum allowed size of {MAX_LSP_MESSAGE_BYTES} bytes"
                );
            }
            content_length = Some(parsed);
        }
    }

    let length = content_length.ok_or_else(|| anyhow!("missing Content-Length header"))?;
    let mut body_buffer = vec![0; length];
    reader
        .read_exact(&mut body_buffer)
        .await
        .context("failed to read LSP message body")?;
    let body = String::from_utf8(body_buffer).context("LSP body was not valid UTF-8")?;

    Ok(Some(body))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn read(input: &[u8]) -> Result<Option<String>> {
        let mut reader = BufReader::new(input);
        read_message(&mut reader).await
    }

    #[tokio::test]
    async fn reads_valid_lsp_message() {
        let body = r#"{"jsonrpc":"2.0","method":"initialized"}"#;
        let input = format!(
            "Content-Length: {}

{}",
            body.len(),
            body
        );

        let message = read(input.as_bytes())
            .await
            .expect("valid message must parse")
            .expect("message must be present");
        assert_eq!(message, body);
    }

    #[tokio::test]
    async fn returns_none_on_clean_eof() {
        assert!(read(b"").await.expect("empty input is clean EOF").is_none());
    }

    #[tokio::test]
    async fn rejects_truncated_header() {
        let error = read(
            b"Content-Length: 5
",
        )
        .await
        .expect_err("truncated header must fail");
        assert!(error.to_string().contains("mid-header"));
    }

    #[tokio::test]
    async fn rejects_missing_content_length() {
        let error = read(
            b"Content-Type: application/vscode-jsonrpc

",
        )
        .await
        .expect_err("missing length must fail");
        assert!(error.to_string().contains("Content-Length"));
    }

    #[tokio::test]
    async fn rejects_non_numeric_content_length() {
        let error = read(
            b"Content-Length: nope

",
        )
        .await
        .expect_err("invalid length must fail");
        assert!(error.to_string().contains("not a number"));
    }

    #[tokio::test]
    async fn rejects_oversized_content_length_before_allocating() {
        let error = read(
            b"Content-Length: 999999999999999

",
        )
        .await
        .expect_err("oversized length must fail");
        assert!(error.to_string().contains("exceeds maximum"));
    }

    #[tokio::test]
    async fn rejects_truncated_body() {
        let error = read(
            b"Content-Length: 10

short",
        )
        .await
        .expect_err("truncated body must fail");
        assert!(
            error
                .to_string()
                .contains("failed to read LSP message body")
        );
    }

    #[tokio::test]
    async fn rejects_invalid_utf8_body() {
        let mut input = b"Content-Length: 2\r\n\r\n".to_vec();
        input.extend_from_slice(&[0xff, 0xfe]);
        let error = read(&input).await.expect_err("invalid UTF-8 must fail");
        assert!(error.to_string().contains("not valid UTF-8"));
    }
}
