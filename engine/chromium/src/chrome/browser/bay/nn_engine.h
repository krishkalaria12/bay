// Copyright 2026 Bay. Apache-2.0.
//
// What every nn_<domain>.cc shares: the macros that define a call, its profile,
// arguments and reply, and the event sink (public/nn_engine.h has the rules).
// What each call takes and answers is in nn_calls.g.h.

#ifndef CHROME_BROWSER_BAY_NN_ENGINE_H_
#define CHROME_BROWSER_BAY_NN_ENGINE_H_

#include <concepts>
#include <memory>
#include <string>
#include <string_view>
#include <utility>

#include "base/memory/raw_ptr.h"
#include "base/scoped_observation.h"
#include "base/supports_user_data.h"
#include "base/values.h"
#include "chrome/browser/bay/nn_calls.g.h"
#include "chrome/browser/bay/public/nn_engine.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/profiles/profile_observer.h"

// An exported call, as its header declares it. Defining one this way, with
// |profile_dir|, |args_json|, |reply| and |context| in scope, is for the few
// that read their arguments themselves.
#define NN_ENGINE_CALL(name)                                            \
  extern "C" NN_ENGINE_EXPORT void name(                                \
      const char* profile_dir, const char* args_json,                   \
      nn_engine_reply_t reply, void* context)

// Defines a call: NN_ENGINE_SERVICE(nn_zoom_set, ZoomSet) { ... } runs with
// |call| in scope, a bay::ServiceCall<bay::calls::ZoomSet> whose profile is
// loaded and whose arguments were read. Another name's type doesn't compile.
#define NN_ENGINE_SERVICE(name, Args) \
  NN_ENGINE_SERVICE_OF(name, bay::ServiceCall<bay::calls::Args>)

// One that needs no profile.
#define NN_ENGINE_PROCESS_SERVICE(name, Args) \
  NN_ENGINE_SERVICE_OF(name, bay::ProcessCall<bay::calls::Args>)

#define NN_ENGINE_SERVICE_OF(name, ...)                                 \
  static_assert(__VA_ARGS__::Args::kName == #name);                     \
  static void name##_run(__VA_ARGS__& call);                            \
  NN_ENGINE_CALL(name) {                                                \
    __VA_ARGS__ call(profile_dir, args_json, reply, context);           \
    if (call) {                                                         \
      name##_run(call);                                                 \
    }                                                                   \
  }                                                                     \
  static void name##_run(__VA_ARGS__& call)

namespace bay {

// A call's reply. Move-only; sends once. One dropped unsent replies
// {"error": "no reply"}, so the app's completion always runs.
class Reply {
 public:
  Reply(nn_engine_reply_t reply, void* context);
  Reply(Reply&& other);
  Reply& operator=(Reply&& other);
  Reply(const Reply&) = delete;
  Reply& operator=(const Reply&) = delete;
  ~Reply();

  void Send(base::DictValue result);
  void Ok();  // {"ok": true}
  void Error(std::string_view message);

 private:
  nn_engine_reply_t reply_;
  raw_ptr<void> context_;
};

// The reply of a call that answers an Answer (nn_calls.g.h).
template <typename Answer>
class ReplyOf {
 public:
  explicit ReplyOf(Reply reply) : reply_(std::move(reply)) {}

  void Send(Answer answer) {
    if constexpr (std::same_as<Answer, base::DictValue>) {
      reply_.Send(std::move(answer));
    } else {
      reply_.Send(std::move(answer).ToDict());
    }
  }
  void Ok()
    requires std::same_as<Answer, calls::Done>
  {
    reply_.Ok();
  }
  void Error(std::string_view message) { reply_.Error(message); }

  // For an error that says more than its message.
  Reply TakeUntyped() { return std::move(reply_); }

 private:
  Reply reply_;
};

// One call's inputs. Replies with an error at construction when the profile
// isn't loaded or the arguments aren't a JSON object; check it before use.
class Call {
 public:
  Call(const char* profile_dir,
       const char* args_json,
       nn_engine_reply_t reply,
       void* context);
  Call(const Call&) = delete;
  Call& operator=(const Call&) = delete;
  ~Call();

  explicit operator bool() const { return ready_; }
  Profile* profile() const { return profile_; }
  const base::DictValue& args() const { return args_; }

  Reply TakeReply() { return std::move(reply_); }

 protected:
  // One that needs no profile.
  Call(const char* args_json, nn_engine_reply_t reply, void* context);

  // Answers that the argument at |key| is missing or of another kind.
  void Refuse(std::string_view key);

 private:
  raw_ptr<Profile> profile_ = nullptr;
  base::DictValue args_;
  Reply reply_;
  bool ready_ = false;
};

// A call with its arguments read: call->host. What they pass on untouched
// (const base::Value*) is in the call's own args(), which outlives them here
// only.
template <typename T>
class ServiceCall : public Call {
 public:
  using Args = T;
  using Answer = typename T::Answer;

  ServiceCall(const char* profile_dir,
              const char* args_json,
              nn_engine_reply_t reply,
              void* context)
      : Call(profile_dir, args_json, reply, context) {
    ReadArgs();
  }

  T* operator->() { return &read_; }
  const T& operator*() const { return read_; }

  ReplyOf<Answer> TakeReply() { return ReplyOf<Answer>(Call::TakeReply()); }

 protected:
  ServiceCall(const char* args_json, nn_engine_reply_t reply, void* context)
      : Call(args_json, reply, context) {
    ReadArgs();
  }

 private:
  void ReadArgs() {
    std::string_view wrong;
    if (*this && !T::Read(args(), read_, wrong)) {
      Refuse(wrong);
    }
  }

  T read_;
};

// One that needs no profile: profile() is null.
template <typename T>
class ProcessCall : public ServiceCall<T> {
 public:
  ProcessCall(const char* profile_dir,
              const char* args_json,
              nn_engine_reply_t reply,
              void* context)
      : ServiceCall<T>(args_json, reply, context) {}
};

// The loaded profile at |dir| (symlinks resolved), or nullptr.
Profile* ProfileAt(std::string_view dir);

// A domain's state for one profile (observers, held services), created on
// first use and kept for the profile's life. Release() runs before the
// profile's services shut down: drop everything that points into them there.
class ProfileState : public base::SupportsUserData::Data,
                     public ProfileObserver {
 public:
  explicit ProfileState(Profile* profile);
  ~ProfileState() override;

  Profile* profile() const { return profile_; }

 protected:
  virtual void Release() {}

 private:
  void OnProfileWillBeDestroyed(Profile* profile) override;

  raw_ptr<Profile> profile_;
  base::ScopedObservation<Profile, ProfileObserver> observation_{this};
};

// StateFor<T>(profile): the profile's T (a ProfileState with a T(Profile*)
// constructor), made on first use.
template <typename T>
T& StateFor(Profile* profile) {
  static const int kKey = 0;
  auto* state = static_cast<T*>(profile->GetUserData(&kKey));
  if (!state) {
    auto owned = std::make_unique<T>(profile);
    state = owned.get();
    profile->SetUserData(&kKey, std::move(owned));
  }
  return *state;
}

// Sends an event to the app's sink, if any. Adds "profile": the original
// (on-disk) profile's directory.
void Emit(std::string_view topic, Profile* profile, base::DictValue payload);

}  // namespace bay

#endif  // CHROME_BROWSER_BAY_NN_ENGINE_H_
