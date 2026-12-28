// Copyright 2026 Bay. Apache-2.0.

#include "chrome/browser/bay/desktop/shared_folders.h"

#include <map>
#include <memory>
#include <set>
#include <utility>

#include "base/files/file_path_watcher.h"
#include "base/files/file_util.h"
#include "base/files/important_file_writer.h"
#include "base/functional/bind.h"
#include "base/json/json_writer.h"
#include "base/no_destructor.h"
#include "base/path_service.h"
#include "base/synchronization/lock.h"
#include "base/task/bind_post_task.h"
#include "base/task/sequenced_task_runner.h"
#include "base/task/thread_pool.h"
#include "chrome/browser/bay/desktop/grants_file.h"
#include "chrome/common/chrome_paths.h"

namespace bay {
namespace {

constexpr char kGrantsFile[] = "BaySharedFolders.json";
constexpr size_t kMaxGrants = 64;

std::string Success(base::Value value = {}) {
  return base::WriteJson(base::DictValue().Set("value", std::move(value)))
      .value_or("{}");
}
std::string Failure(const char* code, const char* message) {
  return base::WriteJson(
             base::DictValue().Set(
                 "error",
                 base::DictValue().Set("code", code).Set("message", message)))
      .value_or("{}");
}

base::FilePath GrantsPath() {
  base::FilePath dir;
  return base::PathService::Get(chrome::DIR_USER_DATA, &dir)
             ? dir.AppendASCII(kGrantsFile)
             : base::FilePath();
}

// The grants, process-wide and behind a lock: the picker grants on a blocking
// sequence while every host's operations check them on theirs.
class Grants {
 public:
  static Grants& Get() {
    static base::NoDestructor<Grants> grants;
    return *grants;
  }

  bool Has(const base::FilePath& folder) {
    base::AutoLock hold(lock_);
    return Load() && paths_.contains(folder.AsUTF8Unsafe());
  }

  bool Add(const base::FilePath& folder) {
    base::AutoLock hold(lock_);
    const std::string path = folder.AsUTF8Unsafe();
    if (!Load() || (!paths_.contains(path) && paths_.size() >= kMaxGrants)) {
      return false;
    }
    const bool added = paths_.insert(path).second;
    if (Save()) {
      return true;
    }
    if (added) {
      paths_.erase(path);
    }
    return false;
  }

 private:
  // False while the saved grants can't be read: nothing is saved over them.
  bool Load() {
    if (loaded_) {
      return true;
    }
    const base::FilePath path = GrantsPath();
    const auto saved = path.empty() ? std::nullopt : ReadGrantsFile(path);
    if (!saved) {
      return false;
    }
    loaded_ = true;
    if (const base::ListValue* folders = saved->FindList("folders")) {
      for (const base::Value& folder : *folders) {
        if (folder.is_string() && paths_.size() < kMaxGrants) {
          paths_.insert(folder.GetString());
        }
      }
    }
    return true;
  }

  bool Save() {
    base::ListValue folders;
    for (const std::string& path : paths_) {
      folders.Append(path);
    }
    const base::FilePath path = GrantsPath();
    return !path.empty() &&
           base::ImportantFileWriter::WriteFileAtomically(
               path, base::WriteJson(
                         base::DictValue().Set("folders", std::move(folders)))
                         .value_or("{}"));
  }

  base::Lock lock_;
  std::set<std::string> paths_;
  bool loaded_ = false;
};

base::FilePath FolderArg(const base::ListValue& args, size_t index) {
  return index < args.size() && args[index].is_string()
             ? base::FilePath::FromUTF8Unsafe(args[index].GetString())
             : base::FilePath();
}

}  // namespace

// The folders being watched, on the disk sequence.
class SharedFolders::Watchers {
 public:
  explicit Watchers(base::RepeatingCallback<void(const std::string&)> changed)
      : changed_(std::move(changed)) {}

  // Whether the folder is watched now, or isn't as asked.
  bool Set(base::FilePath folder, bool on) {
    const std::string key = folder.AsUTF8Unsafe();
    watchers_.erase(key);
    if (!on) {
      return true;
    }
    if (!SharedFolders::Granted(folder)) {
      return false;
    }
    auto watcher = std::make_unique<base::FilePathWatcher>();
    if (!watcher->Watch(folder, base::FilePathWatcher::Type::kNonRecursive,
                        base::BindRepeating(&Watchers::Changed,
                                            base::Unretained(this), key))) {
      return false;
    }
    watchers_[key] = std::move(watcher);
    return true;
  }

 private:
  void Changed(const std::string& key, const base::FilePath&, bool error) {
    changed_.Run(key);
  }

  base::RepeatingCallback<void(const std::string&)> changed_;
  std::map<std::string, std::unique_ptr<base::FilePathWatcher>> watchers_;
};

base::ListValue SharedFolders::SupportedMethods() {
  base::ListValue methods;
  for (const char* method :
       {"pick", "watch"}) {
    methods.Append(std::string("BaySharedFolders.") + method);
  }
  return methods;
}

std::optional<base::DictValue> SharedFolders::Grant(
    const base::FilePath& folder) {
  const base::FilePath absolute = base::MakeAbsoluteFilePath(folder);
  if (absolute.empty() || !base::DirectoryExists(absolute) ||
      !Grants::Get().Add(absolute)) {
    return std::nullopt;
  }
  return base::DictValue()
      .Set("path", absolute.AsUTF8Unsafe())
      .Set("name", absolute.BaseName().AsUTF8Unsafe());
}

bool SharedFolders::Granted(const base::FilePath& folder) {
  return !folder.empty() && folder.IsAbsolute() && Grants::Get().Has(folder);
}

SharedFolders::SharedFolders(
    base::RepeatingCallback<void(const std::string&)> changed)
    : disk_(base::ThreadPool::CreateSequencedTaskRunner(
          {base::MayBlock(), base::TaskPriority::USER_VISIBLE})),
      watchers_(disk_, base::BindPostTaskToCurrentDefault(std::move(changed))) {
}

SharedFolders::~SharedFolders() = default;

bool SharedFolders::Dispatch(const std::string& module,
                             const std::string& method,
                             const base::ListValue& args,
                             Response& response) {
  if (module != "BaySharedFolders") {
    return false;
  }
  if (method != "watch") {
    std::move(response).Run(
        Failure("unsupported_method", "Unknown shared folder method"));
    return true;
  }
  const bool on = args.size() > 1 && args[1].is_bool() && args[1].GetBool();
  watchers_.AsyncCall(&Watchers::Set)
      .WithArgs(FolderArg(args, 0), on)
      .Then(base::BindOnce(
          [](Response reply, bool done) {
            std::move(reply).Run(
                done ? Success()
                     : Failure("watch_failed", "This folder can’t be watched"));
          },
          std::move(response)));
  return true;
}

}  // namespace bay
