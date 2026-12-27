import BayCore

extension PhoneTelemetry {
  @MainActor
  func featureOutcome(_ event: String, _ outcome: String) {
    recordFeatureOutcome(event: event, outcome: outcome, nowMs: AppModel.now())
  }
}
