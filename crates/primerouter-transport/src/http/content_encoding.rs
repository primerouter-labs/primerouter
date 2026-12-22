use super::async_client::AsyncHttpByteStream;
use crate::error::{TransportError, TransportErrorCode, TransportResult};
use async_compression::tokio::bufread::{BrotliDecoder, GzipDecoder, ZlibDecoder, ZstdDecoder};
use futures_util::StreamExt;
use hyper::Method;
use hyper::header::{CONTENT_ENCODING, HeaderMap};
use std::io;
use std::pin::Pin;
use tokio::io::{AsyncRead, BufReader};
use tokio_util::io::{ReaderStream, StreamReader};

pub(super) fn response_has_no_body(request_method: &Method, status: u16) -> bool {
    request_method == Method::HEAD || (100..200).contains(&status) || status == 204 || status == 304
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ContentEncoding {
    Gzip,
    Deflate,
    Brotli,
    Zstd,
}

pub(super) fn content_encodings(
    headers: &HeaderMap,
    invalid_header: TransportErrorCode,
    unsupported_encoding: TransportErrorCode,
) -> TransportResult<Vec<ContentEncoding>> {
    let mut encodings = Vec::new();
    for value in headers.get_all(CONTENT_ENCODING).iter() {
        let value = value.to_str().map_err(|error| {
            TransportError::with_source(
                invalid_header,
                "HTTP content-encoding header is not valid text",
                error,
            )
        })?;
        for part in value.split(',') {
            let encoding = part.trim().to_ascii_lowercase();
            if encoding.is_empty() || encoding == "identity" {
                continue;
            }
            encodings.push(match encoding.as_str() {
                "gzip" | "x-gzip" => ContentEncoding::Gzip,
                "deflate" => ContentEncoding::Deflate,
                "br" => ContentEncoding::Brotli,
                "zstd" => ContentEncoding::Zstd,
                _ => {
                    return Err(TransportError::new(
                        unsupported_encoding,
                        format!("unsupported HTTP content-encoding: {encoding}"),
                    ));
                }
            });
        }
    }
    Ok(encodings)
}

pub(super) fn decode_body_stream(
    body: AsyncHttpByteStream,
    content_encodings: &[ContentEncoding],
    error_code: TransportErrorCode,
) -> AsyncHttpByteStream {
    if content_encodings.is_empty() {
        return body;
    }
    let stream = body.map(|chunk| chunk.map_err(|error| io::Error::other(error)));
    let mut reader: Pin<Box<dyn AsyncRead + Send>> = Box::pin(StreamReader::new(stream));
    for encoding in content_encodings.iter().rev() {
        let buffered = BufReader::new(reader);
        reader = match encoding {
            ContentEncoding::Gzip => {
                let mut decoder = GzipDecoder::new(buffered);
                decoder.multiple_members(true);
                Box::pin(decoder)
            }
            ContentEncoding::Deflate => Box::pin(ZlibDecoder::new(buffered)),
            ContentEncoding::Brotli => Box::pin(BrotliDecoder::new(buffered)),
            ContentEncoding::Zstd => {
                let mut decoder = ZstdDecoder::new(buffered);
                decoder.multiple_members(true);
                Box::pin(decoder)
            }
        };
    }
    Box::pin(ReaderStream::new(reader).map(move |chunk| {
        chunk.map_err(|error| TransportError::io(error_code, "decode HTTP response content", error))
    }))
}
