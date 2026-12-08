/* This Source Code Form is subject to the terms of the Mozilla Public
* License, v. 2.0. If a copy of the MPL was not distributed with this
* file, You can obtain one at http://mozilla.org/MPL/2.0/.
*/

//! Metric recording for the ads client.
//!
//! Telemetry is a process-wide singleton: recording a metric is a plain
//! function call from wherever the interesting thing happened, much like a
//! `tracing` macro. Nothing has to be threaded through the clients, stores or
//! transports.
//!
//! This is the same API the crate will expose once metrics are recorded
//! straight from Rust through [`glean-sym`]. Until then, the backend forwards
//! to the [`Telemetry`] implementation the FFI layer installs, which wraps the
//! callback the consumer hands to `MozAdsClientBuilder::telemetry()`; see
//! `telemetry/backend.rs`. Moving to
//! glean-sym means swapping that backend for one that talks to the generated
//! metrics, and none of the recording sites have to change.
//!
//! Every function here is infallible and silent by design. Telemetry must never
//! change the outcome of the operation it is describing.
//!
//! [`glean-sym`]: https://github.com/mozilla/glean/tree/main/glean-core/glean-sym

use std::fmt::Display;

use crate::http_cache::{CacheOutcome, HttpCacheError};

mod backend;

#[cfg(test)]
pub(crate) use backend::test_lock;
pub use backend::Telemetry;
pub(crate) use backend::{install, uninstall};

/// A client operation, as the `operation` of `ads_client.error`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientOperation {
    RecordClick,
    RecordImpression,
    ReportAd,
    RequestAds,
}

impl ClientOperation {
    /// Counts one call of this operation in its success rate, if it has one.
    fn count(self, succeeded: bool) {
        match self {
            Self::RecordClick => backend::click_success_rate(succeeded),
            Self::RecordImpression => backend::impression_success_rate(succeeded),
            Self::RequestAds => backend::request_success_rate(succeeded),
            Self::ReportAd => {}
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::RecordClick => "record_click",
            Self::RecordImpression => "record_impression",
            Self::ReportAd => "report_ad",
            Self::RequestAds => "request_ads",
        }
    }
}

/// A `kind` of `ads_client.error`, for a cache or store that could not be built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildCacheErrorLabel {
    DatabaseError,
    EmptyDbPath,
    InvalidMaxSize,
    InvalidTtl,
    #[cfg(feature = "stateful")]
    StoreDatabaseError,
    #[cfg(feature = "stateful")]
    StoreEmptyDbPath,
}

impl BuildCacheErrorLabel {
    fn as_str(self) -> &'static str {
        match self {
            Self::DatabaseError => "database_error",
            Self::EmptyDbPath => "empty_db_path",
            Self::InvalidMaxSize => "invalid_max_size",
            Self::InvalidTtl => "invalid_ttl",
            #[cfg(feature = "stateful")]
            Self::StoreDatabaseError => "store_database_error",
            #[cfg(feature = "stateful")]
            Self::StoreEmptyDbPath => "store_empty_db_path",
        }
    }
}

/// A `kind` of `ads_client.error`, for a MARS response we skipped part of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeserializationErrorLabel {
    InvalidAdItem,
}

impl DeserializationErrorLabel {
    fn as_str(self) -> &'static str {
        match self {
            Self::InvalidAdItem => "invalid_ad_item",
        }
    }
}

/// An `outcome` of `ads_client.http_cache_outcome`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpCacheOutcomeLabel {
    CleanupFailed,
    Hit,
    LookupFailed,
    MissNotCacheable,
    MissStored,
    NoCache,
    StoreFailed,
    TrimFailed,
}

impl HttpCacheOutcomeLabel {
    fn as_str(self) -> &'static str {
        match self {
            Self::CleanupFailed => "cleanup_failed",
            Self::Hit => "hit",
            Self::LookupFailed => "lookup_failed",
            Self::MissNotCacheable => "miss_not_cacheable",
            Self::MissStored => "miss_stored",
            Self::NoCache => "no_cache",
            Self::StoreFailed => "store_failed",
            Self::TrimFailed => "trim_failed",
        }
    }
}

// By design: a free function, so recording a metric is one call from anywhere.
/// Records a successful operation in its success rate.
pub fn record_client_operation(operation: ClientOperation) {
    operation.count(true);
}

// By design: a free function, so recording a metric is one call from anywhere.
/// Records a failed operation in its success rate and as an `ads_client.error`.
///
/// Errors are recorded here even when they are also propagated to the consumer.
pub fn record_client_error(operation: ClientOperation, error: &impl Display) {
    operation.count(false);
    backend::error(Some(operation.label()), None, error.to_string());
}

