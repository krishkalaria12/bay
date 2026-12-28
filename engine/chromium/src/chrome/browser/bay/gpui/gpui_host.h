// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_GPUI_GPUI_HOST_H_
#define CHROME_BROWSER_BAY_GPUI_GPUI_HOST_H_

#include <map>
#include <memory>
#include <string>
#include <vector>

#include "base/functional/callback.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/raw_ptr_exclusion.h"
#include "base/memory/scoped_refptr.h"
#include "base/memory/weak_ptr.h"
#include "base/no_destructor.h"
#include "base/timer/timer.h"
#include "bay/core/public/nncore_gpui_host.h"
#include "build/build_config.h"
#if BUILDFLAG(IS_LINUX)
#include "base/files/file_descriptor_watcher_posix.h"
#endif

class BrowserWindowInterface;
class Profile;
namespace content {
class WebContents;
}
class ScopedKeepAlive;
class ScopedProfileKeepAlive;
namespace bay {
class HostSession;
}
namespace bay::gpui {
class HostWindow;

class Host final {
 public:
  static Host& Get();
  void Start(Profile* profile);
  void Stop();
  // `launch`: Chrome's own startup window, held until the app started.
  bool HoldShow(BrowserWindowInterface* browser,
                bool focus,
                bool launch = false);
  void Emit(const char* module, const char* event, const std::string& json);
  void WindowDetached(HostWindow* window);
  void CancelPage(HostWindow* window, uint64_t lease);
  void DetachTransfer(const std::string& key);
  void PrepareQuit(base::OnceCallback<void(bool)> done);
  void ReplyQuit(bool proceed);
  void CancelQuit();
  void RequestQuit();
  void DispatchWatch(int fd, int64_t delay_us);
  void Dispatch();
  void PostTask(nncore_gpui_task_fn task, void* context);
  void RunTask(uint64_t token, bool run);
  const nncore_gpui_host_api& api() const { return api_; }
  HostSession* coordinator() const { return coordinator_.get(); }
  HostWindow* Create(const nncore_gpui_window_params& params,
                     const nncore_gpui_window_delegate& delegate);
  // Pending responses survive session destruction and cancel exactly once.
  uint64_t AddReply(HostWindow* window,
                    uint64_t lease,
                    nncore_gpui_reply_fn reply,
                    void* context);
  // False when the requester was already completed or canceled.
  bool Complete(uint64_t token, const std::string& json);
  base::WeakPtr<Host> GetWeakPtr() { return weak_factory_.GetWeakPtr(); }

 private:
  friend class base::NoDestructor<Host>;
  Host();
  void StartLoaded(Profile* profile);
  void StartApp();
  void FinishQuit(bool prepared);
  std::string OfferPage(base::WeakPtr<content::WebContents> contents,
                        const std::string& source_key,
                        const std::string& disposition,
                        const std::string& source_offer = "",
                        const std::string& source_window = "",
                        bool launch = false);
  ~Host();
  nncore_gpui_host_api api_{};
  RAW_PTR_EXCLUSION const nncore_gpui_app_api* app_ = nullptr;
  std::unique_ptr<HostSession> coordinator_;
  std::unique_ptr<ScopedKeepAlive> keep_alive_;
  std::unique_ptr<ScopedProfileKeepAlive> profile_keep_alive_;
  bool loading_profile_ = false;
  std::vector<scoped_refptr<HostWindow>> windows_;
  std::vector<base::WeakPtr<BrowserWindowInterface>> launch_windows_;
  struct Reply {
    raw_ptr<HostWindow> window;
    uint64_t lease;
    nncore_gpui_reply_fn callback;
    RAW_PTR_EXCLUSION void* context;
  };
  std::map<uint64_t, Reply> replies_;
  uint64_t next_reply_ = 0;
  std::map<uint64_t, std::pair<nncore_gpui_task_fn, void*>> tasks_;
  uint64_t next_task_ = 0;
  base::OnceCallback<void(bool)> quit_;
  bool preparing_quit_ = false;
  bool stopping_ = false;
  base::OneShotTimer dispatch_timer_;
#if BUILDFLAG(IS_LINUX)
  int watched_fd_ = -1;
  std::unique_ptr<base::FileDescriptorWatcher::Controller> dispatch_watch_;
#endif
  base::WeakPtrFactory<Host> weak_factory_{this};
};
void Start(Profile* profile);
void Stop();
}  // namespace bay::gpui
#endif  // CHROME_BROWSER_BAY_GPUI_GPUI_HOST_H_
