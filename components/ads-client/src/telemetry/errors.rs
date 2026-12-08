/* This Source Code Form is subject to the terms of the Mozilla Public
* License, v. 2.0. If a copy of the MPL was not distributed with this
* file, You can obtain one at http://mozilla.org/MPL/2.0/.
*/

//! The client's errors as `expected_error` and `unexpected_error` events,
//! with no text from the user or the server.
//!
//! Expected: a healthy device, network and server can still produce it.
//! Unexpected: anything else, which should almost never happen.

use std::fmt::Display;

use metrics_support::ads_client;
use parking_lot::Mutex;
use sql_support::open_database;
use viaduct::ViaductError;

use crate::ads::UnexpectedAdKind;
#[cfg(feature = "stateful")]
use crate::ads_store::AdsStoreError;
use crate::client::error::RequestAdsError;
use crate::http_cache::HttpCacheError;
use crate::mars::error::{
    CallbackRequestError, FetchAdsError, HTTPError, RecordClickError, RecordImpressionError,
    ReportAdError,
};

/// An error as the `expected_error` and `unexpected_error` events record it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ErrorEvent {
    Expected {
        code: Option<String>,
        kind: &'static str,
    },
    Unexpected {
        code: Option<String>,
        detail: Option<String>,
        kind: &'static str,
    },
}

impl ErrorEvent {
    fn expected(kind: &'static str) -> Self {
        Self::Expected { code: None, kind }
    }

    /// A JSON error keeps only its category.
    fn json(kind: &'static str, error: &serde_json::Error) -> Self {
        Self::Unexpected {
            code: None,
            detail: Some(json_category(error).to_string()),
            kind,
        }
    }

    /// No backend reports a structured network error yet, so read the message.
    /// Desktop's necko ends it with an nsresult such as "(0x804b000e)".
    /// Android's GeckoView mentions "error=0x33" or a SocketTimeoutException.
    /// iOS's reqwest does not say why.
    fn network(message: &str) -> Self {
        let nsresult = message
            .trim_end()
            .strip_suffix(')')
            .and_then(|m| m.rsplit_once("(0x"))
            .and_then(|(_, hex)| u32::from_str_radix(hex, 16).ok());
        if let Some(code) = nsresult {
            let kind = match code {
                0x804B000E | 0x804B0055 => "timeout",
                0x804B0010 => "offline",
                0x804B001E => "dns",
                _ => "network_other",
            };
            return Self::expected(kind).code(format!("0x{code:08x}"));
        }
        let kind = if message.contains("error=0x33,") || message.contains("SocketTimeoutException")
        {
            "timeout"
        } else if message.contains("error=0x73,") {
            "offline"
        } else if message.contains("error=0x25,") {
            "dns"
        } else {
            "network_other"
        };
        Self::expected(kind)
    }

    fn unexpected(kind: &'static str) -> Self {
        Self::Unexpected {
            code: None,
            detail: None,
            kind,
        }
    }

    /// `operation` is the client operation the error failed, if it failed one.
    pub(super) fn record(self, operation: Option<&'static str>) {
        match self {
            Self::Expected { code, kind } => super::glean(|| {
                ads_client::expected_error.record(ads_client::ExpectedErrorExtra {
                    code,
                    kind: Some(kind.to_string()),
                    operation: operation.map(str::to_string),
                })
            }),
            Self::Unexpected { code, detail, kind } => {
                // Each unexpected error alerts, so a profile stuck on one, such
                // as a corrupt database, reports it once per session.
                static REPORTED: Mutex<Vec<(&str, Option<&str>)>> = Mutex::new(Vec::new());
                {
                    let mut reported = REPORTED.lock();
                    if reported.contains(&(kind, operation)) {
                        return;
                    }
                    reported.push((kind, operation));
                }
                super::glean(|| {
                    ads_client::unexpected_error.record(ads_client::UnexpectedErrorExtra {
                        code,
                        detail,
                        kind: Some(kind.to_string()),
                        operation: operation.map(str::to_string),
                    })
                })
            }
        }
    }

