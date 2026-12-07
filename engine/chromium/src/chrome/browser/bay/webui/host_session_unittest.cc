// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/webui/host_session.h"

#include <memory>
#include <string>
#include <utility>
#include <vector>

#include "base/files/file_path.h"
#include "base/files/file_util.h"
#include "base/functional/bind.h"
#include "base/json/json_reader.h"
#include "base/json/json_writer.h"
#include "base/memory/weak_ptr.h"
#include "base/path_service.h"
#include "base/test/bind.h"
#include "base/test/scoped_path_override.h"
#include "base/test/test_future.h"
#include "build/build_config.h"
#include "chrome/browser/bay/webui/desktop_services.h"
#include "chrome/browser/bay/webui/install_prompts.h"
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
#include "chrome/browser/bay/webui/local_files.h"
#include "chrome/browser/bay/webui/shared_folders.h"
#endif
#include "chrome/browser/bay/webui/window_registry.h"
#include "chrome/browser/ui/browser_window/test/mock_browser_window_interface.h"
#include "chrome/common/chrome_paths.h"
#include "chrome/test/base/testing_profile.h"
#include "content/public/test/browser_task_environment.h"
#include "testing/gmock/include/gmock/gmock.h"
#include "testing/gtest/include/gtest/gtest.h"

namespace bay {

// Deliberately no RenderViewHost harness, WebContents, Mojo pipe or WebUI.
class HostSessionTest : public testing::Test {
 protected:
  struct Call {
    std::string name;
    std::string profile;
    std::string args;
    HostSession::EngineReply reply;
    void* context;
    void Complete(const char* json) const { reply(context, json); }
  };
  void SetUp() override { session_ = MakeSession(); }
  void TearDown() override {
    session_.reset();
    WindowRegistry::Get().SetCoordinatorSessionProvider({});
    task_environment_.RunUntilIdle();
  }
  std::unique_ptr<HostSession> MakeSession() {
    return std::make_unique<HostSession>(
        HostContext::ForCoordinator(profile_),
        base::BindLambdaForTesting([this](std::string_view name,
                                          const char* profile, const char* args,
                                          HostSession::EngineReply reply,
                                          void* context) {
          calls_.push_back({std::string(name), profile, args, reply, context});
          if (synchronous_reply_)
            reply(context, synchronous_reply_);
          return dispatch_available_;
        }));
  }
  std::string Invoke(const char* module, const char* method, const char* args) {
    base::test::TestFuture<const std::string&> result;
    session_->Invoke(module, method, args, result.GetCallback());
    return result.Get();
  }
  void ExpectError(const std::string& response, const char* code) {
    auto result = base::JSONReader::ReadDict(response, base::JSON_PARSE_RFC);
    ASSERT_TRUE(result);
    const auto* actual = result->FindStringByDottedPath("error.code");
    ASSERT_TRUE(actual);
    EXPECT_EQ(*actual, code);
  }
  void BroadcastWindowEvent() {
    WindowRegistry::Get().Broadcast(base::DictValue().Set("type", "test"));
  }
  void PublishHostInfo() { WindowRegistry::Get().PublishHostInfo(); }
  void EngineEvent(const char* topic, const char* json) {
    HostSession::EngineEvent(nullptr, topic, json);
  }
  void ListPasswords(HostSession::Response response) {
    session_->Invoke("BayCEF", "listPasswords", R"(["work"])",
                     std::move(response));
  }

