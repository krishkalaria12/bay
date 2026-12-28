// Copyright 2026 Bay. Apache-2.0.
#ifndef BAY_FILTER_NN_BLOCKING_REPAIR_H_
#define BAY_FILTER_NN_BLOCKING_REPAIR_H_

#include <memory>
#include <string>
#include <string_view>

namespace nncore {

// Owned by one WebContents on the UI thread. A factory on a background
// sequence may outlive that tab or return from BFCache, so it gets only a
// revocable reference to this particular pause. No lookup by host or profile.
class BlockingRepair {
  struct PauseToken {};

 public:
  class Lease {
   public:
    bool active() const { return !lifetime_.expired(); }

    bool Allows(std::string_view top_origin) const {
      return active() && origin_ == top_origin;
    }

   private:
    friend class BlockingRepair;
    std::weak_ptr<PauseToken> lifetime_;
    std::string origin_;
  };

  BlockingRepair() = default;
  BlockingRepair(const BlockingRepair&) = delete;
  BlockingRepair& operator=(const BlockingRepair&) = delete;

  void Pause(const std::string& origin) {
    if (origin.empty()) {
      Resume();
      return;
    }
    lifetime_ = std::make_shared<PauseToken>();
    lease_.lifetime_ = lifetime_;
    lease_.origin_ = origin;
  }

  void Resume() {
    lifetime_.reset();
    lease_ = {};
  }

  void Navigate(std::string_view origin) {
    if (!lease_.Allows(origin)) {
      Resume();
    }
  }

  const Lease& lease() const { return lease_; }

 private:
  std::shared_ptr<PauseToken> lifetime_;
  Lease lease_;
};

}  // namespace nncore
#endif  // BAY_FILTER_NN_BLOCKING_REPAIR_H_
