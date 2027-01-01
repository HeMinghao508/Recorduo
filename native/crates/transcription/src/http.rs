//! Only the pinned speech hosts need CDN redirects.
use super::{Cancel, IDLE, Read, Result};
pub(super) fn open(url: &str, cancel: &Cancel) -> Result<impl Read> {
    let body = mio_request::open(
        url,
        || cancel.is_cancelled(),
        mio_request::Options {
            headers: IDLE,
            idle: IDLE,
            allow_redirects: true,
        },
    )?;
    if body.status != 200 {
        return Err(format!("模型服务返回 HTTP {}", body.status));
    }
    Ok(body)
}
