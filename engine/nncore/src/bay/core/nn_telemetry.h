// Copyright 2026 Bay. Apache-2.0.
#ifndef BAY_CORE_NN_TELEMETRY_H_
#define BAY_CORE_NN_TELEMETRY_H_

#include <cstdint>
#include <utility>

namespace bay {

// Browser UI thread only. The host supplies the epoch and start time. An
// asynchronous request captures its ticket when it starts, never on reply.
struct EngineTotals {
  uint32_t rejected = 0;
  uint32_t process_gone = 0;
  uint32_t pip_skips = 0;
  uint32_t history_queries = 0;
  uint32_t history_query_us = 0;
  uint32_t suggest_ok = 0;
  uint32_t suggest_failed = 0;
  uint32_t suggest_blocked = 0;
  uint32_t suggest_throttled = 0;
};

class EngineTelemetry {
 public:
  void SetPeriod(uint64_t epoch, int64_t since_ms) {
    epoch_ = epoch;
    since_ms_ = since_ms;
    totals_ = {};
  }

  uint64_t Ticket(int64_t at_ms) const {
    return at_ms >= since_ms_ ? epoch_ : 0;
  }

  void Count(uint64_t ticket, uint32_t EngineTotals::*field, uint32_t amount = 1) {
    if (ticket && ticket == epoch_) {
      auto& total = totals_.*field;
      total = amount > UINT32_MAX - total ? UINT32_MAX : total + amount;
    }
  }

  EngineTotals Take(uint64_t ticket) {
    if (!ticket || ticket != epoch_) {
      return {};
    }
    return std::exchange(totals_, EngineTotals{});
  }

 private:
  uint64_t epoch_ = 0;
  int64_t since_ms_ = 0;
  EngineTotals totals_;
};

inline EngineTelemetry& EngineMetrics() {
  static EngineTelemetry metrics;
  return metrics;
}

}  // namespace bay
#endif  // BAY_CORE_NN_TELEMETRY_H_