    fn code(mut self, code: impl ToString) -> Self {
        let (Self::Expected { code: slot, .. } | Self::Unexpected { code: slot, .. }) = &mut self;
        *slot = Some(code.to_string());
        self
    }
}

fn json_category(error: &serde_json::Error) -> &'static str {
    match error.classify() {
        serde_json::error::Category::Data => "data",
        serde_json::error::Category::Eof => "eof",
        serde_json::error::Category::Io => "io",
        serde_json::error::Category::Syntax => "syntax",
    }
}

/// An ad the client skipped. Only one that doesn't parse is an error: MARS can
/// return ads of another kind, and the client drops those by design.
pub(crate) trait SkippedAd: Display {
    fn error_event(&self) -> Option<ErrorEvent>;
}

impl SkippedAd for serde_json::Error {
    fn error_event(&self) -> Option<ErrorEvent> {
        Some(ErrorEvent::json("invalid_ad_item", self))
    }
}

impl SkippedAd for UnexpectedAdKind {
    fn error_event(&self) -> Option<ErrorEvent> {
        None
    }
}

impl From<&open_database::Error> for ErrorEvent {
    fn from(error: &open_database::Error) -> Self {
        use rusqlite::ErrorCode;

        match error {
            open_database::Error::Shutdown => Self::expected("shutdown"),
            open_database::Error::IncompatibleVersion(_) => Self::unexpected("storage_downgrade"),
            open_database::Error::Corrupt | open_database::Error::RecoveryError(_) => {
                Self::unexpected("db_corrupt")
            }
            open_database::Error::SqlError(rusqlite::Error::SqliteFailure(failure, _)) => {
                let kind = match failure.code {
                    ErrorCode::DiskFull => "storage_full",
                    ErrorCode::SystemIoFailure => "storage_io",
                    // We own every connection, with a busy timeout: contention is a bug.
                    ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked => "db_locked",
                    _ => "sql_error",
                };
                Self::unexpected(kind).code(failure.extended_code)
            }
            open_database::Error::SqlError(_) => Self::unexpected("sql_error"),
        }
    }
}

impl From<&ViaductError> for ErrorEvent {
    fn from(error: &ViaductError) -> Self {
        match error {
            ViaductError::BackendError(message) | ViaductError::NetworkError(message) => {
                Self::network(message)
            }
            ViaductError::NetworkTimeoutError => Self::expected("timeout"),
            ViaductError::OhttpRequestError(_) => Self::expected("ohttp_relay"),
            ViaductError::OhttpResponseHttpError { status } => {
                Self::expected("ohttp_relay").code(status)
            }
            ViaductError::OhttpConfigFetchFailed(_) => Self::unexpected("ohttp_config"),
            ViaductError::OhttpResponseError(_) => Self::unexpected("ohttp_protocol"),
            ViaductError::UrlError(_) => Self::unexpected("invalid_url"),
            ViaductError::BackendAlreadyInitialized
            | ViaductError::BackendNotInitialized
            | ViaductError::NonTlsUrl
            | ViaductError::OhttpChannelNotConfigured(_)
            | ViaductError::OhttpNotSupported
            | ViaductError::RequestHeaderError(_)
            | ViaductError::SetBackendError => Self::unexpected("misconfigured"),
        }
    }
}

impl From<&HTTPError> for ErrorEvent {
    fn from(error: &HTTPError) -> Self {
        match error {
            HTTPError::BadRequest { code, .. } => Self::unexpected("http_bad_request").code(code),
            HTTPError::Server { code, .. } => Self::expected("http_server").code(code),
            HTTPError::Unexpected { code: 408, .. } => Self::expected("timeout").code(408),
            HTTPError::Unexpected { code: 429, .. } => Self::expected("http_throttled").code(429),
            HTTPError::Unexpected { code, .. } => {
                Self::unexpected("http_unexpected_status").code(code)
            }
        }
    }
}

