// Copyright 2026 Bay. Apache-2.0.

#include "chrome/browser/bay/nn_passwords.h"

#include <algorithm>
#include <memory>
#include <optional>
#include <utility>
#include <vector>

#include "base/files/file_path.h"
#include "base/functional/bind.h"
#include "base/functional/callback_helpers.h"
#include "base/memory/scoped_refptr.h"
#include "base/memory/weak_ptr.h"
#include "base/scoped_observation.h"
#include "base/strings/string_util.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/sequenced_task_runner.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "chrome/browser/extensions/api/passwords_private/passwords_private_delegate.h"
#include "chrome/browser/extensions/api/passwords_private/passwords_private_delegate_factory.h"
#include "chrome/browser/bay/nn_reauth.h"
#include "chrome/common/extensions/api/passwords_private.h"
#include "chrome/grit/generated_resources.h"
#include "components/password_manager/core/browser/export/export_progress_status.h"
#include "components/password_manager/core/browser/export/password_manager_exporter.h"
#include "components/password_manager/core/browser/ui/credential_ui_entry.h"
#include "components/password_manager/core/browser/ui/saved_passwords_presenter.h"
#include "components/password_manager/core/common/password_manager_constants.h"
#include "ui/base/l10n/l10n_util.h"

namespace bay {
namespace {

using extensions::PasswordsPrivateDelegate;
namespace pp = extensions::api::passwords_private;
using Entries = PasswordsPrivateDelegate::UiEntries;

// A write resolves once the list shows it, as the settings page waits for its
// list to update: up to 20 checks 50 ms apart.
constexpr int kSettleChecks = 20;
constexpr base::TimeDelta kSettleStep = base::Milliseconds(50);
// The delegate (with every saved password in memory) is held while in use and
// this long after, as the hidden settings page was.
constexpr base::TimeDelta kIdle = base::Seconds(60);

std::string WithoutSlash(std::string realm) {
  if (base::EndsWith(realm, "/")) {
    realm.pop_back();
  }
  return realm;
}

std::string OriginOf(const pp::PasswordUiEntry& entry) {
  return entry.affiliated_domains.empty()
             ? std::string()
             : WithoutSlash(entry.affiliated_domains[0].signon_realm);
}

const pp::PasswordUiEntry* Find(const Entries& entries,
                                const std::string& origin,
                                const std::string& username) {
  for (const pp::PasswordUiEntry& entry : entries) {
    if (!entry.is_passkey && entry.username == username &&
        OriginOf(entry) == origin) {
      return &entry;
    }
  }
  return nullptr;
}

std::string ExceptionOrigin(const pp::ExceptionEntry& entry) {
  return WithoutSlash(entry.urls.signon_realm.empty() ? entry.urls.link
                                                      : entry.urls.signon_realm);
}

const char* StatusName(password_manager::ExportProgressStatus status) {
  switch (status) {
    case password_manager::ExportProgressStatus::kNotStarted:
      return "notStarted";
    case password_manager::ExportProgressStatus::kInProgress:
      return "inProgress";
    case password_manager::ExportProgressStatus::kSucceeded:
      return "succeeded";
    case password_manager::ExportProgressStatus::kFailedCancelled:
      return "cancelled";
    case password_manager::ExportProgressStatus::kFailedWrite:
      return "writeFailed";
  }
  return "unknown";
}

// One profile's delegate, reauth and export.
class PasswordsState : public ProfileState {
 public:
  explicit PasswordsState(Profile* profile) : ProfileState(profile) {}

  base::WeakPtr<PasswordsState> GetWeakPtr() {
    return weak_factory_.GetWeakPtr();
  }

  // Chrome's delegate, held from now until kIdle after the last call ends.
  // Bind |busy| into the call's callbacks.
  PasswordsPrivateDelegate* Use(base::ScopedClosureRunner* busy) {
    if (!delegate_) {
      delegate_ = extensions::PasswordsPrivateDelegateFactory::
          GetForBrowserContext(profile(), /*create=*/true);
    }
    ++busy_;
    *busy = base::ScopedClosureRunner(base::BindOnce(
        &PasswordsState::Done, weak_factory_.GetWeakPtr()));
    idle_.Stop();
    return delegate_.get();
  }

