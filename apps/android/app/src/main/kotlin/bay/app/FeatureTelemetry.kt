package bay.app

import bay.core.PhoneTelemetry

internal fun PhoneTelemetry.featureOutcome(event: String, outcome: String) {
    recordFeatureOutcome(event, outcome, AppModel.now())
}