// By design: a free function, so recording a metric is one call from anywhere.
/// Records a failure to build the HTTP cache as an `ads_client.error`.
pub fn record_build_cache_error(error: &HttpCacheError) {
    let label = match error {
        HttpCacheError::Database(_) | HttpCacheError::DatabaseMemory(_) => {
            BuildCacheErrorLabel::DatabaseError
        }
        HttpCacheError::EmptyDbPath => BuildCacheErrorLabel::EmptyDbPath,
        HttpCacheError::InvalidMaxSize { .. } => BuildCacheErrorLabel::InvalidMaxSize,
        HttpCacheError::InvalidTtl { .. } => BuildCacheErrorLabel::InvalidTtl,
    };
    let value = match error {
        HttpCacheError::Database(sql_support::open_database::Error::SqlError(
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code: _,
                    extended_code,
                },
                Some(_),
            ),
        )) => format!("{error} ({extended_code})"),
        HttpCacheError::Database(_)
        | HttpCacheError::DatabaseMemory(_)
        | HttpCacheError::EmptyDbPath
        | HttpCacheError::InvalidMaxSize { .. }
        | HttpCacheError::InvalidTtl { .. } => error.to_string(),
    };
    backend::error(None, Some(label.as_str()), value);
}

// By design: a free function, so recording a metric is one call from anywhere.
/// Records a failure to build the ads store as an `ads_client.error`.
#[cfg(feature = "stateful")]
pub fn record_ads_store_error(error: &crate::ads_store::AdsStoreError) {
    // By design: telemetry owns every label, even though the ads store
    // records through it.
    use crate::ads_store::AdsStoreError;

    let label = match error {
        AdsStoreError::Database(_) | AdsStoreError::DatabaseMemory(_) => {
            BuildCacheErrorLabel::DatabaseError
        }
        AdsStoreError::EmptyDbPath => BuildCacheErrorLabel::StoreEmptyDbPath,
    };
    let value = match error {
        AdsStoreError::Database(sql_support::open_database::Error::SqlError(
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code: _,
                    extended_code,
                },
                Some(_),
            ),
        )) => format!("{error} ({extended_code})"),
        AdsStoreError::Database(_)
        | AdsStoreError::DatabaseMemory(_)
        | AdsStoreError::EmptyDbPath => error.to_string(),
    };

    backend::error(None, Some(label.as_str()), value);
}

// By design: a free function, so recording a metric is one call from anywhere.
/// Records the result of an HTTP cache read against
/// `ads_client.http_cache_outcome`.
pub fn record_http_cache_outcome(outcome: &CacheOutcome) {
    let (label, value) = match outcome {
        CacheOutcome::CleanupFailed(e) => (HttpCacheOutcomeLabel::CleanupFailed, e.to_string()),
        CacheOutcome::Hit => (HttpCacheOutcomeLabel::Hit, String::new()),
        CacheOutcome::LookupFailed(e) => (HttpCacheOutcomeLabel::LookupFailed, e.to_string()),
        CacheOutcome::MissNotCacheable => (HttpCacheOutcomeLabel::MissNotCacheable, String::new()),
        CacheOutcome::MissStored => (HttpCacheOutcomeLabel::MissStored, String::new()),
        CacheOutcome::NoCache => (HttpCacheOutcomeLabel::NoCache, String::new()),
        CacheOutcome::StoreFailed(e) => (HttpCacheOutcomeLabel::StoreFailed, e.to_string()),
        CacheOutcome::TrimFailed(e) => (HttpCacheOutcomeLabel::TrimFailed, e.to_string()),
    };
    backend::http_cache_outcome(label.as_str(), value);
}

/// Records an ad item we skipped, because it did not deserialize or is not
/// the kind of ad asked for, as an `ads_client.error`.
pub fn record_invalid_ad_item(error: &impl Display) {
    backend::error(
        None,
        Some(DeserializationErrorLabel::InvalidAdItem.as_str()),
        error.to_string(),
    );
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_record_build_cache_error_includes_extended_sqlite_error_code() {
        // lock and set up test telemetry
        let _test_lock = backend::test_lock();
        let recording = backend::RecordingTelemetry::default();
        backend::install(recording.clone());

        let error_code = 4874;
        let error_without_message =
            HttpCacheError::Database(sql_support::open_database::Error::SqlError(
                rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(error_code), None),
            ));
        let error_with_message = HttpCacheError::Database(
            sql_support::open_database::Error::SqlError(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(error_code),
                Some("Some obscure description".to_string()),
            )),
        );

        record_build_cache_error(&error_without_message);
        record_build_cache_error(&error_with_message);

        let errors = recording.errors.lock();
        let records: Vec<_> = errors
            .iter()
            .filter(|error| error.kind.as_deref() == Some("database_error"))
            .collect();
        assert_ne!(records[0].detail, records[1].detail);
        assert!(records[0].detail.contains(&error_code.to_string()));
        assert!(records[1].detail.contains(&error_code.to_string()));

        // tear down test telemetry, locks drops out of scope
        backend::uninstall();
    }
}
