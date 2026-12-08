/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

package mozilla.appservices.adsclient

import mozilla.appservices.adsclient.MozAdsTelemetry
import mozilla.telemetry.glean.private.RateMetricType
import org.mozilla.appservices.adsclient.GleanMetrics.AdsClient

/**
 * AdsClientTelemetry is a thin wrapper used to expose
 * callbacks used to emit telemetry events to Glean.
 */
class AdsClientTelemetry : MozAdsTelemetry {
    override fun recordClickSuccessRate(succeeded: Boolean) {
        count(AdsClient.clickSuccessRate, succeeded)
    }

    override fun recordError(operation: String?, kind: String?, detail: String) {
        AdsClient.error.record(AdsClient.ErrorExtra(detail = detail, kind = kind, operation = operation))
    }

    override fun recordHttpCacheOutcome(outcome: String, detail: String) {
        AdsClient.httpCacheOutcome.record(AdsClient.HttpCacheOutcomeExtra(detail = detail, outcome = outcome))
    }

    override fun recordImpressionSuccessRate(succeeded: Boolean) {
        count(AdsClient.impressionSuccessRate, succeeded)
    }

    override fun recordRequestSuccessRate(succeeded: Boolean) {
        count(AdsClient.requestSuccessRate, succeeded)
    }

    private fun count(rate: RateMetricType, succeeded: Boolean) {
        if (succeeded) {
            rate.addToNumerator(1)
        }
        rate.addToDenominator(1)
    }
}
