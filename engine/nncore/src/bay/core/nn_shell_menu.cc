// Copyright 2026 Bay. Apache-2.0.
#include "bay/core/nn_shell_menu.h"

#include <algorithm>
#include <set>
#include <string_view>
#include <utility>

#include "base/base64.h"
#include "base/containers/fixed_flat_map.h"
#include "base/containers/span.h"
#include "base/functional/bind.h"
#include "base/json/json_writer.h"
#include "base/memory/raw_ptr.h"
#include "base/strings/string_number_conversions.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/sequenced_task_runner.h"
#include "build/build_config.h"
#include "cc/paint/paint_flags.h"
#include "chrome/app/vector_icons/vector_icons.h"
#include "chrome/common/chrome_version.h"
#include "components/vector_icons/vector_icons.h"
#include "skia/ext/image_operations.h"
#include "third_party/skia/include/core/SkBitmap.h"
#include "ui/base/models/image_model.h"
#include "ui/base/models/menu_model_delegate.h"
#include "ui/base/models/menu_separator_types.h"
#include "ui/events/event_constants.h"
#include "ui/events/keycodes/keyboard_codes.h"
#include "ui/gfx/canvas.h"
#include "ui/gfx/codec/png_codec.h"
#include "ui/gfx/image/canvas_image_source.h"
#include "ui/gfx/image/image_skia.h"
#include "ui/gfx/paint_vector_icon.h"

namespace nncore {
namespace {
class SwatchImage final : public gfx::CanvasImageSource {
 public:
  explicit SwatchImage(SkColor color)
      : CanvasImageSource(gfx::Size(12, 12)), color_(color) {}
  void Draw(gfx::Canvas* canvas) override {
    cc::PaintFlags flags;
    flags.setAntiAlias(true);
    flags.setColor(color_);
    canvas->DrawCircle(gfx::PointF(6, 6), 5.5f, flags);
    flags.setStyle(cc::PaintFlags::kStroke_Style);
    flags.setStrokeWidth(1);
    flags.setColor(SkColorSetA(SK_ColorBLACK, 0x26));
    canvas->DrawCircle(gfx::PointF(6, 6), 5.5f, flags);
  }