  // Writes the saved passwords as CSV to |path| with Chrome's exporter.
  void Export(PasswordsPrivateDelegate* delegate,
              const base::FilePath& path,
              base::ScopedClosureRunner busy,
              ReplyOf<calls::ExportEnded> reply) {
    if (exporter_) {
      calls::ExportEnded answer;
      answer.status = "inProgress";
      return reply.Send(std::move(answer));
    }
    export_reply_.emplace(std::move(reply));
    export_busy_ = std::move(busy);
    exporter_ = std::make_unique<password_manager::PasswordManagerExporter>(
        *delegate->GetSavedPasswordsPresenter(),
        base::BindRepeating(&PasswordsState::ExportProgress,
                            weak_factory_.GetWeakPtr()),
        base::DoNothing());
    exporter_->PreparePasswordsForExport();
    exporter_->SetDestination(path);
  }

 private:
  void Release() override {
    idle_.Stop();
    weak_factory_.InvalidateWeakPtrs();
    exporter_.reset();
    export_reply_.reset();
    export_busy_.ReplaceClosure(base::DoNothing());
    delegate_ = nullptr;
  }

  void Done() {
    if (--busy_ == 0) {
      idle_.Start(FROM_HERE, kIdle,
                  base::BindOnce(&PasswordsState::Idle, base::Unretained(this)));
    }
  }

  void Idle() {
    if (busy_ == 0) {
      delegate_ = nullptr;
    }
  }

  void ExportProgress(const password_manager::PasswordExportInfo& info) {
    Emit("passwords.export", profile(),
         base::DictValue()
             .Set("status", StatusName(info.status))
             .Set("folder", info.folder_name));
    if (info.status == password_manager::ExportProgressStatus::kInProgress ||
        info.status == password_manager::ExportProgressStatus::kNotStarted) {
      return;
    }
    if (export_reply_) {
      calls::ExportEnded answer;
      answer.status = StatusName(info.status);
      export_reply_->Send(std::move(answer));
      export_reply_.reset();
    }
    // The exporter may not be destroyed inside its own callback.
    base::SequencedTaskRunner::GetCurrentDefault()->DeleteSoon(
        FROM_HERE, std::move(exporter_));
    export_busy_.RunAndReset();
  }

  scoped_refptr<PasswordsPrivateDelegate> delegate_;
  int busy_ = 0;
  base::OneShotTimer idle_;
  std::unique_ptr<password_manager::PasswordManagerExporter> exporter_;
  std::optional<ReplyOf<calls::ExportEnded>> export_reply_;
  base::ScopedClosureRunner export_busy_;
  base::WeakPtrFactory<PasswordsState> weak_factory_{this};
};

// One call's hold on the profile's passwords. Every asynchronous step checks
// alive(): the state goes with the profile, and the delegate may outlive both.
struct Session {
  base::WeakPtr<PasswordsState> state;
  base::WeakPtr<PasswordsPrivateDelegate> delegate;
  base::ScopedClosureRunner busy;

