// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/shell_clipboard.h"

#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "base/base64.h"
#include "base/containers/span.h"
#include "base/files/file_path.h"
#include "base/functional/bind.h"
#include "base/json/json_reader.h"
#include "base/strings/utf_string_conversions.h"
#include "base/test/bind.h"
#include "base/test/task_environment.h"
#include "base/test/test_future.h"
#include "build/build_config.h"
#include "testing/gtest/include/gtest/gtest.h"
#include "third_party/skia/include/core/SkBitmap.h"
#include "third_party/skia/include/core/SkColor.h"
#include "ui/base/clipboard/clipboard.h"
#include "ui/base/clipboard/clipboard_format_type.h"
#include "ui/base/clipboard/clipboard_url_info.h"
#include "ui/base/clipboard/file_info.h"
#include "ui/base/clipboard/scoped_clipboard_writer.h"
#include "ui/base/clipboard/test/test_clipboard.h"
#include "ui/gfx/codec/jpeg_codec.h"
#include "ui/gfx/codec/png_codec.h"

namespace bay {
namespace {

constexpr auto kBuffer = ui::ClipboardBuffer::kCopyPaste;

class ShellClipboardTest : public testing::Test {
 protected:
  void SetUp() override { ui::TestClipboard::CreateForCurrentThread(); }
  void TearDown() override {
    ui::Clipboard::DestroyClipboardForCurrentThread();
  }

  std::string Invoke(const std::string& method, base::ListValue args) {
    base::test::TestFuture<const std::string&> result;
    auto callback = result.GetCallback();
    EXPECT_TRUE(ShellClipboard::Dispatch("BayShell", method, args, callback));
    EXPECT_TRUE(result.IsReady());
    EXPECT_FALSE(callback);
    return result.Get();
  }
  std::string Copy(const std::string& method, const std::string& text) {
    return Invoke(method, base::ListValue().Append(text));
  }
  // Text a refused or failed write must leave in place.
  void Keep() {
    ui::ScopedClipboardWriter(kBuffer).WriteText(u"keep");
  }
  static std::string Png(SkColor color) {
    SkBitmap image;
    image.allocN32Pixels(2, 1);
    image.eraseColor(color);
    auto png = gfx::PNGCodec::EncodeBGRASkBitmap(image, false);
    EXPECT_TRUE(png);
    return png ? base::Base64Encode(*png) : std::string();
  }
  std::u16string ReadText() {
    base::test::TestFuture<std::u16string> result;
    ui::Clipboard::GetForCurrentThread()->ReadText(kBuffer, std::nullopt,
                                                   result.GetCallback());
    return result.Get();
  }
  SkBitmap ReadImage() {
    base::test::TestFuture<const std::vector<uint8_t>&> result;
    ui::Clipboard::GetForCurrentThread()->ReadPng(kBuffer, std::nullopt,
                                                  result.GetCallback());
    return gfx::PNGCodec::Decode(result.Get());
  }
  void ExpectInvalid(const std::string& response) {
    auto parsed = base::JSONReader::ReadDict(response, base::JSON_PARSE_RFC);
    ASSERT_TRUE(parsed);
    const auto* code = parsed->FindStringByDottedPath("error.code");
    ASSERT_TRUE(code);
    EXPECT_EQ(*code, "invalid_args");
    EXPECT_EQ(ReadText(), u"keep");
  }