 private:
  const SkColor color_;
};

const gfx::VectorIcon* Symbol(std::string_view name) {
  // SF names used by shared menus, rendered using Chromium's bundled vectors.
  // An unmapped name is reported by Describe, never a fictitious image.
  static constexpr auto kIcons =
      base::MakeFixedFlatMap<std::string_view, const gfx::VectorIcon*>({
          {"arrow.clockwise", &vector_icons::kRefreshIcon},
          {"arrow.counterclockwise", &vector_icons::kRefreshIcon},
#if CHROME_VERSION_MAJOR >= 159
          {"arrow.down", &vector_icons::kArrowDownwardIcon},
#else
          {"arrow.down", &::kArrowDownwardIcon},
#endif
          {"arrow.down.doc", &vector_icons::kDownloadIcon},
          {"arrow.left.arrow.right", &vector_icons::kSyncIcon},
          {"arrow.triangle.2.circlepath", &vector_icons::kRefreshIcon},
          {"arrow.triangle.pull", &::kConversionPathIcon},
          {"arrow.up", &::kArrowUpwardIcon},
          {"arrow.up.left.and.arrow.down.right", &::kOpenInFullIcon},
          {"arrow.uturn.backward", &vector_icons::kUndoIcon},
          {"book", &::kMenuBookIcon},
          {"bookmark", &::kStarIcon},
          {"character.cursor.ibeam", &vector_icons::kTextSelectEndIcon},
          {"clock", &vector_icons::kHistoryIcon},
          {"clock.arrow.circlepath", &vector_icons::kHistoryIcon},
          {"dice", &::kAutorenewIcon},
          {"doc.on.doc", &vector_icons::kContentCopyIcon},
          {"doc.plaintext", &vector_icons::kDescriptionIcon},
          {"doc.text", &vector_icons::kDescriptionIcon},
          {"dot.radiowaves.left.and.right", &vector_icons::kSensorsIcon},
          {"ellipsis.circle", &::kMoreVertIcon},
          {"face.smiling", &::kImageIcon},
          {"folder", &vector_icons::kFolderOpenIcon},
          {"folder.badge.minus", &::kUngroupIcon},
          {"folder.badge.plus", &vector_icons::kFolderFlippableIcon},
          {"gearshape", &vector_icons::kSettingsIcon},
          {"globe", &vector_icons::kGlobeIcon},
          {"info.circle", &vector_icons::kInfoIcon},
          {"link", &vector_icons::kLinkIcon},
          {"m.square", &vector_icons::kDescriptionIcon},
          {"macwindow", &::kWebAssetIcon},
          {"macwindow.badge.plus", &::kNewWindowIcon},
          {"macwindow.on.rectangle", &::kNewWindowIcon},
          {"magnifyingglass", &vector_icons::kSearchIcon},
          {"moon", &::kPauseCircleIcon},
          {"moon.zzz", &::kPauseCircleIcon},
          {"paintbrush.pointed", &::kBrushFilledIcon},
          {"paintpalette", &::kBrushFilledIcon},
          {"pencil", &vector_icons::kEditIcon},
          {"person.2", &::kGroupCustomIcon},
          {"person.crop.circle.badge.plus", &::kPersonAddIcon},
          {"pin", &::kKeepIcon},
          {"pin.slash", &::kKeepOffIcon},
          {"plus", &vector_icons::kAdd2Icon},
          {"plus.rectangle.on.rectangle", &::kLibraryAddIcon},
          {"plus.square.on.square", &::kLibraryAddIcon},
          {"questionmark.circle", &vector_icons::kHelpIcon},
          {"rectangle.split.2x1", &::kSplitSceneIcon},
          {"rectangle.split.2x1.slash", &::kWebAssetIcon},
          {"rectangle.stack", &::kMoveGroupIcon},
          {"slider.horizontal.3", &vector_icons::kTuneIcon},
          {"speaker.slash", &vector_icons::kVolumeOffIcon},
          {"speaker.wave.2", &vector_icons::kVolumeUpIcon},
          {"square.and.arrow.down", &vector_icons::kDownloadIcon},
          {"square.and.arrow.up", &vector_icons::kSendIcon},
          {"square.grid.2x2", &::kGridViewIcon},
          {"square.stack", &::kGridViewIcon},
          {"square.stack.3d.up", &::kTabMoveIcon},
          {"stop.circle", &vector_icons::kStopCircleIcon},
          {"sun.max", &vector_icons::kLightbulbIcon},
          {"sunrise", &::kPlayCircleIcon},
          {"text.badge.checkmark", &vector_icons::kMarkEmailReadIcon},
          {"translate", &vector_icons::kGTranslateIcon},
          {"trash", &::kDeleteIcon},
          {"tv.and.mediabox", &::kTvIcon},
          {"wand.and.stars", &vector_icons::kButtonMagicIcon},
          {"xmark", &vector_icons::kCloseIcon},
          {"xmark.circle", &vector_icons::kCloseIcon},
          {"xmark.square", &::kTabCloseIcon},
      });
  const auto found = kIcons.find(name);
  return found == kIcons.end() ? nullptr : found->second;
}

bool BoundedPng(std::string_view png) {
  if (png.size() < 33 || png.size() > 262500 ||
      png.substr(0, 8) != "\x89PNG\r\n\x1a\n" ||
      png.substr(8, 8) != std::string_view("\0\0\0\rIHDR", 8))
    return false;
  const auto integer = [png](size_t at) {
    uint32_t n = 0;
    for (size_t i = at; i < at + 4; ++i)
      n = (n << 8) | static_cast<unsigned char>(png[i]);
    return n;
  };
  const uint32_t width = integer(16), height = integer(20);
  if (!width || !height || width > 512 || height > 512)
    return false;
  // Reject compressed metadata: a tiny iCCP/zTXt chunk could otherwise ask
  // the codec for an allocation unrelated to these bounded pixel dimensions.
  bool idat = false;
  for (size_t at = 8; at + 12 <= png.size();) {
    const uint32_t length = integer(at);
    if (length > png.size() - at - 12)
      return false;
    const auto type = png.substr(at + 4, 4);
    if (type != "IHDR" && type != "PLTE" && type != "tRNS" && type != "IDAT" &&
        type != "IEND" && type != "gAMA" && type != "sRGB" && type != "cHRM")
      return false;
    if (type == "IDAT")
      idat = true;
    at += 12 + length;
    if (type == "IEND")
      return idat && length == 0 && at == png.size();
  }
  return false;
}

ui::ImageModel Image(const ShellMenuItem& item, std::string& issue) {
  if (!item.image.empty()) {
    constexpr std::string_view prefix = "data:image/png;base64,";
    std::string png;
    // Check the PNG signature and IHDR before asking the codec to allocate.
    // 512x512 RGBA bounds the decoded allocation to 1 MiB per input image.
    if (item.image.size() <= 350000 && item.image.starts_with(prefix) &&
        base::Base64Decode(std::string_view(item.image).substr(prefix.size()),
                           &png) &&
        BoundedPng(png)) {
      SkBitmap bitmap = gfx::PNGCodec::Decode(base::as_byte_span(png));
      if (!bitmap.drawsNothing()) {
        bitmap = skia::ImageOperations::Resize(
            bitmap, skia::ImageOperations::RESIZE_BEST, 16, 16);
        return ui::ImageModel::FromImageSkia(
            gfx::ImageSkia::CreateFrom1xBitmap(bitmap));
      }
    }
    issue = "unsupported_or_invalid_image";
  }
  if (!item.symbol.empty()) {
    if (const auto* icon = Symbol(item.symbol))
      return ui::ImageModel::FromVectorIcon(*icon, ui::kColorMenuIcon, 16);
    issue = "unsupported_symbol";
  }
  if (item.swatch)
    return ui::ImageModel::FromImageSkia(
        gfx::CanvasImageSource::MakeImageSkia<SwatchImage>(*item.swatch));
  return ui::ImageModel();
}

std::string_view CanonicalModifier(std::string_view name) {
  if (name == "ctrl")
    return "control";
  if (name == "alt")
    return "option";
  if (name == "meta")
    return "command";
  return name;
}

// The flag for one canonical modifier name, or -1 if this platform lacks it.
int Modifier(std::string_view name) {
  if (name == "control")
    return ui::EF_CONTROL_DOWN;
  if (name == "shift")
    return ui::EF_SHIFT_DOWN;
  if (name == "option")
    return ui::EF_ALT_DOWN;
#if BUILDFLAG(IS_MAC)
  if (name == "command")
    return ui::EF_COMMAND_DOWN;
#endif
  return -1;
}

int Modifiers(const std::vector<std::string>& names) {
  int flags = 0;
  for (const auto& name : names) {
    const int flag = Modifier(CanonicalModifier(name));
    if (flag < 0)
      return -1;
    flags |= flag;
  }
  return flags;
}

// AppKit shows an alternate while the modifiers it adds to its primary are
// held. Those added modifiers, by name, are the reveal mask, so a primary's
// shortcut modifier needn't be held or supported here: Force Refresh
// (control+shift R) over Refresh (control R) reveals with Shift alone. Only Alt
// and Shift can reveal: Control is the Windows/Linux shortcut modifier. An
// alternate that drops one of its primary's modifiers can't be revealed by
// holding keys. Returns 0 with `issue` set when the alternate never shows.
int RevealModifiers(const std::vector<std::string>& primary,
                    const std::vector<std::string>& alternate,
                    std::string& issue) {
  std::set<std::string_view> base, own;
  for (const auto& name : primary)
    base.insert(CanonicalModifier(name));
  for (const auto& name : alternate)
    own.insert(CanonicalModifier(name));
  if (!std::ranges::includes(own, base)) {
    issue = "drops_primary_modifier";
    return 0;
  }
  int mask = 0;
  for (const auto name : own) {
    if (base.contains(name))
      continue;
    const int flag = Modifier(name);
    if (flag < 0) {
      issue = "unsupported_modifier";
      return 0;
    }
    mask |= flag;
  }
  if (mask & ~(ui::EF_ALT_DOWN | ui::EF_SHIFT_DOWN)) {
    issue = "unsupported_reveal_modifier";
    return 0;
  }
  if (!mask)
    issue = "no_reveal_modifier";
  return mask;
}

ui::KeyboardCode Key(std::u16string_view key, int& flags) {
  if (key.size() != 1)
    return ui::VKEY_UNKNOWN;
  char16_t ch = key[0];
  if (ch >= u'a' && ch <= u'z')
    return static_cast<ui::KeyboardCode>(ui::VKEY_A + ch - u'a');
  // As in AppKit, an uppercase key equivalent includes Shift.
  if (ch >= u'A' && ch <= u'Z') {
    flags |= ui::EF_SHIFT_DOWN;
    return static_cast<ui::KeyboardCode>(ui::VKEY_A + ch - u'A');
  }
  if (ch >= u'0' && ch <= u'9')
    return static_cast<ui::KeyboardCode>(ui::VKEY_0 + ch - u'0');
  // AppKit's function-key Unicode range, used by the shared descriptors.
  if (ch >= 0xF704 && ch <= 0xF71B)
    return static_cast<ui::KeyboardCode>(ui::VKEY_F1 + ch - 0xF704);
  switch (ch) {
    case 0xF700:
      return ui::VKEY_UP;
    case 0xF701:
      return ui::VKEY_DOWN;
    case 0xF702:
      return ui::VKEY_LEFT;
    case 0xF703:
      return ui::VKEY_RIGHT;
    case 0xF72C:
      return ui::VKEY_PRIOR;
    case 0xF72D:
      return ui::VKEY_NEXT;
    case 0xF729:
      return ui::VKEY_HOME;
    case 0xF72B:
      return ui::VKEY_END;
    case 0xF728:
      return ui::VKEY_DELETE;
    case '\r':
    case '\n':
      return ui::VKEY_RETURN;
    case '\t':
      return ui::VKEY_TAB;
    case 0x1B:
      return ui::VKEY_ESCAPE;
    case 0x08:
    case 0x7F:
      return ui::VKEY_BACK;
    case ' ':
      return ui::VKEY_SPACE;
    case '=':
      return ui::VKEY_OEM_PLUS;
    case '-':
      return ui::VKEY_OEM_MINUS;
    case '[':
      return ui::VKEY_OEM_4;
    case ']':
      return ui::VKEY_OEM_6;
    case ',':
      return ui::VKEY_OEM_COMMA;
    case '.':
      return ui::VKEY_OEM_PERIOD;
    case '/':
      return ui::VKEY_OEM_2;
    case '\\':
      return ui::VKEY_OEM_5;
    case ';':
      return ui::VKEY_OEM_1;
    case '\'':
      return ui::VKEY_OEM_7;
    case '`':
      return ui::VKEY_OEM_3;
    // Shifted punctuation must describe the key that will actually execute.
    case '+':
      flags |= ui::EF_SHIFT_DOWN;
      return ui::VKEY_OEM_PLUS;
    case '_':
      flags |= ui::EF_SHIFT_DOWN;
      return ui::VKEY_OEM_MINUS;
    case '{':
      flags |= ui::EF_SHIFT_DOWN;
      return ui::VKEY_OEM_4;
    case '}':
      flags |= ui::EF_SHIFT_DOWN;
      return ui::VKEY_OEM_6;
    case '?':
      flags |= ui::EF_SHIFT_DOWN;
      return ui::VKEY_OEM_2;
    case '@':
      flags |= ui::EF_SHIFT_DOWN;
      return ui::VKEY_2;
    default:
      return ui::VKEY_UNKNOWN;
  }
}

bool KnownSelector(std::string_view selector) {
  return selector == "copy:" || selector == "cut:" || selector == "paste:" ||
         selector == "selectAll:" || selector == "delete:" ||
         selector == "pasteAsPlainText:" || selector == "undo:" ||
         selector == "redo:" || selector == "performMiniaturize:" ||
         selector == "performZoom:" || selector == "toggleFullScreen:";
}
}  // namespace

ShellMenuCompletion::ShellMenuCompletion(
    base::OnceCallback<void(const std::string&)> response,
    base::OnceClosure done,
    ShellMenuActions actions)
    : response_(std::move(response)),
      done_(std::move(done)),
      actions_(std::move(actions)) {}
ShellMenuCompletion::~ShellMenuCompletion() {
  Cancel();
}
void ShellMenuCompletion::Select(ShellMenuSelection selection) {
  if (pending())
    selected_ = std::move(selection);
}
void ShellMenuCompletion::Cancel() {
  selected_.reset();
  Close();
}
void ShellMenuCompletion::Close() {
  if (!pending())
    return;
  auto response = std::move(response_);
  auto result =
      base::DictValue().Set("value", selected_ && selected_->selector.empty() &&
                                             !selected_->id.empty()
                                         ? base::Value(selected_->id)
                                         : base::Value());
  if (selected_ && !selected_->selector.empty())
    result.Set("selectedSelector", selected_->selector);
  auto task_runner = base::SequencedTaskRunner::GetCurrentDefault();
  auto done = std::move(done_);
  auto dispatch = actions_.dispatch;
  const std::string selector = selected_ ? selected_->selector : std::string();
  const bool dispatch_available =
      !selector.empty() && dispatch && actions_.available.contains(selector);
  // Client code can destroy this request and its native owner. Move everything
  // needed above the response, and access only locals afterwards. Posting
  // afterwards also prevents a nested response loop from releasing tracking
  // while the response is still on the native callback stack.
  std::move(response).Run(base::WriteJson(result).value_or("{}"));
  if (done)
    task_runner->PostTask(FROM_HERE, std::move(done));
  if (dispatch_available)
    task_runner->PostTask(FROM_HERE, base::BindOnce(dispatch, selector));
}

struct ShellMenuModel::Command {
  ShellMenuItem item;
  raw_ptr<ui::SimpleMenuModel> model;
  size_t index;
  int parent_id;
  std::optional<ui::Accelerator> accelerator;
  std::string shortcut_issue;
  std::string image_issue;
  int alternate_base = 0;
  // Alt/Shift flags that show this alternate in place of its base; 0 never.
  int reveal = 0;
  std::string alternate_issue;
};

ShellMenuModel::ShellMenuModel(
    std::vector<ShellMenuItem> items,
    ShellMenuActions actions,
    base::RepeatingCallback<void(ShellMenuSelection)> selected)
    : actions_(std::move(actions)),
      selected_(std::move(selected)),
      model_(this) {
  Build(items, model_, 0);
  SetModifiers(actions_.event_flags);
}
ShellMenuModel::~ShellMenuModel() {
  // Release non-owning references before the submenu allocations are freed.
  commands_.clear();
}

void ShellMenuModel::Build(std::vector<ShellMenuItem>& items,
                           ui::SimpleMenuModel& model,
                           int parent_id) {
  int previous = 0;
  for (auto& source : items) {
    if (source.separator) {
      model.AddSeparator(ui::NORMAL_SEPARATOR);
      previous = 0;
      continue;
    }
    const int native_id = static_cast<int>(commands_.size()) + 1;
    const size_t index = model.GetItemCount();
    // A command keeps its item without the subtree or image data, which a
    // copy at every level would multiply the parser's budget by. An empty
    // `children` still marks a submenu.
    std::vector<ShellMenuItem> children;
    if (source.children) {
      children = std::move(*source.children);
      source.children.emplace();
    }
    std::string image_issue;
    const ui::ImageModel icon = Image(source, image_issue);
    std::string().swap(source.image);
    const int alternate_base = source.alternate ? previous : 0;
    auto [it, inserted] = commands_.emplace(
        native_id, Command{std::move(source),
                           &model,
                           index,
                           parent_id,
                           std::nullopt,
                           {},
                           std::move(image_issue),
                           alternate_base});
    auto& command = it->second;
    const auto& item = command.item;
    if (item.alternate && !command.alternate_base)
      command.alternate_issue = "missing_base";
    else if (item.alternate)
      command.reveal =
          RevealModifiers(commands_.at(command.alternate_base).item.modifiers,
                          item.modifiers, command.alternate_issue);
    if (item.children) {
      auto submenu = std::make_unique<ui::SimpleMenuModel>(this);
      Build(children, *submenu, native_id);
      model.AddSubMenu(native_id, item.title, submenu.get());
      submenus_.push_back(std::move(submenu));
    } else {
      // NSMenu lets any command acquire a checkmark in a later state update.
      // Views needs the check item type at construction, even when unchecked.
      model.AddCheckItem(native_id, item.title);
    }
    if (!item.alternate)
      previous = native_id;
    int flags = Modifiers(item.modifiers);
    if (!item.key.empty()) {
      auto key = flags < 0 ? ui::VKEY_UNKNOWN : Key(item.key, flags);
      if (key != ui::VKEY_UNKNOWN) {
        command.accelerator.emplace(key, flags);
        model.SetAcceleratorAt(index, *command.accelerator);
      } else {
        command.shortcut_issue =
            flags < 0 ? "unsupported_modifier" : "unsupported_key";
      }
    }
    // Legacy hints remain display-only, and never override an actual shortcut.
    if (!command.accelerator && !item.shortcut.empty())
      model.SetMinorText(index, item.shortcut);
    model.SetIcon(index, icon);
    model.SetVisibleAt(index, !item.hidden && !item.alternate);
    // Titles from app/user data are literal, not accidental '&' mnemonics.
    model.SetMayHaveMnemonicsAt(index, false);
  }
}

bool ShellMenuModel::IsCommandIdEnabled(int id) const {
  auto it = commands_.find(id);
  if (it == commands_.end())
    return false;
  const auto& command = it->second;
  const auto& item = command.item;
  return (!command.parent_id || IsCommandIdEnabled(command.parent_id)) &&
         item.enabled &&
         (item.selector.empty() ||
          (KnownSelector(item.selector) && actions_.dispatch &&
           actions_.available.contains(item.selector)));
}
bool ShellMenuModel::IsCommandIdChecked(int id) const {
  auto it = commands_.find(id);
  return it != commands_.end() && it->second.item.checked.value_or(false);
}
void ShellMenuModel::ExecuteCommand(int id, int) {
  auto it = commands_.find(id);
  if (it == commands_.end() || !IsCommandIdEnabled(id) ||
      it->second.item.children)
    return;
  const auto& item = it->second.item;
  if (selected_)
    selected_.Run(ShellMenuSelection{
        item.selector.empty() ? item.id : std::string(), item.selector});
}
void ShellMenuModel::DispatchSelection(
    const ShellMenuSelection& selection) const {
  if (!selection.selector.empty() && actions_.dispatch &&
      actions_.available.contains(selection.selector))
    actions_.dispatch.Run(selection.selector);
}

void ShellMenuModel::SetActions(ShellMenuActions actions) {
  actions_ = std::move(actions);
  SetModifiers(actions_.event_flags);
  if (model_.menu_model_delegate())
    model_.menu_model_delegate()->OnMenuStructureChanged();
}
std::vector<ui::Accelerator> ShellMenuModel::Accelerators() const {
  std::vector<ui::Accelerator> out;
  for (const auto& [id, command] : commands_) {
    if (!command.item.children && command.accelerator &&
        std::ranges::find(out, *command.accelerator) == out.end())
      out.push_back(*command.accelerator);
  }
  return out;
}

bool ShellMenuModel::ActivateAccelerator(const ui::Accelerator& accelerator) {
  for (const auto& [id, command] : commands_) {
    if (!command.item.children && command.accelerator == accelerator &&
        IsCommandIdEnabled(id)) {
      ExecuteCommand(id, 0);
      return true;
    }
  }
  return false;
}

void ShellMenuModel::SetModifiers(int flags) {
  if (!ApplyModifiers(flags).empty() && model_.menu_model_delegate())
    model_.menu_model_delegate()->OnMenuStructureChanged();
}

std::map<int, bool> ShellMenuModel::ApplyModifiers(int flags) {
  std::map<int, bool> replaced;
  std::map<int, bool> alternates;
  for (const auto& [id, command] : commands_) {
    if (!command.item.alternate || !command.reveal)
      continue;
    const bool visible =
        (flags & (ui::EF_ALT_DOWN | ui::EF_SHIFT_DOWN)) == command.reveal &&
        !command.item.hidden && !replaced[command.alternate_base];
    alternates[id] = visible;
    replaced[command.alternate_base] |= visible;
  }
  std::map<int, bool> changed;
  for (const auto& [id, command] : commands_) {
    const bool visible =
        !command.item.hidden &&
        (command.item.alternate ? alternates[id] : !replaced[id]);
    if (command.model->IsVisibleAt(command.index) != visible)
      changed.emplace(id, visible);
    command.model->SetVisibleAt(command.index, visible);
  }
  return changed;
}

int ShellMenuModel::AlternateModifiers() const {
  int flags = 0;
  for (const auto& [id, command] : commands_) {
    if (command.item.alternate && !command.item.hidden)
      flags |= command.reveal;
  }
  return flags;
}

void ShellMenuModel::Update(const base::DictValue& states) {
  for (auto& [id, command] : commands_) {
    const auto* state = states.FindDict(command.item.id);
    if (!state)
      continue;
    if (auto enabled = state->FindBool("enabled"))
      command.item.enabled = *enabled;
    if (auto checked = state->FindBool("checked"))
      command.item.checked = *checked;
    if (const auto* title = state->FindString("title");
        title && !command.item.hidden) {
      command.item.title = base::UTF8ToUTF16(*title);
      command.model->SetLabel(command.index, command.item.title);
    }
  }
  if (model_.menu_model_delegate())
    model_.menu_model_delegate()->OnMenuStructureChanged();
}

base::ListValue ShellMenuModel::Describe() const {
  return Describe(model_);
}
base::ListValue ShellMenuModel::Describe(
    const ui::SimpleMenuModel& model) const {
  base::ListValue out;
  for (size_t index = 0; index < model.GetItemCount(); ++index) {
    if (model.GetTypeAt(index) == ui::MenuModel::TYPE_SEPARATOR) {
      out.Append(base::DictValue().Set("separator", true));
      continue;
    }
    const auto& command = commands_.at(model.GetCommandIdAt(index));
    const auto& item = command.item;
    auto entry = base::DictValue()
                     .Set("title", base::UTF16ToUTF8(model.GetLabelAt(index)))
                     .Set("enabled", model.IsEnabledAt(index))
                     .Set("checked", model.IsItemCheckedAt(index))
                     .Set("visible", model.IsVisibleAt(index))
                     .Set("hidden", item.hidden)
                     .Set("alternate", item.alternate)
                     .Set("image", !model.GetIconAt(index).IsEmpty());
    if (!item.id.empty())
      entry.Set("id", item.id);
    if (!item.selector.empty()) {
      entry.Set("selector", item.selector);
      if (!KnownSelector(item.selector))
        entry.Set("actionUnavailable", "unsupported_selector");
      else if (!actions_.dispatch)
        entry.Set("actionUnavailable", "unbound_target");
      else if (!actions_.available.contains(item.selector))
        entry.Set("actionUnavailable", "unavailable_at_target");
    }
    if (item.children && item.checked.value_or(false))
      entry.Set("stateUnavailable", "submenu_checkmark");
    if (!item.role.empty()) {
      entry.Set("role", item.role);
      entry.Set("roleStatus", "unsupported_platform_role");
    }
    if (!command.alternate_issue.empty())
      entry.Set("alternateUnavailable", command.alternate_issue);
    if (!command.shortcut_issue.empty())
      entry.Set("shortcutUnavailable", command.shortcut_issue);
    if (!command.image_issue.empty())
      entry.Set("imageUnavailable", command.image_issue);
    ui::Accelerator accelerator;
    if (model.GetAcceleratorAt(index, &accelerator)) {
      entry.Set("keyCode", static_cast<int>(accelerator.key_code()));
      entry.Set("modifiers", accelerator.modifiers());
      entry.Set("key", base::UTF16ToUTF8(item.key));
    } else if (!model.GetMinorTextAt(index).empty()) {
      entry.Set("shortcutHint", base::UTF16ToUTF8(model.GetMinorTextAt(index)));
    }
    if (item.children)
      entry.Set("children", Describe(*static_cast<ui::SimpleMenuModel*>(
                                model.GetSubmenuModelAt(index))));
    out.Append(std::move(entry));
  }
  return out;
}
}  // namespace nncore