  bool alive() const { return state && delegate; }
  Profile* profile() const { return state->profile(); }
};

std::optional<Session> Open(Profile* profile) {
  PasswordsState& state = StateFor<PasswordsState>(profile);
  Session session{state.GetWeakPtr(), nullptr, {}};
  PasswordsPrivateDelegate* delegate = state.Use(&session.busy);
  if (!delegate) {
    return std::nullopt;
  }
  session.delegate = delegate->AsWeakPtr();
  return session;
}

template <typename Answer>
using Then =
    base::OnceCallback<void(Session, ReplyOf<Answer>, const Entries&)>;

// The list, once the delegate has loaded it (its presenter is then
// initialized: adding checks duplicates against it, exporting reads it).
template <typename Answer>
void WithList(Session session, ReplyOf<Answer> reply, Then<Answer> then) {
  if (!session.alive()) {
    return reply.Error("closed");
  }
  base::WeakPtr<PasswordsPrivateDelegate> delegate = session.delegate;
  delegate->GetSavedPasswordsList(base::BindOnce(
      [](Session session, ReplyOf<Answer> reply, Then<Answer> then,
         const Entries& entries) {
        if (!session.alive()) {
          return reply.Error("closed");
        }
        std::move(then).Run(std::move(session), std::move(reply), entries);
      },
      std::move(session), std::move(reply), std::move(then)));
}

template <typename Answer>
using Authenticated = base::OnceCallback<void(Session, ReplyOf<Answer>, bool)>;

// Chrome's reauth (nn_reauth.h) with the password page's source.
template <typename Answer>
void Reauthenticate(Session session,
                    ReplyOf<Answer> reply,
                    int prompt,
                    base::TimeDelta validity,
                    Authenticated<Answer> then) {
  Profile* profile = session.profile();
  Reauth(profile, device_reauth::DeviceAuthSource::kPasswordManager,
         l10n_util::GetStringUTF16(prompt), validity,
         base::BindOnce(
             [](Session session, ReplyOf<Answer> reply,
                Authenticated<Answer> then, bool authenticated) {
               if (!session.alive()) {
                 return reply.Error("closed");
               }
               std::move(then).Run(std::move(session), std::move(reply),
                                   authenticated);
             },
             std::move(session), std::move(reply), std::move(then)));
}

using Check =
    base::RepeatingCallback<bool(PasswordsPrivateDelegate*, const Entries&)>;

// Replies {ok} once |landed| holds for the list, or an error after
// kSettleChecks: the store didn't take the change.
void Settle(Session session,
            ReplyOf<calls::Done> reply,
            Check landed,
            int checks_left) {
  WithList(
      std::move(session), std::move(reply),
      base::BindOnce(
          [](Check landed, int checks_left, Session session,
             ReplyOf<calls::Done> reply, const Entries& entries) {
            if (landed.Run(session.delegate.get(), entries)) {
              return reply.Ok();
            }
            if (checks_left <= 1) {
              return reply.Error("The password store didn’t take the change");
            }
            base::SequencedTaskRunner::GetCurrentDefault()->PostDelayedTask(
                FROM_HERE,
                base::BindOnce(&Settle, std::move(session), std::move(reply),
                               landed, checks_left - 1),
                kSettleStep);
          },
          landed, checks_left));
}

// The login is listed (or not), and when |password| is given, saved with it.
Check Saved(std::string origin,
            std::string username,
            std::optional<std::u16string> password) {
  return base::BindRepeating(
      [](const std::string& origin, const std::string& username,
         const std::optional<std::u16string>& password,
         PasswordsPrivateDelegate* delegate, const Entries& entries) {
        const pp::PasswordUiEntry* entry = Find(entries, origin, username);
        if (!entry || !password) {
          return !!entry;
        }
        std::optional<password_manager::CredentialUIEntry> credential =
            delegate->GetCredentialFromId(entry->id);
        return credential && credential->password == *password;
      },
      std::move(origin), std::move(username), std::move(password));
}

Check Gone(std::string origin, std::string username) {
  return base::BindRepeating(
      [](const std::string& origin, const std::string& username,
         PasswordsPrivateDelegate*, const Entries& entries) {
        return !Find(entries, origin, username);
      },
      std::move(origin), std::move(username));
}

}  // namespace
}  // namespace bay

using bay::Entries;
using bay::ReplyOf;
using bay::Session;
using bay::calls::Done;
using bay::calls::ExportEnded;
using bay::calls::Origins;
using bay::calls::PasswordRevealed;
using bay::calls::Passwords;
using bay::calls::PasswordsUnlocked;

#define NN_PASSWORDS_OPEN()                                    \
  std::optional<Session> session = bay::Open(call.profile()); \
  if (!session) {                                              \
    return call.TakeReply().Error("no password manager");      \
  }

NN_ENGINE_SERVICE(nn_passwords_list, PasswordsList) {
  NN_PASSWORDS_OPEN();
  bay::WithList(
      std::move(*session), call.TakeReply(),
      base::BindOnce([](Session, ReplyOf<Passwords> reply, const Entries& entries) {
        Passwords answer;
        for (const auto& entry : entries) {
          if (entry.is_passkey) {
            continue;
          }
          bay::calls::SavedLogin& login = answer.passwords.emplace_back();
          login.origin = bay::OriginOf(entry);
          login.username = entry.username;
        }
        reply.Send(std::move(answer));
      }));
}