  base::test::TaskEnvironment tasks_{
      base::test::TaskEnvironment::MainThreadType::UI};
};

TEST_F(ShellClipboardTest,
       UnhandledDispatchLeavesResponseAndClipboardUntouched) {
  Keep();
  base::test::TestFuture<const std::string&> result;
  auto callback = result.GetCallback();
  EXPECT_FALSE(
      ShellClipboard::Dispatch("BaySystem", "copyImage", {}, callback));
  EXPECT_FALSE(ShellClipboard::Dispatch("BayShell", "copyText", {}, callback));
  EXPECT_FALSE(ShellClipboard::Dispatch("BayShell", "showMenu", {}, callback));
  EXPECT_FALSE(result.IsReady());
  EXPECT_TRUE(callback);
  EXPECT_EQ(ReadText(), u"keep");
}

TEST_F(ShellClipboardTest, WritesAndReadsText) {
  const std::string text = "https://example.test/\u00fc?q=\U0001f642";
  EXPECT_EQ(Copy("writeText", text), R"({"value":true})");
  EXPECT_EQ(ReadText(), base::UTF8ToUTF16(text));

  base::test::TestFuture<const std::string&> read;
  auto callback = read.GetCallback();
  EXPECT_TRUE(ShellClipboard::Dispatch("BayShell", "readText", {}, callback));
  const auto answer =
      base::JSONReader::ReadDict(read.Get(), base::JSON_PARSE_RFC);
  ASSERT_TRUE(answer);
  ASSERT_TRUE(answer->FindString("value"));
  EXPECT_EQ(*answer->FindString("value"), text);
}

TEST_F(ShellClipboardTest, RejectsNonStringTextWithoutWriting) {
  Keep();
  ExpectInvalid(Invoke("writeText", {}));
  ExpectInvalid(Invoke("writeText", base::ListValue().Append(7)));
}

TEST_F(ShellClipboardTest, RejectsMissingAndNonStringArgumentsWithoutWriting) {
  Keep();
  ExpectInvalid(Invoke("copyImage", {}));
  for (const char* json : {"[null]", "[1]", "[true]", "[{}]", "[[]]"}) {
    auto args = base::JSONReader::ReadList(json, base::JSON_PARSE_RFC);
    ASSERT_TRUE(args);
    ExpectInvalid(Invoke("copyImage", std::move(*args)));
  }
}

TEST_F(ShellClipboardTest, RejectsMalformedBase64AndDataUrlsWithoutWriting) {
  Keep();
  for (const char* text : {"%%%", "a", "data:image/png;base64,AAAA"})
    ExpectInvalid(Copy("copyImage", text));
}

TEST_F(ShellClipboardTest, ReturnsFalseForEmptyUnsupportedOrCorruptImageBytes) {
  Keep();
  for (const std::string& bytes :
       {std::string(), std::string("not an image"), std::string("GIF89a"),
        std::string("\x89PNG\r\n\x1a\n"), std::string("\xff\xd8\xff")}) {
    EXPECT_EQ(Copy("copyImage", base::Base64Encode(bytes)),
              R"({"value":false})");
    EXPECT_EQ(ReadText(), u"keep");
  }
}

TEST_F(ShellClipboardTest, RejectsPngDimensionsBeyondTheCodecLimits) {
  Keep();
  // Complete PNG containers with valid checksums and tiny pixel streams.
  // The codec must reject the dimensions before allocating a pixel buffer.
  // First: width 1,000,001. Second: 32,768 * 16,384 * 4 >= INT_MAX bytes.
  for (const char* encoded : {
           "iVBORw0KGgoAAAANSUhEUgAPQkEAAAABCAYAAAB9H/"
           "x2AAAAC0lEQVR4nGNgAAIAAAUAAXpeqz8AAAAASUVORK5CYII=",
           "iVBORw0KGgoAAAANSUhEUgAAgAAAAEAACAYAAAAIYTz0AAAAC0lEQVR4nGNgAAIAAAU"
           "AAXpeqz8AAAAASUVORK5CYII=",
       }) {
    EXPECT_EQ(Copy("copyImage", encoded), R"({"value":false})");
    EXPECT_EQ(ReadText(), u"keep");
  }
}

TEST_F(ShellClipboardTest, WritesPngPixelsWithTransparency) {
  SkBitmap image;
  image.allocN32Pixels(2, 1);
  image.eraseColor(SkColorSetARGB(128, 0, 255, 0));
  auto png = gfx::PNGCodec::EncodeBGRASkBitmap(image, false);
  ASSERT_TRUE(png);
  EXPECT_EQ(Copy("copyImage", base::Base64Encode(*png)), R"({"value":true})");
  const auto copied = ReadImage();
  ASSERT_FALSE(copied.isNull());
  EXPECT_EQ(copied.width(), 2);
  EXPECT_EQ(copied.height(), 1);
  EXPECT_EQ(copied.getColor(0, 0), image.getColor(0, 0));
}

TEST_F(ShellClipboardTest, WritesJpegPixelsThroughTheFallbackDecoder) {
  SkBitmap image;
  image.allocN32Pixels(2, 2);
  image.eraseColor(SK_ColorRED);
  auto jpeg = gfx::JPEGCodec::Encode(image, 100);
  ASSERT_TRUE(jpeg);
  const auto expected = gfx::JPEGCodec::Decode(*jpeg);
  ASSERT_FALSE(expected.isNull());
  EXPECT_EQ(Copy("copyImage", base::Base64Encode(*jpeg)), R"({"value":true})");
  const auto copied = ReadImage();
  ASSERT_FALSE(copied.isNull());
  EXPECT_EQ(copied.width(), expected.width());
  EXPECT_EQ(copied.height(), expected.height());
  EXPECT_EQ(copied.getColor(0, 0), expected.getColor(0, 0));
}

TEST_F(ShellClipboardTest, WritesQuotePixelsAndSourceLinkInOneClipboardItem) {
  SkBitmap image;
  image.allocN32Pixels(2, 1);
  image.eraseColor(SK_ColorBLUE);
  const auto png = gfx::PNGCodec::EncodeBGRASkBitmap(image, false);
  ASSERT_TRUE(png);
  const std::string url = "https://example.test/page#:~:text=quoted%20words";
  EXPECT_EQ(Invoke("copyImage", base::ListValue()
                                   .Append(base::Base64Encode(*png))
                                   .Append(url)),
            R"({"value":true})");
  EXPECT_EQ(ReadText(), base::UTF8ToUTF16(url));
  base::test::TestFuture<ui::ClipboardUrlInfo> source;
  ui::Clipboard::GetForCurrentThread()->ReadURL(std::nullopt,
                                               source.GetCallback());
  EXPECT_EQ(source.Get().url.spec(), url);
  const auto copied = ReadImage();
  ASSERT_FALSE(copied.isNull());
  EXPECT_EQ(copied.getColor(0, 0), SK_ColorBLUE);
}

TEST_F(ShellClipboardTest, RejectsNonWebQuoteSourcesWithoutReplacingClipboard) {
  Keep();
  for (const char* url : {"", "file:///tmp/image.png", "javascript:alert(1)",
                         "https://", "not a url"}) {
    ExpectInvalid(Invoke("copyImage", base::ListValue().Append("").Append(url)));
  }
  ExpectInvalid(Invoke("copyImage", base::ListValue().Append("").Append(7)));
}

TEST_F(ShellClipboardTest, CommitsBeforeTheResponseAndAllowsAReentrantWrite) {
  int calls = 0;
  ShellClipboard::Response callback =
      base::BindLambdaForTesting([this, &calls](const std::string& response) {
        ++calls;
        EXPECT_EQ(response, R"({"value":true})");
        EXPECT_EQ(ReadImage().getColor(0, 0), SK_ColorRED);
        EXPECT_EQ(Copy("copyImage", Png(SK_ColorGREEN)), R"({"value":true})");
      });
  EXPECT_TRUE(ShellClipboard::Dispatch(
      "BayShell", "copyImage", base::ListValue().Append(Png(SK_ColorRED)),
      callback));
  EXPECT_EQ(ReadImage().getColor(0, 0), SK_ColorGREEN);
  tasks_.RunUntilIdle();
  EXPECT_EQ(calls, 1);
}

TEST_F(ShellClipboardTest, WritesAFileThatFileManagersCanPaste) {
#if BUILDFLAG(IS_WIN)
  const base::FilePath path(FILE_PATH_LITERAL("C:\\Downloads\\Q3 Report.pdf"));
#else
  const base::FilePath path(FILE_PATH_LITERAL("/Downloads/Q3 Report.pdf"));
#endif
  ShellClipboard::WriteFilePath(path);
  base::test::TestFuture<std::vector<ui::FileInfo>> files;
  ui::Clipboard::GetForCurrentThread()->ReadFilenames(kBuffer, std::nullopt,
                                                      files.GetCallback());
  ASSERT_EQ(files.Get().size(), 1u);
  EXPECT_EQ(files.Get()[0].path, path);
#if BUILDFLAG(IS_LINUX)
  base::test::TestFuture<std::string> copied;
  ui::Clipboard::GetForCurrentThread()->ReadData(
      ui::ClipboardFormatType::CustomPlatformType(
          "x-special/gnome-copied-files"),
      std::nullopt, copied.GetCallback());
  EXPECT_EQ(copied.Get(), "copy\nfile:///Downloads/Q3%20Report.pdf");
#endif
}

}  // namespace
}  // namespace bay
