// Copyright 2026 Bay. Apache-2.0.
#ifndef BAY_FILTER_NN_SCRIPTLET_CLIENT_H_
#define BAY_FILTER_NN_SCRIPTLET_CLIENT_H_

#include <optional>
#include <string>
#include <utility>

#include "base/memory/structured_shared_memory.h"
#include "base/no_destructor.h"
#include "bay/filter/mojom/scriptlets.mojom.h"
#include "bay/filter/nn_scriptlet_filter.h"
#include "content/public/renderer/render_thread.h"
#include "mojo/public/cpp/bindings/receiver.h"
#include "mojo/public/cpp/bindings/remote.h"
#include "url/gurl.h"
#include "url/origin.h"

namespace nncore {

// One subscription per renderer, started alongside the other process-wide
// configuration. Until a snapshot arrives every frame gets the exact answer.
class ScriptletClient final : public mojom::NNScriptletObserver {
 public:
  static ScriptletClient& Get() {
    static base::NoDestructor<ScriptletClient> client;
    return *client;
  }

  ScriptletClient() {
    content::RenderThread::Get()->BindHostReceiver(host_.BindNewPipeAndPassReceiver());
    host_->Subscribe(observer_.BindNewPipeAndPassRemote());
  }

  void SetFilter(base::ReadOnlySharedMemoryRegion region) override {
    filter_ = Memory::MapReadOnlyRegion(std::move(region));
    // Pair with publication before reading the immutable bits. A rebuild
    // may already have invalidated this delivery while it was queued.
    if (filter_ && !filter_->ReadOnlyRef().valid.load(std::memory_order_acquire)) {
      filter_.reset();
    }
  }

  std::string Lookup(const GURL& url, const url::Origin& top) {
    if (filter_ && !url.has_username() && !url.has_password() &&
        !filter_->ReadOnlyRef().MayInject(url.host())) {
      return {};
    }
    std::string script;
    if (!host_->Get(url.spec(), top.opaque() ? std::string() : top.GetURL().spec(), &script)) {
      return {};
    }
    return script;
  }

 private:
  using Memory = base::StructuredSharedMemory<ScriptletFilter>;
  std::optional<Memory::ReadOnlyMapping> filter_;
  mojo::Remote<mojom::NNScriptlets> host_;
  mojo::Receiver<mojom::NNScriptletObserver> observer_{this};
};

}  // namespace nncore

#endif  // BAY_FILTER_NN_SCRIPTLET_CLIENT_H_