NN_ENGINE_SERVICE(nn_passwords_unlock, PasswordsUnlock) {
  NN_PASSWORDS_OPEN();
  bay::WithList(
      std::move(*session), call.TakeReply(),
      base::BindOnce([](Session session, ReplyOf<PasswordsUnlocked> reply, const Entries& entries) {
        const bool any = std::ranges::any_of(
            entries, [](const auto& entry) { return !entry.is_passkey; });
        if (!any) {
          return reply.Send({.unlocked = true});
        }
        bay::Reauthenticate(
            std::move(session), std::move(reply),
            IDS_PASSWORDS_PAGE_AUTHENTICATION_PROMPT_BIOMETRIC_SUFFIX,
            password_manager::constants::kPasswordManagerAuthValidity,
            base::BindOnce([](Session, ReplyOf<PasswordsUnlocked> reply, bool unlocked) {
              reply.Send({.unlocked = unlocked});
            }));
      }));
}

NN_ENGINE_SERVICE(nn_passwords_reveal, PasswordsReveal) {
  NN_PASSWORDS_OPEN();
  bay::WithList(
      std::move(*session), call.TakeReply(),
      base::BindOnce(
          [](std::string origin, std::string username, Session session,
             ReplyOf<PasswordRevealed> reply, const Entries& entries) {
            const auto* entry = bay::Find(entries, origin, username);
            if (!entry) {
              return reply.Error("No such password");
            }
            // The credential chosen now is the one revealed, as Chrome's
            // page asks by id: not whatever has its name after the prompt.
            bay::Reauthenticate(
                std::move(session), std::move(reply),
                IDS_PASSWORDS_PAGE_AUTHENTICATION_PROMPT_BIOMETRIC_SUFFIX,
                password_manager::constants::kPasswordManagerAuthValidity,
                base::BindOnce(
                    [](int id, Session session, ReplyOf<PasswordRevealed> reply,
                       bool authenticated) {
                      std::optional<password_manager::CredentialUIEntry>
                          credential;
                      if (authenticated) {
                        credential = session.delegate->GetCredentialFromId(id);
                      }
                      PasswordRevealed answer;
                      if (credential) {
                        answer.password =
                            base::UTF16ToUTF8(credential->password.value());
                      }
                      reply.Send(std::move(answer));
                    },
                    entry->id));
          },
          std::move(call->origin), std::move(call->username)));
}

NN_ENGINE_SERVICE(nn_passwords_add, PasswordsAdd) {
  NN_PASSWORDS_OPEN();
  if (call->origin.empty() || call->password.empty()) {
    return call.TakeReply().Error("origin and password required");
  }
  bay::WithList(
      std::move(*session), call.TakeReply(),
      base::BindOnce(
          [](std::string origin, std::string username, std::string password,
             Session session, ReplyOf<Done> reply, const Entries&) {
            if (!session.delegate->AddPassword(
                    origin, base::UTF8ToUTF16(username),
                    base::UTF8ToUTF16(password), /*note=*/u"",
                    /*use_account_store=*/false)) {
              return reply.Error(
                  "Couldn’t save the password (invalid, or already saved)");
            }
            bay::Settle(
                std::move(session), std::move(reply),
                bay::Saved(origin, username, base::UTF8ToUTF16(password)),
                bay::kSettleChecks);
          },
          std::move(call->origin), std::move(call->username),
          std::move(call->password)));
}

NN_ENGINE_SERVICE(nn_passwords_update, PasswordsUpdate) {
  NN_PASSWORDS_OPEN();
  bay::WithList(
      std::move(*session), call.TakeReply(),
      base::BindOnce(
          [](std::string origin, std::string username,
             std::optional<std::string> new_username,
             std::optional<std::string> new_password, Session session,
             ReplyOf<Done> reply, const Entries& entries) {
            const auto* entry = bay::Find(entries, origin, username);
            if (!entry) {
              return reply.Error("No such password");
            }
            // Editing is behind the same reauth as Chrome's edit dialog.
            bay::Reauthenticate(
                std::move(session), std::move(reply),
                IDS_PASSWORDS_PAGE_EDIT_AUTHENTICATION_PROMPT_BIOMETRIC_SUFFIX,
                password_manager::constants::kPasswordManagerAuthValidity,
                base::BindOnce(
                    [](int id, std::string origin, std::string username,
                       std::optional<std::string> new_password,
                       Session session, ReplyOf<Done> reply, bool authenticated) {
                      if (!authenticated) {
                        return reply.Error("Not authenticated");
                      }
                      // ChangeCredential edits the credential the id names,
                      // in every store it is in; no password keeps the saved
                      // one.
                      bay::pp::PasswordUiEntry change;
                      change.id = id;
                      change.username = username;
                      if (new_password) {
                        change.password = *new_password;
                      }
                      if (!session.delegate->ChangeCredential(change)) {
                        return reply.Error("Couldn’t change the password");
                      }
                      bay::Settle(
                          std::move(session), std::move(reply),
                          bay::Saved(
                              origin, username,
                              new_password ? std::optional(base::UTF8ToUTF16(
                                                 *new_password))
                                           : std::nullopt),
                          bay::kSettleChecks);
                    },
                    entry->id, origin, new_username.value_or(username),
                    new_password));
          },
          std::move(call->origin), std::move(call->username),
          std::move(call->new_username), std::move(call->new_password)));
}