  content::BrowserTaskEnvironment task_environment_;
  base::ScopedPathOverride user_data_{chrome::DIR_USER_DATA};
  TestingProfile profile_;
  std::vector<Call> calls_;
  bool dispatch_available_ = true;
  const char* synchronous_reply_ = nullptr;
  std::unique_ptr<HostSession> session_;
};

TEST_F(HostSessionTest, RegistersWithoutDocumentAndPreservesCoordinatorRole) {
  EXPECT_TRUE(session_->is_coordinator());
  EXPECT_EQ(session_->context().profile(), &profile_);
  EXPECT_FALSE(session_->browser());
  EXPECT_FALSE(session_->document_contents());
  EXPECT_TRUE(session_->window_id().empty());
  EXPECT_FALSE(session_->can_receive_events());
  ASSERT_EQ(WindowRegistry::Get().Sessions().size(), 1u);
  EXPECT_EQ(WindowRegistry::Get().Sessions()[0].get(), session_.get());
  EXPECT_EQ(Invoke("BayShell", "windowIds", "[]"), R"({"value":[]})");
  EXPECT_EQ(Invoke("BayShell", "windowFrame", R"(["missing"])"),
            R"({"value":null})");
  ExpectError(Invoke("BayShell", "windowState", R"(["missing"])"),
              "window_error");
  ExpectError(Invoke("BayWebView", "unmount", "[1]"), "unsupported_method");
  auto weak = session_->GetWeakPtr();
  session_.reset();
  EXPECT_FALSE(weak);
  EXPECT_TRUE(WindowRegistry::Get().Sessions().empty());
}

TEST_F(HostSessionTest, CoordinatorCannotAcquirePagesAndCallbacksExpireWeakly) {
  EXPECT_FALSE(session_->MountPage({}).error.empty());
  EXPECT_FALSE(session_->PageForLease(1));
  EXPECT_FALSE(session_->ActivatePage(1));
  EXPECT_FALSE(session_->FocusPage(1));
  EXPECT_FALSE(session_->UnmountPage(1));
  auto lookup = session_->GetPageLookup();
  auto focus = session_->GetPageFocusCallback();
  session_.reset();
  EXPECT_FALSE(lookup.Run(1));
  focus.Run(1);
}

TEST_F(HostSessionTest, ValidatesContractsAndLogicalProfilesBeforeDispatch) {
  ExpectError(Invoke("BayCEF", "engineCall", "{}"), "invalid_args");
  ExpectError(Invoke("BayCEF", "engineCall", "[]"), "invalid_args");
  ExpectError(Invoke("BayCEF", "unknown", "[]"), "unknown_method");
  ExpectError(Invoke("BayCEF", "engineCall", R"(["nn_unknown", "", "{}"])"),
              "unsupported_engine_call");
  ExpectError(Invoke("BayCEF", "engineCall",
                     R"(["nn_history_query", "../Default", "{}"])"),
              "invalid_profile");
  ExpectError(Invoke("BayCEF", "engineCall",
                     R"(["nn_history_query", "incognito:w1", "{}"])"),
              "invalid_profile");
  ExpectError(
      Invoke("BayCEF", "engineCall", R"(["nn_history_query", "", "[]"])"),
      "invalid_args");
  ExpectError(Invoke("BayCEF", "engineCall",
                     R"(["nn_history_query", "", {"query":"keep me"}])"),
              "invalid_args");
  EXPECT_TRUE(calls_.empty());
}

TEST_F(HostSessionTest, SerializedEngineArgumentsReachTheDispatcherUnchanged) {
  synchronous_reply_ = "{}";
  Invoke("BayCEF", "engineCall",
         R"(["nn_history_query", "", "{\"query\":\"keep me\",\"limit\":3,\"options\":{\"exact\":true}}"])");
  ASSERT_EQ(calls_.size(), 1u);
  const auto arguments =
      base::JSONReader::ReadDict(calls_[0].args, base::JSON_PARSE_RFC);
  ASSERT_TRUE(arguments);
  EXPECT_EQ(*arguments->FindString("query"), "keep me");
  EXPECT_EQ(arguments->FindInt("limit"), 3);
  EXPECT_EQ(arguments->FindBoolByDottedPath("options.exact"), true);
}

TEST_F(HostSessionTest, EngineInfoDoesNotRequireADocument) {
  const auto reply = base::JSONReader::ReadDict(
      Invoke("BayCEF", "engineInfo", "[]"), base::JSON_PARSE_RFC);
  ASSERT_TRUE(reply);
  EXPECT_EQ(reply->FindIntByDottedPath("value.liveBrowsers"), 0);
  EXPECT_EQ(*reply->FindStringByDottedPath("value.engine"), "NNCore");
  EXPECT_EQ(
      *reply->FindStringByDottedPath("value.dataDirectory"),
      base::PathService::CheckedGet(chrome::DIR_USER_DATA).AsUTF8Unsafe());
  EXPECT_FALSE(session_->document_contents());
  EXPECT_TRUE(calls_.empty());
}

TEST_F(HostSessionTest, UnhandledDesktopDispatchLeavesTheResponseUntouched) {
  base::test::TestFuture<const std::string&> result;
  HostSession::Response response = result.GetCallback();
  EXPECT_FALSE(
      session_->DispatchDesktopModule("BayCEF", "engineCall", {}, response));
  ASSERT_TRUE(response);
  std::move(response).Run("untouched");
  EXPECT_EQ(result.Get(), "untouched");
}

#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
TEST_F(HostSessionTest, SharedFolderAndLocalFileBackendsNeedNoDocument) {
  const auto folder = base::MakeAbsoluteFilePath(
      base::PathService::CheckedGet(chrome::DIR_USER_DATA));
  const auto file = folder.AppendASCII("native.txt");
  ASSERT_TRUE(base::WriteFile(file, "native"));
  const auto args =
      base::WriteJson(base::ListValue().Append(file.AsUTF8Unsafe()).Append(""));
  ASSERT_TRUE(args);
  auto result = base::JSONReader::ReadDict(
      Invoke("BayLocalFiles", "inspect", args->c_str()), base::JSON_PARSE_RFC);
  ASSERT_TRUE(result);
  EXPECT_EQ(*result->FindStringByDottedPath("value.status"), "inaccessible");
  ASSERT_TRUE(LocalFileGrants::Get().Grant(file, std::nullopt));
  result = base::JSONReader::ReadDict(
      Invoke("BayLocalFiles", "inspect", args->c_str()), base::JSON_PARSE_RFC);
  ASSERT_TRUE(result);
  EXPECT_EQ(*result->FindStringByDottedPath("value.status"), "available");
  const auto write = base::WriteJson(base::ListValue()
                                         .Append(folder.AsUTF8Unsafe())
                                         .Append("link.url")
                                         .Append("https://bay.test"));
  ASSERT_TRUE(write);
  EXPECT_EQ(Invoke("BaySharedFolders", "write", write->c_str()),
            R"({"value":false})");
  ASSERT_TRUE(SharedFolders::Grant(folder));
  EXPECT_EQ(Invoke("BaySharedFolders", "write", write->c_str()),
            R"({"value":true})");
  const auto read =
      base::WriteJson(base::ListValue().Append(folder.AsUTF8Unsafe()));
  ASSERT_TRUE(read);
  result = base::JSONReader::ReadDict(
      Invoke("BaySharedFolders", "read", read->c_str()), base::JSON_PARSE_RFC);
  ASSERT_TRUE(result);
  const auto* entries = result->FindListByDottedPath("value.entries");
  ASSERT_TRUE(entries);
  ASSERT_EQ(entries->size(), 1u);
  EXPECT_EQ(*(*entries)[0].GetDict().FindString("text"), "https://bay.test");
  EXPECT_EQ(Invoke("BaySharedFolders", "forget", read->c_str()),
            R"({"value":null})");
  EXPECT_EQ(Invoke("BaySharedFolders", "write", write->c_str()),
            R"({"value":false})");
  EXPECT_FALSE(session_->document_contents());
  EXPECT_TRUE(calls_.empty());
}

TEST_F(HostSessionTest, FilePromptsAndDropsCannotBorrowAWindow) {
  EXPECT_FALSE(session_->RecordFileDrop({}));
  ExpectError(Invoke("BaySharedFolders", "pick", "[]"), "window_required");
  ExpectError(Invoke("BayLocalFiles", "reconnect", R"(["/old", "folder"])"),
              "window_required");
  ExpectError(Invoke("BayLocalFiles", "acceptDrop", R"([["/untrusted"]])"),
              "invalid_args");
  EXPECT_EQ(Invoke("BayLocalFiles", "acceptDrop", "[]"),
            R"({"value":{"errors":[],"files":[]}})");
  ExpectError(Invoke("BayLocalFiles", "startDrag", R"(["/untrusted", null])"),
              "unsupported_method");
  ExpectError(Invoke("BayLocalFiles", "devDrop", R"(["window", []])"),
              "unsupported_method");
}

TEST_F(HostSessionTest, NativeDropBelongsToItsLiveOriginatingSession) {
  class Window : public MockBrowserWindowInterface {
   public:
    bool IsNormalBrowser() const override { return true; }
  };
  testing::NiceMock<Window> first;
  testing::NiceMock<Window> second;
  base::WeakPtrFactory<BrowserWindowInterface> first_weak(&first);
  base::WeakPtrFactory<BrowserWindowInterface> second_weak(&second);
  ON_CALL(first, GetProfile()).WillByDefault(testing::Return(&profile_));
  ON_CALL(second, GetProfile()).WillByDefault(testing::Return(&profile_));
  ON_CALL(first, GetWeakPtr())
      .WillByDefault(testing::Return(first_weak.GetWeakPtr()));
  ON_CALL(second, GetWeakPtr())
      .WillByDefault(testing::Return(second_weak.GetWeakPtr()));
  auto origin = std::make_unique<HostSession>(HostContext::ForWindow(first));
  HostSession other(HostContext::ForWindow(second));
  const auto file = base::PathService::CheckedGet(chrome::DIR_USER_DATA)
                        .AppendASCII("drop.txt");
  ASSERT_TRUE(base::WriteFile(file, "drop"));
  ASSERT_TRUE(origin->RecordFileDrop({file}));
  base::test::TestFuture<const std::string&> other_drop;
  other.Invoke("BayLocalFiles", "acceptDrop", "[]", other_drop.GetCallback());
  EXPECT_EQ(other_drop.Get(), R"({"value":{"errors":[],"files":[]}})");
  base::test::TestFuture<const std::string&> accepted;
  origin->Invoke("BayLocalFiles", "acceptDrop", "[]", accepted.GetCallback());
  const auto result =
      base::JSONReader::ReadDict(accepted.Get(), base::JSON_PARSE_RFC);
  ASSERT_TRUE(result);
  const auto* files = result->FindListByDottedPath("value.files");
  ASSERT_TRUE(files);
  ASSERT_EQ(files->size(), 1u);
  EXPECT_EQ(*(*files)[0].GetDict().FindString("name"), "drop.txt");
  base::test::TestFuture<const std::string&> repeated;
  origin->Invoke("BayLocalFiles", "acceptDrop", "[]", repeated.GetCallback());
  EXPECT_EQ(repeated.Get(), R"({"value":{"errors":[],"files":[]}})");
  ASSERT_TRUE(origin->RecordFileDrop({file}));
  first_weak.InvalidateWeakPtrs();
  EXPECT_FALSE(origin->RecordFileDrop({file}));
  base::test::TestFuture<const std::string&> closed;
  origin->Invoke("BayLocalFiles", "acceptDrop", "[]", closed.GetCallback());
  ExpectError(closed.Get(), "window_required");
  origin.reset();
  base::test::TestFuture<const std::string&> replacement;
  other.Invoke("BayLocalFiles", "acceptDrop", "[]", replacement.GetCallback());
  EXPECT_EQ(replacement.Get(), R"({"value":{"errors":[],"files":[]}})");
}

TEST_F(HostSessionTest, FolderAndFileRepliesCancelOnceOnSessionTeardown) {
  int replies = 0;
  auto cancelled = base::BindLambdaForTesting([&](const std::string& result) {
    ++replies;
    ExpectError(result, "host_closed");
  });
  session_->Invoke("BayLocalFiles", "inspect", R"(["/missing", ""])",
                   cancelled);
  session_->Invoke("BaySharedFolders", "read", R"(["/missing"])", cancelled);
  EXPECT_EQ(replies, 0);
  session_.reset();
  EXPECT_EQ(replies, 2);
  task_environment_.RunUntilIdle();
  EXPECT_EQ(replies, 2);
}
#endif

#if BUILDFLAG(IS_LINUX)
TEST_F(HostSessionTest, NativeAuthorityAndValidationWorkWithoutADocument) {
  ExpectError(Invoke("BayShell", "pickFiles", "[]"), "window_required");
  ExpectError(Invoke("BayKeychain", "get", "[7]"), "invalid_args");
  ExpectError(Invoke("BayShell", "copyText", "[7]"), "invalid_args");
  EXPECT_FALSE(session_->document_contents());
  EXPECT_TRUE(calls_.empty());
}

TEST_F(HostSessionTest, DesktopPreparationPublishesTheExistingSystemSnapshot) {
  base::test::TestFuture<void> prepared;
  session_->PrepareDesktopServices(prepared.GetCallback());
  EXPECT_TRUE(prepared.Wait());
  ASSERT_TRUE(session_->desktop_services().ready());
  const auto snapshots = session_->desktop_services().Snapshots();
  const auto* system = snapshots.FindByDottedPath("BayApp.systemInfo");
  ASSERT_TRUE(system);
  EXPECT_EQ(
      Invoke("BayApp", "systemInfo", "[]"),
      base::WriteJson(base::DictValue().Set("value", system->Clone())).value());
  EXPECT_FALSE(session_->document_contents());
}

TEST_F(HostSessionTest, DesktopTeardownSettlesPendingRepliesOnce) {
  base::test::TestFuture<void> prepared;
  session_->PrepareDesktopServices(prepared.GetCallback());
  ASSERT_TRUE(prepared.Wait());
  const auto args = base::WriteJson(base::ListValue().Append(
      base::PathService::CheckedGet(chrome::DIR_USER_DATA)
          .AppendASCII("missing-file")
          .AsUTF8Unsafe()));
  ASSERT_TRUE(args);
  int replies = 0;
  session_->Invoke("BaySystem", "fileExists", *args,
                   base::BindLambdaForTesting([&](const std::string& response) {
                     ++replies;
                     ExpectError(response, "host_closed");
                   }));
  EXPECT_EQ(replies, 0);
  session_.reset();
  EXPECT_EQ(replies, 1);
  task_environment_.RunUntilIdle();
  EXPECT_EQ(replies, 1);
}
#endif

TEST_F(HostSessionTest, EngineRepliesStayWithTheirSessionAndCompleteOnce) {
  base::test::TestFuture<const std::string&> first;
  base::test::TestFuture<const std::string&> second;
  session_->Invoke("BayCEF", "engineCall", R"(["nn_history_query", "", "{}"])",
                   first.GetCallback());
  auto other = MakeSession();
  other->Invoke("BayCEF", "engineCall", R"(["nn_history_query", "work", "{}"])",
                second.GetCallback());
  ASSERT_EQ(calls_.size(), 2u);
  EXPECT_EQ(calls_[0].name, "nn_history_query");
  EXPECT_EQ(calls_[0].profile,
            base::PathService::CheckedGet(chrome::DIR_USER_DATA)
                .AppendASCII("Default")
                .AsUTF8Unsafe());
  EXPECT_EQ(calls_[1].profile,
            base::PathService::CheckedGet(chrome::DIR_USER_DATA)
                .AppendASCII("work")
                .AsUTF8Unsafe());
  calls_[1].Complete(R"({"id":2})");
  EXPECT_EQ(second.Get(), R"({"value":"{\"id\":2}"})");
  EXPECT_FALSE(first.IsReady());
  calls_[0].Complete(R"({"id":1})");
  EXPECT_EQ(first.Get(), R"({"value":"{\"id\":1}"})");
  calls_[0].Complete(R"({"id":3})");
}

TEST_F(HostSessionTest, LateReplyCannotReachReplacementSession) {
  bool old_replied = false;
  ListPasswords(base::BindLambdaForTesting(
      [&](const std::string&) { old_replied = true; }));
  ASSERT_EQ(calls_.size(), 1u);
  const auto old = calls_[0];
  session_.reset();
  session_ = MakeSession();
  base::test::TestFuture<const std::string&> current;
  ListPasswords(current.GetCallback());
  ASSERT_EQ(calls_.size(), 2u);
  old.Complete(R"({"passwords":[]})");
  EXPECT_FALSE(old_replied);
  EXPECT_FALSE(current.IsReady());
  calls_[1].Complete(R"({"passwords":[]})");
  EXPECT_EQ(current.Get(), R"({"value":{"passwords":[]}})");
}

TEST_F(HostSessionTest, FacadeErrorsAndRawResultsKeepExistingEnvelopes) {
  base::test::TestFuture<const std::string&> invalid;
  ListPasswords(invalid.GetCallback());
  calls_.back().Complete("invalid-json");
  ExpectError(invalid.Get(), "invalid_result");
  base::test::TestFuture<const std::string&> failed;
  ListPasswords(failed.GetCallback());
  calls_.back().Complete(R"({"error":"locked"})");
  EXPECT_EQ(failed.Get(), R"({"value":{"error":"locked"}})");
  synchronous_reply_ = R"({"error":"locked"})";
  EXPECT_EQ(Invoke("BayCEF", "engineCall", R"(["nn_history_query", "", "{}"])"),
            R"({"value":"{\"error\":\"locked\"}"})");
  synchronous_reply_ = nullptr;
  dispatch_available_ = false;
  base::test::TestFuture<const std::string&> unavailable;
  ListPasswords(unavailable.GetCallback());
  EXPECT_EQ(unavailable.Get(),
            R"({"value":{"error":"engine call unavailable"}})");
}

TEST_F(HostSessionTest,
       SynchronousReplyMayDestroySessionEvenOnDispatchFailure) {
  synchronous_reply_ = R"({"passwords":[]})";
  dispatch_available_ = false;
  bool replied = false;
  ListPasswords(base::BindLambdaForTesting([&](const std::string& response) {
    EXPECT_EQ(response, R"({"value":{"passwords":[]}})");
    replied = true;
    session_.reset();
  }));
  EXPECT_TRUE(replied);
  EXPECT_FALSE(session_);
  EXPECT_TRUE(WindowRegistry::Get().Sessions().empty());
  // A misbehaving engine cannot call the destroyed/replaced callback twice.
  calls_.back().Complete(R"({"passwords":[]})");
}

TEST_F(HostSessionTest, ExpiredProfileFailsWithoutBorrowingAnotherContext) {
  auto profile = std::make_unique<TestingProfile>();
  auto session =
      std::make_unique<HostSession>(HostContext::ForCoordinator(*profile));
  profile.reset();
  base::test::TestFuture<const std::string&> response;
  session->Invoke("BayShell", "windowIds", "[]", response.GetCallback());
  ExpectError(response.Get(), "profile_unavailable");
}

TEST_F(HostSessionTest, EngineEventsNormalizeProfilesAndRejectMalformedJSON) {
  std::vector<base::Value> received;
  session_->SetEventSink(base::BindLambdaForTesting(
      [&](const char* module, const char* event, base::Value payload) {
        EXPECT_EQ(std::string(module), "BayCEF");
        EXPECT_EQ(std::string(event), "onEngineEvent");
        received.push_back(std::move(payload));
      }));
  const auto path = base::PathService::CheckedGet(chrome::DIR_USER_DATA)
                        .AppendASCII("Default")
                        .AsUTF8Unsafe();
  const auto json = base::WriteJson(base::DictValue().Set("profile", path));
  ASSERT_TRUE(json);
  EngineEvent("history.changed", json->c_str());
  ASSERT_EQ(received.size(), 1u);
  EXPECT_EQ(*received[0].GetDict().FindString("topic"), "history.changed");
  EXPECT_EQ(*received[0].GetDict().FindString("payload"), R"({"profile":""})");
  EngineEvent("history.changed", "invalid-json");
  EngineEvent("history.changed", "[]");
  EXPECT_EQ(received.size(), 1u);
}

TEST_F(HostSessionTest, RegistryUsesOnlyTheRuntimeSelectedCoordinator) {
  auto other = MakeSession();
  int selected_events = 0;
  int other_events = 0;
  int selected_info = 0;
  int other_info = 0;
  session_->SetEventSink(base::BindLambdaForTesting(
      [&](const char*, const char*, base::Value) { ++selected_events; }));
  other->SetEventSink(base::BindLambdaForTesting(
      [&](const char*, const char*, base::Value) { ++other_events; }));
  session_->SetHostInfoChangedCallback(
      base::BindLambdaForTesting([&] { ++selected_info; }));
  other->SetHostInfoChangedCallback(
      base::BindLambdaForTesting([&] { ++other_info; }));
  BroadcastWindowEvent();
  PublishHostInfo();
  EXPECT_EQ(selected_events, 0);
  EXPECT_EQ(other_events, 0);
  EXPECT_EQ(selected_info, 0);
  EXPECT_EQ(other_info, 0);
  auto selected = session_->GetWeakPtr();
  WindowRegistry::Get().SetCoordinatorSessionProvider(
      base::BindLambdaForTesting([selected] { return selected; }));
  BroadcastWindowEvent();
  PublishHostInfo();
  EXPECT_EQ(selected_events, 1);
  EXPECT_EQ(other_events, 0);
  EXPECT_EQ(selected_info, 1);
  EXPECT_EQ(other_info, 0);
  session_.reset();
  BroadcastWindowEvent();
  PublishHostInfo();
  EXPECT_EQ(other_events, 0);
  EXPECT_EQ(other_info, 0);
}

TEST_F(HostSessionTest, WindowRoleCannotBecomeTheRegistryCoordinator) {
  class Window : public MockBrowserWindowInterface {
   public:
    bool IsNormalBrowser() const override { return true; }
  };
  testing::NiceMock<Window> window;
  base::WeakPtrFactory<BrowserWindowInterface> weak_window(&window);
  ON_CALL(window, GetProfile()).WillByDefault(testing::Return(&profile_));
  ON_CALL(window, GetWeakPtr())
      .WillByDefault(testing::Return(weak_window.GetWeakPtr()));
  HostSession session(HostContext::ForWindow(window));
  int delivered = 0;
  session.SetEventSink(base::BindLambdaForTesting(
      [&](const char*, const char*, base::Value) { ++delivered; }));
  WindowRegistry::Get().SetCoordinatorSessionProvider(
      base::BindLambdaForTesting(
          [weak = session.GetWeakPtr()] { return weak; }));
  BroadcastWindowEvent();
  HostSession::EmitToCoordinators("BayCEF", "onEngineEvent", base::Value());
  EXPECT_EQ(delivered, 0);
  weak_window.InvalidateWeakPtrs();
  base::test::TestFuture<const std::string&> response;
  session.Invoke("BayShell", "openWindow", R"(["new", {}])",
                 response.GetCallback());
  ExpectError(response.Get(), "window_required");
  EXPECT_FALSE(session.is_coordinator());
}

TEST_F(HostSessionTest, EventSinkCanDestroyAnotherSessionDuringBroadcast) {
  auto other = MakeSession();
  int delivered = 0;
  auto sink = base::BindLambdaForTesting(
      [&](const char* module, const char* event, base::Value payload) {
        EXPECT_EQ(std::string(module), "BayCEF");
        EXPECT_EQ(std::string(event), "onEngineEvent");
        ++delivered;
        other.reset();
      });
  session_->SetEventSink(sink);
  other->SetEventSink(sink);
  HostSession::EmitToCoordinators("BayCEF", "onEngineEvent", base::Value());
  EXPECT_GE(delivered, 1);
  EXPECT_LE(delivered, 2);
  EXPECT_FALSE(other);
  const int before = delivered;
  session_->SetEventSink({});
  EXPECT_FALSE(session_->can_receive_events());
  HostSession::EmitToCoordinators("BayCEF", "onEngineEvent", base::Value());
  EXPECT_EQ(delivered, before);
}

TEST_F(HostSessionTest, EventAndHostInfoCallbacksMayDestroyTheirSession) {
  session_->SetEventSink(base::BindLambdaForTesting(
      [&](const char*, const char*, base::Value) { session_.reset(); }));
  session_->Emit("BayCEF", "onEngineEvent", base::Value());
  EXPECT_FALSE(session_);
  session_ = MakeSession();
  session_->SetHostInfoChangedCallback(
      base::BindLambdaForTesting([&] { session_.reset(); }));
  session_->PublishHostInfo();
  EXPECT_FALSE(session_);
}

TEST_F(HostSessionTest, PageViewSinkTracksWebUIOwnership) {
  EXPECT_FALSE(HostSession::HasPageViewSink());
  EXPECT_FALSE(session_->ShowsPage(nullptr));
  HostSession::SetPageViewSink(base::BindLambdaForTesting(
      [](content::WebContents*, const char*, base::DictValue) {
        return false;
      }));
  EXPECT_TRUE(HostSession::HasPageViewSink());
  HostSession::SetPageViewSink({});
  EXPECT_FALSE(HostSession::HasPageViewSink());
}

}  // namespace bay
