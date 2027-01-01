// Copyright 2026 Bay. Apache-2.0.
#include "bay/core/nn_telemetry.h"

#include "testing/gtest/include/gtest/gtest.h"

namespace bay {
namespace {

TEST(EngineTelemetryTest, OnlyCountsEventsInTheCurrentPeriod) {
  EngineTelemetry metrics;
  metrics.SetPeriod(1, 100);
  metrics.Count(metrics.Ticket(99), &EngineTotals::rejected);
  metrics.Count(metrics.Ticket(100), &EngineTotals::process_gone);
  EXPECT_EQ(metrics.Take(2).process_gone, 0u);
  const auto totals = metrics.Take(1);
  EXPECT_EQ(totals.rejected, 0u);
  EXPECT_EQ(totals.process_gone, 1u);
  EXPECT_EQ(metrics.Take(1).process_gone, 0u);
}

TEST(EngineTelemetryTest, AccumulatedQueryTimeSaturatesAndRespectsConsent) {
  EngineTelemetry metrics;
  metrics.SetPeriod(1, 100);
  metrics.Count(1, &EngineTotals::history_query_us, 42);
  metrics.Count(1, &EngineTotals::history_query_us, UINT32_MAX);
  EXPECT_EQ(metrics.Take(1).history_query_us, UINT32_MAX);
  metrics.SetPeriod(2, 200);
  metrics.Count(1, &EngineTotals::history_query_us, 42);
  EXPECT_EQ(metrics.Take(2).history_query_us, 0u);
}

TEST(EngineTelemetryTest, LateRepliesCannotCrossAnOptOut) {
  EngineTelemetry metrics;
  metrics.SetPeriod(1, 100);
  const auto ticket = metrics.Ticket(200);
  metrics.Count(ticket, &EngineTotals::suggest_blocked);
  metrics.SetPeriod(0, 300);
  const auto disabled = metrics.Ticket(400);
  metrics.SetPeriod(2, 500);
  metrics.Count(ticket, &EngineTotals::suggest_ok);
  metrics.Count(disabled, &EngineTotals::suggest_failed);
  const auto totals = metrics.Take(2);
  EXPECT_EQ(totals.suggest_blocked, 0u);
  EXPECT_EQ(totals.suggest_ok, 0u);
  EXPECT_EQ(totals.suggest_failed, 0u);
}

}  // namespace
}  // namespace bay