NN_ENGINE_SERVICE(nn_passwords_remove, PasswordsRemove) {
  NN_PASSWORDS_OPEN();
  bay::WithList(
      std::move(*session), call.TakeReply(),
      base::BindOnce(
          [](std::string origin, std::string username, Session session,
             ReplyOf<Done> reply, const Entries& entries) {
            const auto* entry = bay::Find(entries, origin, username);
            if (!entry) {
              return reply.Ok();
            }
            session.delegate->RemoveCredential(entry->id, entry->stored_in);
            bay::Settle(std::move(session), std::move(reply),
                              bay::Gone(origin, username),
                              bay::kSettleChecks);
          },
          std::move(call->origin), std::move(call->username)));
}

NN_ENGINE_SERVICE(nn_passwords_exceptions, PasswordsExceptions) {
  NN_PASSWORDS_OPEN();
  base::WeakPtr<extensions::PasswordsPrivateDelegate> delegate =
      session->delegate;
  delegate->GetPasswordExceptionsList(base::BindOnce(
      [](Session, ReplyOf<Origins> reply,
         const extensions::PasswordsPrivateDelegate::ExceptionEntries&
             exceptions) {
        Origins answer;
        for (const auto& exception : exceptions) {
          std::string origin = bay::ExceptionOrigin(exception);
          if (!origin.empty()) {
            answer.origins.push_back(std::move(origin));
          }
        }
        reply.Send(std::move(answer));
      },
      std::move(*session), call.TakeReply()));
}

NN_ENGINE_SERVICE(nn_passwords_allow, PasswordsAllow) {
  NN_PASSWORDS_OPEN();
  base::WeakPtr<extensions::PasswordsPrivateDelegate> delegate =
      session->delegate;
  delegate->GetPasswordExceptionsList(base::BindOnce(
      [](std::string origin, Session session, ReplyOf<Done> reply,
         const extensions::PasswordsPrivateDelegate::ExceptionEntries&
             exceptions) {
        std::vector<int> ids;
        for (const auto& exception : exceptions) {
          if (bay::ExceptionOrigin(exception) == origin) {
            ids.push_back(exception.id);
          }
        }
        for (int id : ids) {
          if (session.alive()) {
            session.delegate->RemovePasswordException(id);
          }
        }
        reply.Ok();
      },
      std::move(call->origin), std::move(*session), call.TakeReply()));
}

NN_ENGINE_SERVICE(nn_passwords_export, PasswordsExport) {
  NN_PASSWORDS_OPEN();
  if (!base::FilePath::FromUTF8Unsafe(call->path).IsAbsolute()) {
    return call.TakeReply().Error("an absolute path required");
  }
  bay::WithList(
      std::move(*session), call.TakeReply(),
      base::BindOnce(
          [](std::string path, Session session, ReplyOf<ExportEnded> reply, const Entries&) {
            // As Chrome's export: a reauth every time (no validity window).
            bay::Reauthenticate(
                std::move(session), std::move(reply),
                IDS_PASSWORDS_PAGE_EXPORT_AUTHENTICATION_PROMPT_BIOMETRIC_SUFFIX,
                base::TimeDelta(),
                base::BindOnce(
                    [](std::string path, Session session, ReplyOf<ExportEnded> reply,
                       bool authenticated) {
                      if (!authenticated) {
                        ExportEnded answer;
                        answer.status = "reauthFailed";
                        return reply.Send(std::move(answer));
                      }
                      session.state->Export(session.delegate.get(),
                                            base::FilePath::FromUTF8Unsafe(path),
                                            std::move(session.busy),
                                            std::move(reply));
                    },
                    path));
          },
          std::move(call->path)));
}
