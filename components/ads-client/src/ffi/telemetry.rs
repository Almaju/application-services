/* This Source Code Form is subject to the terms of the Mozilla Public
* License, v. 2.0. If a copy of the MPL was not distributed with this
* file, You can obtain one at http://mozilla.org/MPL/2.0/.
*/

use std::sync::Arc;

use crate::telemetry::{self, Telemetry};

/// Receives the ads client's metrics, for the app to record in Glean.
#[uniffi::export(callback_interface)]
pub trait MozAdsTelemetry: Send + Sync {
    /// One `record_click` call (`ads_client.click_success_rate`).
    fn record_click_success_rate(&self, succeeded: bool);
    /// An error the client ran into (`ads_client.error`).
    fn record_error(&self, operation: Option<String>, kind: Option<String>, detail: String);
    /// The outcome of a read from the HTTP cache (`ads_client.http_cache_outcome`).
    fn record_http_cache_outcome(&self, outcome: String, detail: String);
    /// One `record_impression` call (`ads_client.impression_success_rate`).
    fn record_impression_success_rate(&self, succeeded: bool);
    /// One ad request (`ads_client.request_success_rate`).
    fn record_request_success_rate(&self, succeeded: bool);
}

/// Makes the consumer's callback the destination of every metric recorded from now on.
pub(crate) fn install(callback: Arc<dyn MozAdsTelemetry>) {
    telemetry::install(MozAdsTelemetryWrapper(callback));
}

/// Adapts the consumer's [`MozAdsTelemetry`] callback to the core [`Telemetry`] trait.
struct MozAdsTelemetryWrapper(Arc<dyn MozAdsTelemetry>);

impl Telemetry for MozAdsTelemetryWrapper {
    fn record_click_success_rate(&self, succeeded: bool) {
        self.0.record_click_success_rate(succeeded);
    }

    fn record_error(&self, operation: Option<&str>, kind: Option<&str>, detail: String) {
        self.0.record_error(
            operation.map(str::to_owned),
            kind.map(str::to_owned),
            detail,
        );
    }

    fn record_http_cache_outcome(&self, outcome: &str, detail: String) {
        self.0.record_http_cache_outcome(outcome.to_owned(), detail);
    }

    fn record_impression_success_rate(&self, succeeded: bool) {
        self.0.record_impression_success_rate(succeeded);
    }

    fn record_request_success_rate(&self, succeeded: bool) {
        self.0.record_request_success_rate(succeeded);
    }
}
