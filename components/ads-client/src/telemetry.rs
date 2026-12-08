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
//! Each function records on two paths. The metrics in `metrics.yaml` go to the
//! [`Telemetry`] implementation the FFI layer installs, which wraps the
//! callback the consumer hands to `MozAdsClientBuilder::telemetry()`; see
//! `telemetry/backend.rs`. The metrics in `rust_metrics.yaml` are recorded
//! straight from Rust through metrics-support: [`glean-sym`] on Android and
//! iOS, Firefox-on-Glean on Desktop. The callback and its metrics go once the
//! apps stop passing one.
//!
//! Every function here is infallible and silent by design. Telemetry must never
//! change the outcome of the operation it is describing.
//!
//! [`glean-sym`]: https://github.com/mozilla/glean/tree/main/glean-core/glean-sym

use std::fmt::Display;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};

use metrics_support::ads_client;

use crate::http_cache::{CacheOutcome, HttpCacheError};

mod backend;
mod errors;

#[cfg(test)]
pub(crate) use backend::test_lock;
pub use backend::Telemetry;
pub(crate) use backend::{install, uninstall};
pub(crate) use errors::{ErrorEvent, SkippedAd};

/// A client operation, as labeled by `ads_client.client_operation_total` and
/// `ads_client.client_error`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientOperation {
    New,
    RecordClick,
    RecordImpression,
    ReportAd,
    RequestAds,
}

impl ClientOperation {
    /// Counts one call of this operation in its success rate, if it has one.
    fn count_in_success_rate(self, succeeded: bool) {
        let rate = match self {
            Self::RecordClick => &ads_client::click_success_rate,
            Self::RecordImpression => &ads_client::impression_success_rate,
            Self::RequestAds => &ads_client::request_success_rate,
            Self::New | Self::ReportAd => return,
        };
        glean(|| {
            rate.add_to_denominator(1);
            if succeeded {
                rate.add_to_numerator(1);
            }
        });
    }

    fn label(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::RecordClick => "record_click",
            Self::RecordImpression => "record_impression",
            Self::ReportAd => "report_ad",
            Self::RequestAds => "request_ads",
        }
    }
}

/// A label of `ads_client.build_cache_error`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildCacheErrorLabel {
    DatabaseError,
    EmptyDbPath,
    InvalidMaxSize,
    InvalidTtl,
    // TODO: these are not in `metrics.yaml`, so Glean records them as
    // `__other__`. Give the ads store its own metric.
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

/// A label of `ads_client.deserialization_error`.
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

/// A label of `ads_client.http_cache_outcome`.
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
/// Records an attempted operation against `ads_client.client_operation_total`.
pub fn record_client_operation(operation: ClientOperation) {
    backend::client_operation_total(operation.label());
    operation.count_in_success_rate(true);
}

// By design: a free function, so recording a metric is one call from anywhere.
/// Records a failed operation against `ads_client.client_error`.
///
/// Errors are recorded here even when they are also propagated to the consumer.
pub(crate) fn record_client_error<E>(operation: ClientOperation, error: &E)
where
    E: Display,
    for<'e> &'e E: Into<ErrorEvent>,
{
    backend::client_error(operation.label(), error.to_string());
    operation.count_in_success_rate(false);
    error.into().record(Some(operation.label()));
}

// By design: a free function, so recording a metric is one call from anywhere.
/// Records a failure to build the HTTP cache against
/// `ads_client.build_cache_error`.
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
    backend::build_cache_error(label.as_str(), value);
    ErrorEvent::from(error).record(None);
}

// By design: a free function, so recording a metric is one call from anywhere.
/// Records a failure to build the ads store against
/// `ads_client.build_cache_error`.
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

    backend::build_cache_error(label.as_str(), value);
    ErrorEvent::from(error).record(None);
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
    match outcome {
        CacheOutcome::CleanupFailed(e)
        | CacheOutcome::LookupFailed(e)
        | CacheOutcome::StoreFailed(e)
        | CacheOutcome::TrimFailed(e) => ErrorEvent::from(e).record(None),
        CacheOutcome::Hit
        | CacheOutcome::MissNotCacheable
        | CacheOutcome::MissStored
        | CacheOutcome::NoCache => {}
    }
}

/// Records whether a cache-first MARS request was answered from the HTTP
/// cache, in `ads_client.cache_hit_rate`.
pub(crate) fn record_cache_hit(hit: bool) {
    glean(|| {
        ads_client::cache_hit_rate.add_to_denominator(1);
        if hit {
            ads_client::cache_hit_rate.add_to_numerator(1);
        }
    });
}

/// Runs an ad request, recording how long the caller waited in
/// `ads_client.request_duration_ohttp` or `ads_client.request_duration_direct`.
pub(crate) fn time_ad_request<T>(ohttp: bool, request: impl FnOnce() -> T) -> T {
    let duration = if ohttp {
        &ads_client::request_duration_ohttp
    } else {
        &ads_client::request_duration_direct
    };
    let mut timer = None;
    glean(|| timer = Some(duration.start()));
    let result = request();
    if let Some(timer) = timer {
        glean(|| duration.stop_and_accumulate(timer));
    }
    result
}

/// Runs one recording into the generated metrics. glean-sym panics when it
/// can't load the app's Glean, so after a panic the process stops recording
/// them, and the operation being described still goes through.
fn glean(record: impl FnOnce()) {
    static BROKEN: AtomicBool = AtomicBool::new(false);
    if BROKEN.load(Ordering::Relaxed) {
        return;
    }
    if catch_unwind(AssertUnwindSafe(record)).is_err() {
        BROKEN.store(true, Ordering::Relaxed);
    }
}

/// Records an ad item we skipped, because it did not deserialize or is not
/// the kind of ad asked for, against `ads_client.deserialization_error`.
pub(crate) fn record_invalid_ad_item(error: &impl SkippedAd) {
    backend::deserialization_error(
        DeserializationErrorLabel::InvalidAdItem.as_str(),
        error.to_string(),
    );
    if let Some(event) = error.error_event() {
        event.record(None);
    }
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

        let records_lock = recording.build_cache_errors.lock();
        let records = records_lock.get("database_error").unwrap();
        assert_ne!(records[0], records[1]);
        assert!(records[0].contains(&error_code.to_string()));
        assert!(records[1].contains(&error_code.to_string()));

        // tear down test telemetry, locks drops out of scope
        backend::uninstall();
    }
}