impl From<&CallbackRequestError> for ErrorEvent {
    fn from(error: &CallbackRequestError) -> Self {
        match error {
            // MARS no longer knows this ad.
            CallbackRequestError::HTTPError(HTTPError::Unexpected {
                code: code @ (404 | 410),
                ..
            }) => Self::expected("callback_gone").code(code),
            CallbackRequestError::HTTPError(e) => e.into(),
            CallbackRequestError::InvalidUrl(_) => Self::unexpected("invalid_callback_url"),
            CallbackRequestError::Json(e) => Self::json("invalid_response", e),
            CallbackRequestError::MissingUserAgent => Self::unexpected("missing_user_agent"),
            CallbackRequestError::Request(e) => e.into(),
        }
    }
}

impl From<&FetchAdsError> for ErrorEvent {
    fn from(error: &FetchAdsError) -> Self {
        match error {
            FetchAdsError::BuildRequest(_) => Self::unexpected("invalid_request_config"),
            FetchAdsError::HTTPError(e) => e.into(),
            FetchAdsError::Json(e) => Self::json("invalid_response", e),
            // A missing preflight is not a forgotten ad, unlike a callback's 404.
            FetchAdsError::Preflight(CallbackRequestError::HTTPError(e)) => e.into(),
            FetchAdsError::Preflight(e) => e.into(),
            FetchAdsError::Request(e) => e.into(),
            FetchAdsError::Sqlite(e) => e.into(),
            FetchAdsError::UrlParse(_) => Self::unexpected("invalid_url"),
        }
    }
}

impl From<&RequestAdsError> for ErrorEvent {
    fn from(error: &RequestAdsError) -> Self {
        match error {
            RequestAdsError::ContextId(_) => Self::unexpected("context_id"),
            RequestAdsError::FetchAds(e) => e.into(),
        }
    }
}

impl From<&RecordClickError> for ErrorEvent {
    fn from(error: &RecordClickError) -> Self {
        let RecordClickError::CallbackRequest(e) = error;
        e.into()
    }
}

impl From<&RecordImpressionError> for ErrorEvent {
    fn from(error: &RecordImpressionError) -> Self {
        let RecordImpressionError::CallbackRequest(e) = error;
        e.into()
    }
}

impl From<&ReportAdError> for ErrorEvent {
    fn from(error: &ReportAdError) -> Self {
        let ReportAdError::CallbackRequest(e) = error;
        e.into()
    }
}

impl From<&HttpCacheError> for ErrorEvent {
    fn from(error: &HttpCacheError) -> Self {
        match error {
            HttpCacheError::Database(e) | HttpCacheError::DatabaseMemory(e) => e.into(),
            HttpCacheError::EmptyDbPath
            | HttpCacheError::InvalidMaxSize { .. }
            | HttpCacheError::InvalidTtl { .. } => Self::unexpected("cache_config"),
        }
    }
}

