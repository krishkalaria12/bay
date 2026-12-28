// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/shell_ui_options.h"

#include "build/build_config.h"
#include "testing/gtest/include/gtest/gtest.h"

namespace bay {
TEST(ShellUIOptionsTest, PreservesPromptFieldsAndExactWindow) {
  auto options = base::DictValue()
                     .Set("title", "Rename Space")
                     .Set("message", "Choose a name")
                     .Set("value", "Current name")
                     .Set("placeholder", "Space name")
                     .Set("confirmTitle", "Rename")
                     .Set("windowId", "window-42");
  auto parsed = ParseShellPromptOptions(options);
  ASSERT_TRUE(parsed);
  EXPECT_EQ(parsed->title, u"Rename Space");
  EXPECT_EQ(parsed->message, u"Choose a name");
  EXPECT_EQ(parsed->value, u"Current name");
  EXPECT_EQ(parsed->placeholder, u"Space name");
  EXPECT_EQ(parsed->confirm_title, u"Rename");
  ASSERT_TRUE(parsed->window_id);
  EXPECT_EQ(*parsed->window_id, "window-42");
}
TEST(ShellUIOptionsTest, AllowsOptionalFieldsWithoutInventingWindowIdentity) {
  auto parsed =
      ParseShellPromptOptions(base::DictValue().Set("title", "New Folder"));
  ASSERT_TRUE(parsed);
  EXPECT_TRUE(parsed->value.empty());
  EXPECT_TRUE(parsed->confirm_title.empty());
  EXPECT_FALSE(parsed->window_id);
}
TEST(ShellUIOptionsTest, RejectsMalformedOrOversizedPromptData) {
  EXPECT_FALSE(ParseShellPromptOptions(base::DictValue()));
  EXPECT_FALSE(ParseShellPromptOptions(base::DictValue().Set("title", 42)));
  EXPECT_FALSE(ParseShellPromptOptions(
      base::DictValue().Set("title", "New Folder").Set("value", true)));
  EXPECT_FALSE(ParseShellPromptOptions(
      base::DictValue().Set("title", "New Folder").Set("windowId", "")));
  EXPECT_FALSE(ParseShellPromptOptions(
      base::DictValue().Set("title", "New Folder").Set("windowId", 1)));
  EXPECT_FALSE(ParseShellPromptOptions(
      base::DictValue().Set("title", "New Folder").Set("role", "coordinator")));
  EXPECT_FALSE(ParseShellPromptOptions(
      base::DictValue().Set("title", std::string(4097, 'x'))));
  EXPECT_FALSE(
      ParseShellPromptOptions(base::DictValue()
                                  .Set("title", "New Folder")
                                  .Set("value", std::string(65537, 'x'))));
  EXPECT_FALSE(ParseShellPromptOptions(
      base::DictValue().Set("title", std::string("bad\0title", 9))));
}
TEST(ShellUIOptionsTest, PreservesConfirmFieldsAndExactWindow) {
  auto options = base::DictValue()
                     .Set("title", "Close 12 tabs?")
                     .Set("message", "Pinned tabs stay open")
                     .Set("confirmTitle", "Close Tabs")
                     .Set("cancelTitle", "Keep Them")
                     .Set("destructive", true)
                     .Set("suppression", "Don't ask again")
                     .Set("windowId", "window-7");
  auto parsed = ParseShellConfirmOptions(options);
  ASSERT_TRUE(parsed);
  EXPECT_EQ(parsed->title, u"Close 12 tabs?");
  EXPECT_EQ(parsed->message, u"Pinned tabs stay open");
  EXPECT_EQ(parsed->confirm_title, u"Close Tabs");
  EXPECT_EQ(parsed->cancel_title, u"Keep Them");
  EXPECT_TRUE(parsed->destructive);
  ASSERT_TRUE(parsed->suppression);
  EXPECT_EQ(*parsed->suppression, u"Don't ask again");
  ASSERT_TRUE(parsed->window_id);
  EXPECT_EQ(*parsed->window_id, "window-7");
}
TEST(ShellUIOptionsTest, ConfirmDefaultsToAPlainDialogWithoutSuppression) {
  auto parsed = ParseShellConfirmOptions(
      base::DictValue().Set("title", "Clear history?"));
  ASSERT_TRUE(parsed);
  EXPECT_TRUE(parsed->confirm_title.empty());
  EXPECT_TRUE(parsed->cancel_title.empty());
  EXPECT_FALSE(parsed->destructive);
  EXPECT_FALSE(parsed->suppression);
  EXPECT_FALSE(parsed->window_id);
}
TEST(ShellUIOptionsTest, RejectsMalformedConfirmData) {
  const auto base = [] { return base::DictValue().Set("title", "Quit?"); };
  EXPECT_FALSE(ParseShellConfirmOptions(base::DictValue()));
  EXPECT_FALSE(ParseShellConfirmOptions(base().Set("destructive", "yes")));
  EXPECT_FALSE(ParseShellConfirmOptions(base().Set("suppression", "")));
  EXPECT_FALSE(ParseShellConfirmOptions(base().Set("suppression", true)));
  EXPECT_FALSE(ParseShellConfirmOptions(base().Set("windowId", "")));
  EXPECT_FALSE(ParseShellConfirmOptions(
      base().Set("cancelTitle", std::string(257, 'x'))));
  // Prompt fields don't belong to a confirmation.
  EXPECT_FALSE(ParseShellConfirmOptions(base().Set("value", "text")));
}
TEST(ShellUIOptionsTest, ParsesMenuItemsSeparatorsAndSubmenus) {
  auto items =
      base::ListValue()
          .Append(base::DictValue()
                      .Set("id", "copy")
                      .Set("title", "Copy Link")
                      .Set("shortcut", "Ctrl+Shift+C")
                      .Set("symbol", "link")
                      .Set("key", "c"))
          .Append(base::DictValue().Set("separator", true))
          .Append(base::DictValue()
                      .Set("id", "color")
                      .Set("title", "Color")
                      .Set("children", base::ListValue().Append(
                                           base::DictValue()
                                               .Set("id", "blue")
                                               .Set("title", "Blue")
                                               .Set("swatch", "#4C8DF6")
                                               .Set("checked", true))))
          .Append(base::DictValue()
                      .Set("id", "pin")
                      .Set("title", "Pin")
                      .Set("enabled", false));
  auto parsed = ParseShellMenuArgs(base::ListValue().Append(std::move(items)));
  ASSERT_TRUE(parsed);
  ASSERT_EQ(parsed->size(), 4u);
  const auto& copy = (*parsed)[0];
  EXPECT_EQ(copy.id, "copy");
  EXPECT_EQ(copy.title, u"Copy Link");
  EXPECT_EQ(copy.shortcut, u"Ctrl+Shift+C");
  EXPECT_TRUE(copy.enabled);
  EXPECT_FALSE(copy.checked);
  EXPECT_FALSE(copy.children);
  EXPECT_TRUE((*parsed)[1].separator);
  const auto& color = (*parsed)[2];
  ASSERT_TRUE(color.children);
  ASSERT_EQ(color.children->size(), 1u);
  const auto& blue = color.children->front();
  EXPECT_EQ(blue.swatch, 0xFF4C8DF6u);
  EXPECT_EQ(blue.checked, true);
  EXPECT_FALSE((*parsed)[3].enabled);
}
TEST(ShellUIOptionsTest, RejectsMalformedMenus) {
  const auto menu = [](base::Value item) {
    return ParseShellMenuArgs(
        base::ListValue().Append(base::ListValue().Append(std::move(item))));
  };
  EXPECT_FALSE(ParseShellMenuArgs(base::ListValue()));
  EXPECT_FALSE(ParseShellMenuArgs(base::ListValue().Append("items")));
  EXPECT_FALSE(menu(base::Value("copy")));
  EXPECT_FALSE(menu(base::Value(base::DictValue().Set("title", "No id"))));
  EXPECT_FALSE(menu(base::Value(base::DictValue().Set("id", "no-title"))));
  EXPECT_FALSE(menu(base::Value(
      base::DictValue().Set("id", "a").Set("title", "A").Set("enabled", 1))));
  EXPECT_FALSE(menu(base::Value(
      base::DictValue().Set("id", "a").Set("title", "A").Set("children", 1))));
  // Deeper than 16 submenus.
  base::Value deep(base::DictValue().Set("id", "leaf").Set("title", "Leaf"));
  for (int depth = 0; depth < 17; ++depth)
    deep = base::Value(
        base::DictValue()
            .Set("id", "s")
            .Set("title", "S")
            .Set("children", base::ListValue().Append(std::move(deep))));
  EXPECT_FALSE(menu(std::move(deep)));
  base::ListValue many;
  for (int i = 0; i < 1001; ++i)
    many.Append(base::DictValue().Set("separator", true));
  EXPECT_FALSE(ParseShellMenuArgs(base::ListValue().Append(std::move(many))));
}
TEST(ShellUIOptionsTest, AcceptsRustSubmenusAndStandardActionsWithoutIds) {
  auto items = base::ListValue().Append(
      base::DictValue()
          .Set("title", "Edit")
          .Set("enabled", true)
          .Set("children",
               base::ListValue().Append(
                   base::DictValue()
                       .Set("title", "Copy")
                       .Set("enabled", true)
                       .Set("selector", "copy:")
                       .Set("key", "c")
                       .Set("modifiers", base::ListValue().Append("control"))
                       .Set("hidden", true)
                       .Set("alternate", false))));
  auto parsed = ParseShellMenuArgs(base::ListValue().Append(std::move(items)));
  ASSERT_TRUE(parsed);
  ASSERT_TRUE(parsed->front().children);
  EXPECT_TRUE(parsed->front().id.empty());
  const auto& copy = parsed->front().children->front();
  EXPECT_TRUE(copy.id.empty());
  EXPECT_EQ(copy.selector, "copy:");
  EXPECT_EQ(copy.key, u"c");
  EXPECT_EQ(copy.modifiers, std::vector<std::string>{"control"});
  EXPECT_TRUE(copy.hidden);
}
TEST(ShellUIOptionsTest, PreservesSharedImagesSymbolsAndRoles) {
  auto parsed =
      ParseShellMenuArgs(base::ListValue().Append(base::ListValue().Append(
          base::DictValue()
              .Set("title", "Help")
              .Set("children", base::ListValue())
              .Set("role", "help")
              .Set("symbol", "globe")
              .Set("image", "data:image/png;base64,invalid"))));
  ASSERT_TRUE(parsed);
  EXPECT_EQ(parsed->front().role, "help");
  EXPECT_EQ(parsed->front().symbol, "globe");
  EXPECT_EQ(parsed->front().image, "data:image/png;base64,invalid");
}
TEST(ShellUIOptionsTest, BoundsSharedMenuFieldsAndImageBudget) {
  const auto parse = [](base::DictValue item) {
    return ParseShellMenuArgs(
        base::ListValue().Append(base::ListValue().Append(std::move(item))));
  };
  const auto item = [] {
    return base::DictValue().Set("id", "a").Set("title", "A");
  };
  for (const char* field : {"hidden", "alternate", "separator"})
    EXPECT_FALSE(parse(item().Set(field, "yes"))) << field;
  for (const char* field : {"key", "selector", "symbol", "image", "role"})
    EXPECT_FALSE(parse(item().Set(field, 1))) << field;
  EXPECT_FALSE(parse(item().Set("modifiers", "control")));
  EXPECT_FALSE(parse(item().Set("modifiers", base::ListValue().Append(1))));
  EXPECT_FALSE(parse(
      item().Set("selector", "copy:").Set("children", base::ListValue())));
  EXPECT_FALSE(parse(item().Set("id", std::string("a\0b", 3))));
  EXPECT_FALSE(parse(item().Set("image", std::string(350001, 'x'))));
  base::ListValue large;
  for (int i = 0; i < 24; ++i)
    large.Append(item().Set("image", std::string(350000, 'x')));
  EXPECT_FALSE(ParseShellMenuArgs(base::ListValue().Append(std::move(large))));
  // Unknown WebUI extension fields remain compatible.
  EXPECT_TRUE(parse(item().Set("extensionField", true)));
}
TEST(ShellUIOptionsTest, RejectsCoordinatesBeforeIntegerConversionOverflow) {
  auto items = base::ListValue().Append(
      base::DictValue().Set("id", "a").Set("title", "A"));
  EXPECT_FALSE(ParseShellMenuArgs(
      base::ListValue()
          .Append(items.Clone())
          .Append(base::ListValue().Append(1e100).Append(1))));
  EXPECT_FALSE(ParseShellMenuArgs(
      base::ListValue()
          .Append(items.Clone())
          .Append(base::ListValue().Append(1).Append(-1e100))));
}
TEST(ShellUIOptionsTest, ReadsSwatchesLikeMacOS) {
  EXPECT_EQ(ParseShellSwatch("#8E8E93"), 0xFF8E8E93u);
  EXPECT_EQ(ParseShellSwatch("8e8e93"), 0xFF8E8E93u);
  EXPECT_EQ(ParseShellSwatch("#11223380"), 0x80112233u);
  for (const char* bad : {"", "#", "#FFF", "#12345", "#1234567", "0x1234",
                          "+12345", "#GGGGGG", "#123456789"})
    EXPECT_FALSE(ParseShellSwatch(bad)) << bad;
}
TEST(ShellUIOptionsTest, NormalizesUserResponseLikeMacOS) {
  EXPECT_FALSE(NormalizeShellPromptText(u""));
  EXPECT_FALSE(NormalizeShellPromptText(u" \t\n\r\u2003\u00a0"));
  EXPECT_EQ(NormalizeShellPromptText(u" \u2003Bay \U0001f30a\n"),
            "Bay \xf0\x9f\x8c\x8a");
  EXPECT_EQ(NormalizeShellPromptText(u"  A  B  "), "A  B");
}
TEST(ShellUIOptionsTest, AcceptsMissingFilenameForFileTypeFallback) {
  auto parsed =
      ParseShellFileIconArgs(base::ListValue().Append("file.bin").Append(32));
  ASSERT_TRUE(parsed);
  EXPECT_EQ(parsed->path.AsUTF8Unsafe(), "file.bin");
  EXPECT_EQ(parsed->pixels, 64);
}
TEST(ShellUIOptionsTest, AcceptsAbsoluteFileAndBoundsImageResolution) {
#if BUILDFLAG(IS_WIN)
  const char* path = "C:\\Users\\someone\\Downloads\\file.pdf";
#else
  const char* path = "/tmp/file.pdf";
#endif
  auto parsed =
      ParseShellFileIconArgs(base::ListValue().Append(path).Append(256));
  ASSERT_TRUE(parsed);
  EXPECT_TRUE(parsed->path.IsAbsolute());
  EXPECT_EQ(parsed->pixels, 512);
  EXPECT_EQ(ParseShellFileIconArgs(base::ListValue().Append(path).Append(16.25))
                ->pixels,
            33);
}
TEST(ShellUIOptionsTest, RejectsAmbiguousOrInvalidIconPaths) {
  for (const auto* path : {"", ".", "..", "../file.pdf", "relative/file.pdf"})
    EXPECT_FALSE(
        ParseShellFileIconArgs(base::ListValue().Append(path).Append(32)))
        << path;
  EXPECT_FALSE(ParseShellFileIconArgs(
      base::ListValue().Append(std::string("file\0.pdf", 9)).Append(32)));
  EXPECT_FALSE(ParseShellFileIconArgs(
      base::ListValue().Append(std::string("bad\xff.pdf")).Append(32)));
  EXPECT_FALSE(ParseShellFileIconArgs(
      base::ListValue().Append(std::string(131069, 'x')).Append(32)));
#if BUILDFLAG(IS_WIN)
  EXPECT_FALSE(ParseShellFileIconArgs(
      base::ListValue().Append(std::string(32768, 'x')).Append(32)));
  for (const char* path : {"*.pdf", "file?.pdf"})
    EXPECT_FALSE(ParseShellFileIconArgs(
        base::ListValue().Append(path).Append(32)));
  EXPECT_FALSE(ParseShellFileIconArgs(
      base::ListValue().Append("C:relative.pdf").Append(32)));
  EXPECT_FALSE(ParseShellFileIconArgs(
      base::ListValue().Append("relative\\file.pdf").Append(32)));
#endif
}
TEST(ShellUIOptionsTest, HandlesLiteralFilenamePunctuationPerPlatform) {
#if BUILDFLAG(IS_WIN)
  for (const char* path : {"C:\\Downloads\\report?.pdf",
                           "C:\\Downloads\\report*.pdf"})
    EXPECT_FALSE(ParseShellFileIconArgs(
        base::ListValue().Append(path).Append(32)))
        << path;
#else
  for (const char* path : {"/tmp/report?.pdf", "/tmp/report*.pdf",
                           "/tmp/report:notes\\draft.pdf", "report?.pdf",
                           "report*.pdf", "report:notes\\draft.pdf"}) {
    auto parsed =
        ParseShellFileIconArgs(base::ListValue().Append(path).Append(32));
    ASSERT_TRUE(parsed) << path;
    EXPECT_EQ(parsed->path.AsUTF8Unsafe(), path);
  }
#endif
  EXPECT_FALSE(ParseShellFileIconArgs(
      base::ListValue().Append("/tmp/../report.pdf").Append(32)));
}
TEST(ShellUIOptionsTest, RejectsInvalidIconSizeOrWireShape) {
  EXPECT_FALSE(ParseShellFileIconArgs(base::ListValue()));
  EXPECT_FALSE(ParseShellFileIconArgs(base::ListValue().Append("file.bin")));
  EXPECT_FALSE(ParseShellFileIconArgs(base::ListValue().Append(42).Append(32)));
  EXPECT_FALSE(ParseShellFileIconArgs(
      base::ListValue().Append("file.bin").Append("32")));
  EXPECT_FALSE(ParseShellFileIconArgs(
      base::ListValue().Append("file.bin").Append(32).Append(true)));
  for (double size : {-1.0, 0.0, 0.5, 256.5, 1000000.0})
    EXPECT_FALSE(ParseShellFileIconArgs(
        base::ListValue().Append("file.bin").Append(size)))
        << size;
}
TEST(ShellUIOptionsTest, SaveTextTakesASingleFileNameAndAnyContents) {
  auto parsed = ParseShellSaveTextArgs(
      base::ListValue().Append("Bôost.json").Append("{\"name\":1}\n"));
  ASSERT_TRUE(parsed);
  EXPECT_EQ(parsed->name.AsUTF8Unsafe(), "Bôost.json");
  EXPECT_EQ(parsed->contents, "{\"name\":1}\n");
  EXPECT_TRUE(ParseShellSaveTextArgs(base::ListValue().Append("a").Append("")));
  for (const std::string& name :
       {std::string(""), std::string("."), std::string(".."),
        std::string("a/b.json"), std::string("../b.json"),
        std::string("a\\b.json"), std::string("a\0b.json", 8)})
    EXPECT_FALSE(
        ParseShellSaveTextArgs(base::ListValue().Append(name).Append("text")))
        << name;
  EXPECT_FALSE(ParseShellSaveTextArgs(base::ListValue().Append("a")));
  EXPECT_FALSE(ParseShellSaveTextArgs(base::ListValue().Append("a").Append(1)));
  EXPECT_FALSE(ParseShellSaveTextArgs(base::ListValue().Append(1).Append("a")));
}
TEST(ShellUIOptionsTest, OpenTextTakesPlainExtensions) {
  auto parsed = ParseShellOpenTextArgs(base::ListValue().Append(
      base::ListValue().Append("json").Append("txt")));
  ASSERT_TRUE(parsed);
  ASSERT_EQ(parsed->size(), 2u);
  EXPECT_EQ((*parsed)[0], FILE_PATH_LITERAL("json"));
  EXPECT_EQ((*parsed)[1], FILE_PATH_LITERAL("txt"));
  auto none =
      ParseShellOpenTextArgs(base::ListValue().Append(base::ListValue()));
  ASSERT_TRUE(none);
  EXPECT_TRUE(none->empty());
  for (const char* extension : {"", ".json", "*", "a/b", "a b"})
    EXPECT_FALSE(ParseShellOpenTextArgs(
        base::ListValue().Append(base::ListValue().Append(extension))))
        << extension;
  EXPECT_FALSE(ParseShellOpenTextArgs(base::ListValue()));
  EXPECT_FALSE(ParseShellOpenTextArgs(base::ListValue().Append("json")));
  EXPECT_FALSE(ParseShellOpenTextArgs(
      base::ListValue().Append(base::ListValue().Append(1))));
  base::ListValue too_many;
  for (int i = 0; i < 33; ++i)
    too_many.Append("json");
  EXPECT_FALSE(
      ParseShellOpenTextArgs(base::ListValue().Append(std::move(too_many))));
}
TEST(ShellUIOptionsTest, AMenuMayBePlacedInTheWindow) {
  auto item = base::ListValue().Append(
      base::DictValue().Set("id", "a").Set("title", "A"));
  const auto placed = base::ListValue().Append(item.Clone()).Append(
      base::ListValue().Append(8).Append(10.4));
  EXPECT_TRUE(ParseShellMenuArgs(placed));
  const auto anchor = ParseShellMenuAnchor(placed);
  ASSERT_TRUE(anchor);
  EXPECT_EQ(anchor->x, 8);
  EXPECT_EQ(anchor->y, 10);
  EXPECT_EQ(anchor->interface_scale, 1.0);
  const auto enlarged = placed.Clone().Append(1.25);
  ASSERT_TRUE(ParseShellMenuArgs(enlarged));
  const auto scaled = ParseShellMenuAnchor(enlarged);
  ASSERT_TRUE(scaled);
  EXPECT_EQ(scaled->x, anchor->x);
  EXPECT_EQ(scaled->y, anchor->y);
  EXPECT_EQ(scaled->interface_scale, 1.25);
  EXPECT_FALSE(ParseShellMenuArgs(placed.Clone().Append("large")));
  EXPECT_FALSE(ParseShellMenuArgs(placed.Clone().Append(0.0)));
  EXPECT_FALSE(ParseShellMenuArgs(placed.Clone().Append(1.5)));
  EXPECT_FALSE(ParseShellMenuArgs(enlarged.Clone().Append(1.25)));
  const auto plain = base::ListValue().Append(item.Clone());
  EXPECT_TRUE(ParseShellMenuArgs(plain));
  EXPECT_FALSE(ParseShellMenuAnchor(plain));
  EXPECT_FALSE(ParseShellMenuArgs(
      base::ListValue().Append(item.Clone()).Append("top")));
  EXPECT_FALSE(ParseShellMenuArgs(base::ListValue()
                                      .Append(item.Clone())
                                      .Append(base::ListValue().Append(1))));
  EXPECT_FALSE(ParseShellMenuArgs(
      base::ListValue()
          .Append(item.Clone())
          .Append(base::ListValue().Append("a").Append(2))));
}
}  // namespace bay
