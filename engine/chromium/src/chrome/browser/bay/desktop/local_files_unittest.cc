// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/local_files.h"

#include "base/files/file_util.h"
#include "base/files/scoped_temp_dir.h"
#include "build/build_config.h"
#include "testing/gtest/include/gtest/gtest.h"

namespace bay {
namespace {
class LocalFileGrantsTest : public testing::Test {
 protected:
  void SetUp() override {
    ASSERT_TRUE(temp_.CreateUniqueTempDir());
    root_ = base::MakeAbsoluteFilePath(temp_.GetPath()).AppendASCII("Notes");
    ASSERT_TRUE(base::CreateDirectory(root_.AppendASCII("Drafts")));
    ASSERT_TRUE(base::WriteFile(root_.AppendASCII("b.pdf"), "pdf"));
    ASSERT_TRUE(base::WriteFile(root_.AppendASCII("a.txt"), "txt"));
    ASSERT_TRUE(base::WriteFile(root_.AppendASCII(".hidden"), "x"));
    ASSERT_TRUE(base::WriteFile(temp_.GetPath().AppendASCII("secret"), "x"));
  }
  base::FilePath Store() { return temp_.GetPath().AppendASCII("grants.json"); }
  std::string Root() { return root_.AsUTF8Unsafe(); }
  base::ScopedTempDir temp_;
  base::FilePath root_;
};

TEST_F(LocalFileGrantsTest, NothingWithoutAGrant) {
  LocalFileGrants grants(Store());
  EXPECT_EQ(*grants.Inspect(Root(), "").FindString("status"), "inaccessible");
  EXPECT_EQ(*grants.Inspect("/no/such/place", "").FindString("status"),
            "missing");
  EXPECT_TRUE(grants.List(Root(), "").FindList("entries")->empty());
}
TEST_F(LocalFileGrantsTest, AGrantedFolderListsFoldersFirstWithoutHiddenFiles) {
  LocalFileGrants grants(Store());
  const auto pin = grants.Grant(root_, std::nullopt);
  ASSERT_TRUE(pin);
  EXPECT_EQ(*pin->FindString("kind"), "folder");
  EXPECT_EQ(*pin->FindString("name"), "Notes");
  const auto listing = grants.List(Root(), "");
  const auto& entries = *listing.FindList("entries");
  ASSERT_EQ(entries.size(), 3u);
  EXPECT_EQ(*entries[0].GetDict().FindString("name"), "Drafts");
  EXPECT_EQ(*entries[1].GetDict().FindString("name"), "a.txt");
  EXPECT_EQ(*entries[2].GetDict().FindString("relativePath"), "b.pdf");
  const auto pdf = grants.Inspect(Root(), "b.pdf");
  EXPECT_EQ(*pdf.FindString("status"), "available");
  EXPECT_EQ(pdf.FindBool("browserReadable"), true);
  EXPECT_EQ(grants.Inspect(Root(), "a.txt").FindBool("browserReadable"),
            false);
}
TEST_F(LocalFileGrantsTest, NeverReachesOutsideTheGrant) {
  LocalFileGrants grants(Store());
  ASSERT_TRUE(grants.Grant(root_, std::nullopt));
  for (const char* relative : {"../secret", "Drafts/../../secret", "/etc"})
    EXPECT_FALSE(grants.Authorized(Root(), relative)) << relative;
#if BUILDFLAG(IS_POSIX)
  ASSERT_TRUE(base::CreateSymbolicLink(temp_.GetPath().AppendASCII("secret"),
                                       root_.AppendASCII("link")));
  EXPECT_FALSE(grants.Authorized(Root(), "link"));
  EXPECT_EQ(*grants.Inspect(Root(), "link").FindString("status"),
            "inaccessible");
#endif
}
TEST_F(LocalFileGrantsTest, WhatIsGoneFromAGrantedFolderIsMissing) {
  LocalFileGrants grants(Store());
  ASSERT_TRUE(grants.Grant(root_, std::nullopt));
  ASSERT_TRUE(base::DeleteFile(root_.AppendASCII("a.txt")));
  for (const char* relative : {"a.txt", "Drafts/old/note.txt"}) {
    EXPECT_EQ(*grants.Inspect(Root(), relative).FindString("status"), "missing")
        << relative;
  }
}
TEST_F(LocalFileGrantsTest, GrantsLastAndAnAliasKeepsAPinValid) {
  {
    LocalFileGrants grants(Store());
    ASSERT_TRUE(grants.Grant(root_.AppendASCII("a.txt"), "/old/place.txt"));
  }
  LocalFileGrants reloaded(Store());
  EXPECT_EQ(*reloaded.Inspect("/old/place.txt", "").FindString("status"),
            "available");
  EXPECT_FALSE(reloaded.Grant(root_.AppendASCII("missing"), std::nullopt));
#if BUILDFLAG(IS_POSIX)
  int mode = 0;
  ASSERT_TRUE(base::GetPosixFilePermissions(Store(), &mode));
  EXPECT_EQ(mode, 0600);
#endif
}
// A folder where the file belongs can be neither read nor replaced.
TEST_F(LocalFileGrantsTest, GrantsThatCantBeReadAreNotReplaced) {
  {
    LocalFileGrants grants(Store());
    ASSERT_TRUE(grants.Grant(root_.AppendASCII("a.txt"), "/old/place.txt"));
  }
  const auto kept = temp_.GetPath().AppendASCII("kept.json");
  ASSERT_TRUE(base::Move(Store(), kept));
  ASSERT_TRUE(base::CreateDirectory(Store()));
  LocalFileGrants grants(Store());
  EXPECT_FALSE(grants.Authorized("/old/place.txt", ""));
  EXPECT_FALSE(grants.Grant(root_, std::nullopt));
  ASSERT_TRUE(base::DeletePathRecursively(Store()));
  ASSERT_TRUE(base::Move(kept, Store()));
  EXPECT_TRUE(grants.Grant(root_, std::nullopt));
  LocalFileGrants reloaded(Store());
  EXPECT_TRUE(reloaded.Authorized("/old/place.txt", ""));
  EXPECT_TRUE(reloaded.Authorized(Root(), ""));
}
TEST_F(LocalFileGrantsTest, AFileThatHoldsNoGrantsIsKeptAside) {
  ASSERT_TRUE(base::WriteFile(Store(), "{\"/old/pla"));
  LocalFileGrants grants(Store());
  EXPECT_TRUE(grants.Grant(root_, std::nullopt));
  EXPECT_TRUE(base::PathExists(Store().AddExtensionASCII("unreadable")));
}
TEST_F(LocalFileGrantsTest, AGrantThatCantBeSavedIsTakenBack) {
  LocalFileGrants grants(Store());
  ASSERT_TRUE(grants.Grant(root_.AppendASCII("a.txt"), "/pin"));
  ASSERT_TRUE(base::DeleteFile(Store()));
  ASSERT_TRUE(base::CreateDirectory(Store().AppendASCII("in the way")));
  EXPECT_FALSE(grants.Grant(root_.AppendASCII("b.pdf"), "/pin"));
  EXPECT_EQ(grants.Authorized("/pin", ""), root_.AppendASCII("a.txt"));
  EXPECT_FALSE(grants.Authorized(Root() + "/b.pdf", ""));
}
}  // namespace
}  // namespace bay
