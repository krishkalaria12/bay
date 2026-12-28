// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/shared_folders.h"

#include "base/files/file_util.h"
#include "base/files/scoped_temp_dir.h"
#include "base/functional/callback_helpers.h"
#include "base/json/json_writer.h"
#include "base/test/scoped_path_override.h"
#include "base/test/task_environment.h"
#include "base/test/test_future.h"
#include "chrome/common/chrome_paths.h"
#include "testing/gtest/include/gtest/gtest.h"

namespace bay {
namespace {

std::string Watch(SharedFolders& folders, const base::FilePath& path) {
  base::test::TestFuture<const std::string&> reply;
  SharedFolders::Response response = reply.GetCallback();
  EXPECT_TRUE(folders.Dispatch(
      "BaySharedFolders", "watch",
      base::ListValue().Append(path.AsUTF8Unsafe()).Append(true), response));
  return reply.Take();
}

// One test: the grants belong to the process and are read once.
TEST(SharedFoldersTest, OnlySavedGrantsCountAndAFailedWatchSaysSo) {
  base::test::TaskEnvironment environment;
  base::ScopedTempDir temp;
  ASSERT_TRUE(temp.CreateUniqueTempDir());
  const base::FilePath root = base::MakeAbsoluteFilePath(temp.GetPath());
  base::ScopedPathOverride data(chrome::DIR_USER_DATA, root);
  const base::FilePath store = root.AppendASCII("BaySharedFolders.json");
  const base::FilePath first = root.AppendASCII("first");
  const base::FilePath second = root.AppendASCII("second");
  ASSERT_TRUE(base::CreateDirectory(first));
  ASSERT_TRUE(base::CreateDirectory(second));

  // A folder where the file belongs can be neither read nor replaced.
  ASSERT_TRUE(base::CreateDirectory(store.AppendASCII("in the way")));
  EXPECT_FALSE(SharedFolders::Grant(first));
  EXPECT_FALSE(SharedFolders::Granted(first));

  ASSERT_TRUE(base::DeletePathRecursively(store));
  ASSERT_TRUE(base::WriteFile(
      store, *base::WriteJson(base::DictValue().Set(
                 "folders", base::ListValue().Append(first.AsUTF8Unsafe())))));
  EXPECT_TRUE(SharedFolders::Granted(first));

  ASSERT_TRUE(base::DeleteFile(store));
  ASSERT_TRUE(base::CreateDirectory(store.AppendASCII("in the way")));
  EXPECT_FALSE(SharedFolders::Grant(second));
  EXPECT_FALSE(SharedFolders::Granted(second));
  EXPECT_TRUE(SharedFolders::Granted(first));

  SharedFolders folders{base::DoNothing()};
  EXPECT_NE(Watch(folders, first).find("\"value\""), std::string::npos);
  EXPECT_NE(Watch(folders, second).find("\"error\""), std::string::npos);
}

}  // namespace
}  // namespace bay
