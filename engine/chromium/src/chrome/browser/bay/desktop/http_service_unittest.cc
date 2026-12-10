// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/http_service.h"

#include <algorithm>
#include <memory>
#include <string>
#include <utility>
#include <vector>

#include "base/functional/bind.h"
#include "base/json/json_reader.h"
#include "base/test/task_environment.h"
#include "mojo/core/embedder/embedder.h"
#include "net/base/load_flags.h"
#include "net/base/net_errors.h"
#include "net/http/http_response_headers.h"
#include "net/url_request/redirect_info.h"
#include "services/network/public/cpp/resource_request.h"
#include "services/network/public/cpp/url_loader_completion_status.h"
#include "services/network/public/cpp/weak_wrapper_shared_url_loader_factory.h"
#include "services/network/public/mojom/url_response_head.mojom.h"
#include "services/network/test/test_url_loader_factory.h"
#include "services/network/test/test_utils.h"
#include "testing/gtest/include/gtest/gtest.h"

namespace bay {
namespace {
class HttpServiceTest : public testing::Test {
 public:
  static void SetUpTestSuite() { mojo::core::Init(); }

 protected:
  HttpServiceTest()
      : service_(std::make_unique<HttpService>(factory_.GetSafeWeakWrapper())) {
  }
  void TearDown() override {
    service_.reset();
    Drain();
  }
  void Call(const char* method, const std::string& json) {
    auto args = base::JSONReader::ReadList(json, base::JSON_PARSE_RFC);
    ASSERT_TRUE(args);
    HttpService::Response response = base::BindOnce(
        [](std::vector<base::DictValue>* replies, const std::string& json) {
          auto reply = base::JSONReader::ReadDict(json, base::JSON_PARSE_RFC);
          ASSERT_TRUE(reply);
          replies->push_back(std::move(*reply));
        },
        &replies_);
    EXPECT_TRUE(service_->Dispatch("BayHttp", method, *args, response));
  }
  void Request(const char* id = "1", const char* options = "") {
    Call("request", std::string("[\"") + id +
                        "\",{\"url\":\"https://a.test/x\"" + options + "}]");
  }
  void Drain() { tasks_.RunUntilIdle(); }
  auto Head(const char* text =
                "HTTP/1.1 302 Found\r\nLocation: https://b.test/\r\n\r\n") {
    auto head = network::mojom::URLResponseHead::New();
    head->headers = net::HttpResponseHeaders::TryToCreate(text);
    return head;
  }
  base::test::TaskEnvironment tasks_{
      base::test::TaskEnvironment::TimeSource::MOCK_TIME};
  network::TestURLLoaderFactory factory_{true};
  std::vector<base::DictValue> replies_;
  // Destroy before the factory and before the response collection.
  std::unique_ptr<HttpService> service_;
};

TEST_F(HttpServiceTest,
       TextAndBinaryAnswersPreserveHttpErrorBodiesAndHideCookies) {
  Request("1", ",\"body\":null");
  EXPECT_TRUE(replies_.empty());
  auto head = Head(
      "HTTP/1.1 404 Not Found\r\nX-Test: one\r\nX-Test: "
      "two\r\nSet-Cookie: secret=1\r\n\r\n");
  factory_.SimulateResponseWithoutRemovingFromPendingList(
      factory_.GetPendingRequest(0), std::move(head), "failure",
      network::URLLoaderCompletionStatus(net::OK));
  Drain();
  ASSERT_EQ(replies_.size(), 1u);
  EXPECT_EQ(replies_[0].FindIntByDottedPath("value.status"), 404);
  EXPECT_EQ(*replies_[0].FindStringByDottedPath("value.body"), "failure");
  EXPECT_EQ(*replies_[0].FindStringByDottedPath("value.headers.x-test"),
            "one, two");
  EXPECT_FALSE(replies_[0].FindByDottedPath("value.headers.set-cookie"));
  Request("2", ",\"method\":\"POST\",\"binary\":true,\"bodyBase64\":\"AP+A\"");
  EXPECT_EQ(network::GetUploadData(factory_.GetPendingRequest(1)->request),
            std::string("\0\xff\x80", 3));
  ASSERT_TRUE(factory_.SimulateResponseForPendingRequest(
      "https://a.test/x", std::string("\0\xff\x80", 3)));
  Drain();
  ASSERT_EQ(replies_.size(), 2u);
  EXPECT_EQ(*replies_[1].FindStringByDottedPath("value.bodyBase64"), "AP+A");
  EXPECT_FALSE(replies_[1].FindByDottedPath("value.body"));
}

TEST_F(HttpServiceTest, CancellationAndTeardownDisconnectLoadersAndAnswerOnce) {
  Request();
  ASSERT_TRUE(factory_.IsPending("https://a.test/x"));
  Call("cancel", R"(["1"])");
  EXPECT_TRUE(replies_.empty());
  Drain();
  ASSERT_EQ(replies_.size(),
            2u);  // request completion and cancel acknowledgement
  EXPECT_EQ(*replies_[0].FindStringByDottedPath("error.message"), "cancelled");
  EXPECT_FALSE(factory_.IsPending("https://a.test/x"));
  factory_.SimulateResponseWithoutRemovingFromPendingList(
      factory_.GetPendingRequest(0), "late");
  Drain();
  EXPECT_EQ(replies_.size(), 2u);
  Request("2");
  service_.reset();
  EXPECT_EQ(replies_.size(), 2u);
  Drain();
  ASSERT_EQ(replies_.size(), 3u);
  EXPECT_EQ(*replies_[2].FindStringByDottedPath("error.message"),
            "host stopped");
  EXPECT_FALSE(factory_.IsPending("https://a.test/x"));
  factory_.SimulateResponseWithoutRemovingFromPendingList(
      factory_.GetPendingRequest(1), "late");
  Drain();
  EXPECT_EQ(replies_.size(), 3u);
}

TEST_F(HttpServiceTest, CompletedAndCancelledIdsCannotTargetLaterRequests) {
  Request("1");
  ASSERT_TRUE(
      factory_.SimulateResponseForPendingRequest("https://a.test/x", "first"));
  Drain();
  Call("cancel", R"(["1"])");
  Request("1");
  Request("2");
  Call("cancel", R"(["1"])");
  Drain();
  ASSERT_EQ(replies_.size(), 4u);
  EXPECT_EQ(*replies_[0].FindStringByDottedPath("value.body"), "first");
  EXPECT_EQ(*replies_[2].FindStringByDottedPath("error.code"), "invalid_args");
  ASSERT_TRUE(
      factory_.SimulateResponseForPendingRequest("https://a.test/x", "second"));
  Drain();
  ASSERT_EQ(replies_.size(), 5u);
  EXPECT_EQ(*replies_[4].FindStringByDottedPath("value.body"), "second");
}

TEST_F(HttpServiceTest, InvalidIdsAndSpecsStartNoNetworkWork) {
  for (const char* args :
       {R"([0,{}])", R"(["0",{}])", R"(["01",{}])", R"(["-1",{}])",
        R"(["18446744073709551616",{}])", R"(["1",null])",
        R"(["2",{"url":"file:///private"}])",
        R"(["3",{"url":"https://user:pass@a.test"}])",
        R"(["4",{"url":"https://a.test","method":"GET\r\nx: y"}])",
        R"(["5",{"url":"https://a.test","headers":[["x"]]}])",
        R"(["6",{"url":"https://a.test","headers":[["x","a\r\ny: b"]]}])",
        R"(["7",{"url":"https://a.test","binary":"true"}])",
        R"(["8",{"url":"https://a.test","bodyBase64":"!"}])",
        R"(["9",{"url":"https://a.test","body":"x","bodyBase64":"eA=="}])",
        R"(["10",{"url":"https://a.test","maxResponseBytes":5242881}])",
        R"(["11",{"url":"https://a.test","method":"GET","body":"x"}])"}) {
    Call("request", args);
  }
  Call("cancel", R"(["+1"])");
  Drain();
  EXPECT_EQ(factory_.total_requests(), 0u);
  for (const auto& reply : replies_)
    EXPECT_EQ(*reply.FindStringByDottedPath("error.code"), "invalid_args");
}

TEST_F(HttpServiceTest,
       AnonymousRequestsOmitCredentialsCacheAndReservedHeaders) {
  Request(
      "1",
      R"(,"anonymous":true,"headers":[["Authorization","secret"],["Cookie","secret=1"],["Host","evil.test"],["Sec-Test","bad"],["X-Test","safe"],["Content-Type","application/json"]])");
  auto* pending = factory_.GetPendingRequest(0);
  ASSERT_TRUE(pending);
  const auto& request = pending->request;
  EXPECT_EQ(request.credentials_mode, network::mojom::CredentialsMode::kOmit);
  EXPECT_TRUE(request.load_flags & net::LOAD_DISABLE_CACHE);
  ASSERT_TRUE(request.trusted_params);
  EXPECT_TRUE(request.trusted_params->isolation_info.network_anonymization_key()
                  .IsTransient());
  EXPECT_FALSE(request.headers.GetHeader("Authorization"));
  EXPECT_FALSE(request.headers.GetHeader("Cookie"));
  EXPECT_FALSE(request.headers.GetHeader("Host"));
  EXPECT_FALSE(request.headers.GetHeader("Sec-Test"));
  EXPECT_EQ(request.headers.GetHeader("X-Test"), "safe");
  EXPECT_EQ(request.headers.GetHeader("Content-Type"), "application/json");
}

TEST_F(HttpServiceTest,
       CrossOriginRedirectRemovesAuthorizationAndUnsafeRedirectFails) {
  Request("1", R"(,"headers":[["Authorization","Bearer explicit"]])");
  auto* pending = factory_.GetPendingRequest(0);
  ASSERT_TRUE(pending);
  EXPECT_EQ(pending->request.headers.GetHeader("Authorization"),
            "Bearer explicit");
  net::RedirectInfo redirect;
  redirect.new_url = GURL("https://b.test/");
  redirect.status_code = 302;
  redirect.new_method = "GET";
  pending->client->OnReceiveRedirect(redirect, Head());
  Drain();
  ASSERT_EQ(pending->test_url_loader->follow_redirect_params().size(), 1u);
  const auto& removed = pending->test_url_loader->follow_redirect_params()[0]
                            .headers_update_params.removed_headers;
  EXPECT_NE(std::ranges::find(removed, "Authorization"), removed.end());
  redirect.new_url = GURL("file:///private");
  pending->client->OnReceiveRedirect(redirect, Head());
  Drain();
  ASSERT_EQ(replies_.size(), 1u);
  EXPECT_EQ(*replies_[0].FindStringByDottedPath("error.code"), "redirect");
}

TEST_F(HttpServiceTest,
       RedirectOptOutReturnsTheOriginalStatusWithoutFollowing) {
  Request("1", ",\"redirects\":false");
  auto* pending = factory_.GetPendingRequest(0);
  ASSERT_TRUE(pending);
  net::RedirectInfo redirect;
  redirect.new_url = GURL("https://b.test/");
  redirect.status_code = 302;
  redirect.new_method = "GET";
  pending->client->OnReceiveRedirect(redirect, Head());
  Drain();
  ASSERT_EQ(replies_.size(), 1u);
  EXPECT_EQ(replies_[0].FindIntByDottedPath("value.status"), 302);
  EXPECT_EQ(*replies_[0].FindStringByDottedPath("value.url"),
            "https://a.test/x");
  EXPECT_TRUE(pending->test_url_loader->follow_redirect_params().empty());
}

TEST_F(HttpServiceTest, SizeAndTimeoutFailuresAreExplicitAndQueued) {
  Request("1", ",\"maxResponseBytes\":2");
  ASSERT_TRUE(
      factory_.SimulateResponseForPendingRequest("https://a.test/x", "large"));
  Drain();
  ASSERT_EQ(replies_.size(), 1u);
  EXPECT_EQ(*replies_[0].FindStringByDottedPath("error.message"),
            "answer too large");
  Request("2");
  tasks_.FastForwardBy(base::Seconds(31));
  ASSERT_EQ(replies_.size(), 2u);
  EXPECT_EQ(*replies_[1].FindStringByDottedPath("error.message"),
            "request timed out");
}

TEST(HttpFetchPolicyTest, PluginContentTypeAndHeaderFilteringRemainUnchanged) {
  HttpFetchOptions options;
  options.url = GURL("https://a.test");
  options.keep_content_type_without_body = false;
  options.headers = {{"Content-Type", "application/json"},
                     {"Cookie", "secret"},
                     {"Host", "bad"},
                     {"Authorization", "explicit"}};
  auto request = CookieLessHttpRequest(options);
  EXPECT_FALSE(request->headers.GetHeader("Content-Type"));
  EXPECT_FALSE(request->headers.GetHeader("Cookie"));
  EXPECT_FALSE(request->headers.GetHeader("Host"));
  EXPECT_EQ(request->headers.GetHeader("Authorization"), "explicit");
  EXPECT_EQ(request->credentials_mode, network::mojom::CredentialsMode::kOmit);
  EXPECT_TRUE(request->load_flags & net::LOAD_DISABLE_CACHE);
}
}  // namespace
}  // namespace bay
