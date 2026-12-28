// Copyright 2026 Bay. Apache-2.0.
// Run without a Chromium build from the repository root:
// c++ -std=c++20 -Iengine/shared/src engine/shared/tests/blocking_repair.cc -o target/blocking_repair && target/blocking_repair
#include "bay/filter/nn_blocking_repair.h"

#include <cassert>

int main() {
  using nncore::BlockingRepair;
  constexpr char kOrigin[] = "https://shop.example/";
  BlockingRepair second_tab;
  BlockingRepair another_space;
  BlockingRepair private_tab;
  BlockingRepair::Lease after_close;
  {
    BlockingRepair tab;
    assert(!tab.lease().Allows(kOrigin));
    tab.Pause(kOrigin);
    const auto first_load = tab.lease();
    assert(first_load.Allows(kOrigin));
    assert(!second_tab.lease().Allows(kOrigin));
    assert(!another_space.lease().Allows(kOrigin));
    assert(!private_tab.lease().Allows(kOrigin));
    assert(!first_load.Allows("http://shop.example/"));
    assert(!first_load.Allows("https://shop.example:8443/"));
    assert(!first_load.Allows("https://shop.example.evil.test/"));
    assert(!first_load.Allows("https://cdn.shop.example/"));
    assert(!first_load.Allows(""));

    // A reload stays paused. A redirect away revokes outstanding factories,
    // even after Back, and later pauses never revive a previous lease.
    tab.Navigate(kOrigin);
    assert(first_load.Allows(kOrigin));
    tab.Navigate("https://other.example/");
    tab.Navigate(kOrigin);
    assert(!first_load.Allows(kOrigin));
    assert(!tab.lease().Allows(kOrigin));
    tab.Pause(kOrigin);
    assert(!first_load.Allows(kOrigin));
    const auto second_load = tab.lease();
    assert(second_load.Allows(kOrigin));
    tab.Resume();
    assert(!second_load.Allows(kOrigin));

    tab.Pause(kOrigin);
    const auto before_non_web = tab.lease();
    tab.Navigate("");
    assert(!before_non_web.Allows(kOrigin));

    private_tab.Pause(kOrigin);
    assert(!tab.lease().Allows(kOrigin));
    assert(!second_tab.lease().Allows(kOrigin));
    tab.Pause(kOrigin);
    after_close = tab.lease();
    assert(after_close.Allows(kOrigin));
  }
  assert(!after_close.Allows(kOrigin));
  assert(private_tab.lease().Allows(kOrigin));
  BlockingRepair restored;
  assert(!restored.lease().Allows(kOrigin));
}