#[cfg(feature = "stateful")]
impl From<&AdsStoreError> for ErrorEvent {
    fn from(error: &AdsStoreError) -> Self {
        match error {
            AdsStoreError::Database(e) | AdsStoreError::DatabaseMemory(e) => e.into(),
            AdsStoreError::EmptyDbPath => Self::unexpected("store_config"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ads::AdTile;
    use crate::test_utils::get_example_happy_image_response;

    fn network(message: &str) -> ErrorEvent {
        ErrorEvent::from(&ViaductError::BackendError(message.into()))
    }

    fn unexpected_status(code: u16) -> HTTPError {
        HTTPError::Unexpected {
            code,
            message: "body".into(),
        }
    }

    #[test]
    fn test_network_errors_are_read_from_the_message() {
        assert_eq!(
            network("Request failed (0x804b000e)"),
            ErrorEvent::expected("timeout").code("0x804b000e")
        );
        assert_eq!(
            network("IOException: WebRequestError: Request failed, error=0x33, category=0x3"),
            ErrorEvent::expected("timeout")
        );
        assert_eq!(
            ErrorEvent::from(&ViaductError::NetworkError(
                "error sending request for url (https://ads.test/)".into()
            )),
            ErrorEvent::expected("network_other")
        );
    }

    #[test]
    fn test_http_statuses_are_classified() {
        let server = HTTPError::Server {
            code: 503,
            message: "body".into(),
        };
        assert_eq!(
            ErrorEvent::from(&server),
            ErrorEvent::expected("http_server").code(503)
        );
        assert_eq!(
            ErrorEvent::from(&unexpected_status(429)),
            ErrorEvent::expected("http_throttled").code(429)
        );
        assert_eq!(
            ErrorEvent::from(&unexpected_status(404)),
            ErrorEvent::unexpected("http_unexpected_status").code(404)
        );
        assert_eq!(
            ErrorEvent::from(&CallbackRequestError::from(unexpected_status(404))),
            ErrorEvent::expected("callback_gone").code(404)
        );
    }

    #[test]
    fn test_database_errors_keep_the_sqlite_code() {
        let error = |code| {
            open_database::Error::SqlError(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(code),
                None,
            ))
        };
        assert_eq!(
            ErrorEvent::from(&error(rusqlite::ffi::SQLITE_BUSY)),
            ErrorEvent::unexpected("db_locked").code(5)
        );
        assert_eq!(
            ErrorEvent::from(&error(rusqlite::ffi::SQLITE_FULL)),
            ErrorEvent::unexpected("storage_full").code(13)
        );
    }

    #[test]
    fn test_json_errors_keep_only_their_category() {
        let error = serde_json::from_str::<u32>("").unwrap_err();
        assert_eq!(
            ErrorEvent::from(&FetchAdsError::from(error)),
            ErrorEvent::Unexpected {
                code: None,
                detail: Some("eof".into()),
                kind: "invalid_response",
            }
        );
    }

    #[test]
    fn test_preflight_statuses_are_not_callbacks() {
        let preflight = FetchAdsError::from(CallbackRequestError::from(unexpected_status(404)));
        assert_eq!(
            ErrorEvent::from(&preflight),
            ErrorEvent::unexpected("http_unexpected_status").code(404)
        );
    }

    #[test]
    fn test_skipped_ads_record_no_server_values() {
        let ad = get_example_happy_image_response()
            .data
            .into_values()
            .next()
            .unwrap()
            .remove(0);
        let other_kind = AdTile::try_from(ad).unwrap_err();
        assert_eq!(other_kind.error_event(), None);

        let unparsable = serde_json::from_str::<u32>("\"billboard\"").unwrap_err();
        assert_eq!(
            unparsable.error_event(),
            Some(ErrorEvent::Unexpected {
                code: None,
                detail: Some("data".into()),
                kind: "invalid_ad_item",
            })
        );
    }

    #[test]
    fn test_other_conversions() {
        let io = open_database::Error::SqlError(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR),
            None,
        ));
        let context_id = RequestAdsError::from(context_id::ApiError::Other {
            reason: "boom".into(),
        });
        let cases = [
            (
                ErrorEvent::from(&io),
                ErrorEvent::unexpected("storage_io").code(10),
            ),
            (
                ErrorEvent::from(&HttpCacheError::EmptyDbPath),
                ErrorEvent::unexpected("cache_config"),
            ),
            (
                ErrorEvent::from(&HttpCacheError::Database(open_database::Error::Corrupt)),
                ErrorEvent::unexpected("db_corrupt"),
            ),
            (
                ErrorEvent::from(&context_id),
                ErrorEvent::unexpected("context_id"),
            ),
            (
                ErrorEvent::from(&ViaductError::NetworkTimeoutError),
                ErrorEvent::expected("timeout"),
            ),
            (
                ErrorEvent::from(&ViaductError::OhttpResponseHttpError { status: 502 }),
                ErrorEvent::expected("ohttp_relay").code(502),
            ),
            (
                ErrorEvent::from(&ViaductError::OhttpConfigFetchFailed("x".into())),
                ErrorEvent::unexpected("ohttp_config"),
            ),
            (
                ErrorEvent::from(&ViaductError::OhttpResponseError("x".into())),
                ErrorEvent::unexpected("ohttp_protocol"),
            ),
        ];
        for (actual, expected) in cases {
            assert_eq!(actual, expected);
        }
    }

    #[cfg(feature = "stateful")]
    #[test]
    fn test_store_config_is_its_own_kind() {
        assert_eq!(
            ErrorEvent::from(&AdsStoreError::EmptyDbPath),
            ErrorEvent::unexpected("store_config")
        );
    }
}
