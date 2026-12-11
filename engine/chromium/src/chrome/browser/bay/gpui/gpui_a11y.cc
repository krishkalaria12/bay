// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/gpui/gpui_a11y.h"

#include <cmath>
#include <memory>
#include <optional>
#include <set>
#include <string_view>
#include <utility>

#include "base/functional/bind.h"
#include "base/json/json_reader.h"
#include "base/json/json_writer.h"
#include "base/strings/string_number_conversions.h"
#include "base/task/single_thread_task_runner.h"
#include "base/values.h"
#include "ui/accessibility/ax_action_data.h"
#include "ui/accessibility/ax_enums.mojom.h"
#include "ui/accessibility/ax_mode.h"
#include "ui/gfx/geometry/rect_f.h"
#include "ui/views/accessibility/ax_virtual_view.h"
#include "ui/views/accessibility/view_accessibility.h"
#include "ui/views/view.h"

namespace bay::gpui {
namespace {

std::optional<uint64_t> ParseNodeId(const base::Value* value) {
  if (!value)
    return std::nullopt;
  if (const auto* text = value->GetIfString()) {
    uint64_t id = 0;
    if (base::StringToUint64(*text, &id))
      return id;
  }
  return std::nullopt;
}

ax::mojom::Role AccessKitRoleToAxRole(std::string_view role) {
  if (role == "Window")
    return ax::mojom::Role::kWindow;
  if (role == "Button")
    return ax::mojom::Role::kButton;
  if (role == "CheckBox")
    return ax::mojom::Role::kCheckBox;
  if (role == "Switch")
    return ax::mojom::Role::kSwitch;
  if (role == "RadioButton")
    return ax::mojom::Role::kRadioButton;
  if (role == "RadioGroup")
    return ax::mojom::Role::kRadioGroup;
  if (role == "Tab")
    return ax::mojom::Role::kTab;
  if (role == "TabList")
    return ax::mojom::Role::kTabList;
  if (role == "TabPanel")
    return ax::mojom::Role::kTabPanel;
  if (role == "TextInput" || role == "MultilineTextInput" ||
      role == "PasswordInput" || role == "EmailInput" ||
      role == "NumberInput" || role == "TelephoneInput" ||
      role == "UrlInput") {
    return ax::mojom::Role::kTextField;
  }
  if (role == "SearchInput")
    return ax::mojom::Role::kSearchBox;
  if (role == "Label" || role == "TextRun")
    return ax::mojom::Role::kStaticText;
  if (role == "Heading")
    return ax::mojom::Role::kHeading;
  if (role == "Link")
    return ax::mojom::Role::kLink;
  if (role == "Image")
    return ax::mojom::Role::kImage;
  if (role == "List")
    return ax::mojom::Role::kList;
  if (role == "ListItem")
    return ax::mojom::Role::kListItem;
  if (role == "ListBox")
    return ax::mojom::Role::kListBox;
  if (role == "ListBoxOption")
    return ax::mojom::Role::kListBoxOption;
  if (role == "ComboBox")
    return ax::mojom::Role::kComboBoxGrouping;
  if (role == "Menu")
    return ax::mojom::Role::kMenu;
  if (role == "MenuBar")
    return ax::mojom::Role::kMenuBar;
  if (role == "MenuItem")
    return ax::mojom::Role::kMenuItem;
  if (role == "MenuItemCheckBox")
    return ax::mojom::Role::kMenuItemCheckBox;
  if (role == "MenuItemRadio")
    return ax::mojom::Role::kMenuItemRadio;
  if (role == "MenuListPopup")
    return ax::mojom::Role::kMenuListPopup;
  if (role == "MenuListOption")
    return ax::mojom::Role::kMenuListOption;
  if (role == "Toolbar")
    return ax::mojom::Role::kToolbar;
  if (role == "Navigation")
    return ax::mojom::Role::kNavigation;
  if (role == "Main")
    return ax::mojom::Role::kMain;
  if (role == "Region")
    return ax::mojom::Role::kRegion;
  if (role == "Complementary")
    return ax::mojom::Role::kComplementary;
  if (role == "Banner")
    return ax::mojom::Role::kBanner;
  if (role == "ContentInfo")
    return ax::mojom::Role::kContentInfo;
  if (role == "Search")
    return ax::mojom::Role::kSearch;
  if (role == "Form")
    return ax::mojom::Role::kForm;
  if (role == "Group")
    return ax::mojom::Role::kGroup;
  if (role == "Dialog")
    return ax::mojom::Role::kDialog;
  if (role == "AlertDialog")
    return ax::mojom::Role::kAlertDialog;
  if (role == "Alert")
    return ax::mojom::Role::kAlert;
  if (role == "Status")
    return ax::mojom::Role::kStatus;
  if (role == "Tooltip")
    return ax::mojom::Role::kTooltip;
  if (role == "Slider")
    return ax::mojom::Role::kSlider;
  if (role == "SpinButton")
    return ax::mojom::Role::kSpinButton;
  if (role == "ProgressIndicator")
    return ax::mojom::Role::kProgressIndicator;
  if (role == "Meter")
    return ax::mojom::Role::kMeter;
  if (role == "ScrollBar")
    return ax::mojom::Role::kScrollBar;
  if (role == "ScrollView")
    return ax::mojom::Role::kScrollView;
  if (role == "Splitter")
    return ax::mojom::Role::kSplitter;
  if (role == "Tree")
    return ax::mojom::Role::kTree;
  if (role == "TreeItem")
    return ax::mojom::Role::kTreeItem;
  if (role == "Table")
    return ax::mojom::Role::kTable;
  if (role == "Row")
    return ax::mojom::Role::kRow;
  if (role == "Cell")
    return ax::mojom::Role::kCell;
  if (role == "ColumnHeader")
    return ax::mojom::Role::kColumnHeader;
  if (role == "RowHeader")
    return ax::mojom::Role::kRowHeader;
  if (role == "Grid")
    return ax::mojom::Role::kGrid;
  if (role == "Document")
    return ax::mojom::Role::kDocument;
  if (role == "Paragraph")
    return ax::mojom::Role::kParagraph;
  if (role == "Section")
    return ax::mojom::Role::kSection;
  return ax::mojom::Role::kGenericContainer;
}

bool IsTextInputRole(std::string_view role) {
  return role == "TextInput" || role == "MultilineTextInput" ||
         role == "PasswordInput" || role == "SearchInput" ||
         role == "EmailInput" || role == "NumberInput" ||
         role == "TelephoneInput" || role == "UrlInput";
}

void CollectTopology(
    uint64_t node_id,
    const std::map<uint64_t, const base::DictValue*>& indexed,
    std::set<uint64_t>& visited,
    std::map<uint64_t, std::vector<uint64_t>>& topology) {
  auto it = indexed.find(node_id);
  if (it == indexed.end())
    return;
  std::vector<uint64_t> children;
  if (const auto* list = it->second->FindList("children")) {
    children.reserve(list->size());
    for (const auto& entry : *list) {
      const auto child_id = ParseNodeId(&entry);
      if (!child_id || !indexed.contains(*child_id) ||
          !visited.insert(*child_id).second) {
        continue;
      }
      children.push_back(*child_id);
    }
  }
  topology[node_id] = children;
  for (uint64_t child_id : children)
    CollectTopology(child_id, indexed, visited, topology);
}

}  // namespace

class GpuiVirtualView final : public views::AXVirtualView {
 public:
  GpuiVirtualView(uint64_t node_id, GpuiA11y::ActionCallback on_action)
      : node_id_(node_id), on_action_(std::move(on_action)) {}
  ~GpuiVirtualView() override = default;

  void ApplyAttributes(const base::DictValue& node) {
    const auto* role_str = node.FindString("role");
    const std::string_view role_name =
        role_str ? std::string_view(*role_str) : std::string_view();
    SetRole(AccessKitRoleToAxRole(role_name));

    if (const auto* label = node.FindString("label");
        label && !label->empty()) {
      SetName(*label);
    } else {
      RemoveName();
    }

    if (const auto* value = node.FindString("value")) {
      SetValue(*value);
    } else {
      RemoveValue();
    }

    if (const auto* description = node.FindString("description");
        description && !description->empty()) {
      SetDescription(*description);
    } else {
      RemoveDescription();
    }

    if (const auto* placeholder = node.FindString("placeholder");
        placeholder && !placeholder->empty()) {
      SetPlaceholder(*placeholder);
    } else {
      data_.RemoveStringAttribute(ax::mojom::StringAttribute::kPlaceholder);
    }

    if (const auto* role_desc = node.FindString("roleDescription");
        role_desc && !role_desc->empty()) {
      SetRoleDescription(*role_desc);
    } else {
      RemoveRoleDescription();
    }

    if (const auto* bounds = node.FindList("bounds");
        bounds && bounds->size() == 4) {
      const auto x = (*bounds)[0].GetIfDouble();
      const auto y = (*bounds)[1].GetIfDouble();
      const auto w = (*bounds)[2].GetIfDouble();
      const auto h = (*bounds)[3].GetIfDouble();
      if (x && y && w && h && std::isfinite(*x) && std::isfinite(*y) &&
          std::isfinite(*w) && std::isfinite(*h)) {
        SetBounds(gfx::RectF(static_cast<float>(*x), static_cast<float>(*y),
                             static_cast<float>(*w), static_cast<float>(*h)));
      }
    }

    const bool disabled = node.FindBool("disabled").value_or(false);
    SetIsEnabled(!disabled);

    const bool focusable = node.FindBool("focusable").value_or(false);
    ForceSetIsFocusable(focusable);

    SetIsProtected(node.FindBool("protected").value_or(false) ||
                   role_name == "PasswordInput");
    SetIsEditable(!disabled && IsTextInputRole(role_name));

    if (const auto* toggled = node.FindString("toggled")) {
      if (*toggled == "True")
        SetCheckedState(ax::mojom::CheckedState::kTrue);
      else if (*toggled == "False")
        SetCheckedState(ax::mojom::CheckedState::kFalse);
      else if (*toggled == "Mixed")
        SetCheckedState(ax::mojom::CheckedState::kMixed);
      else
        RemoveCheckedState();
    } else if (const auto checked = node.FindBool("checked")) {
      SetCheckedState(*checked ? ax::mojom::CheckedState::kTrue
                               : ax::mojom::CheckedState::kFalse);
    } else {
      RemoveCheckedState();
    }

    if (const auto expanded = node.FindBool("expanded")) {
      if (*expanded)
        SetIsExpanded();
      else
        SetIsCollapsed();
    } else {
      RemoveExpandCollapseState();
    }

    if (const auto selected = node.FindBool("selected")) {
      SetIsSelected(*selected);
    } else {
      data_.RemoveBoolAttribute(ax::mojom::BoolAttribute::kSelected);
    }

    if (const auto numeric = node.FindDouble("numericValue");
        numeric && std::isfinite(*numeric)) {
      SetValueForRange(static_cast<float>(*numeric));
    } else {
      data_.RemoveFloatAttribute(ax::mojom::FloatAttribute::kValueForRange);
    }
    if (const auto min_val = node.FindDouble("minNumericValue");
        min_val && std::isfinite(*min_val)) {
      SetMinValueForRange(static_cast<float>(*min_val));
    } else {
      data_.RemoveFloatAttribute(ax::mojom::FloatAttribute::kMinValueForRange);
    }
    if (const auto max_val = node.FindDouble("maxNumericValue");
        max_val && std::isfinite(*max_val)) {
      SetMaxValueForRange(static_cast<float>(*max_val));
    } else {
      data_.RemoveFloatAttribute(ax::mojom::FloatAttribute::kMaxValueForRange);
    }
    if (const auto step = node.FindDouble("numericValueStep");
        step && std::isfinite(*step) && *step > 0) {
      data_.AddFloatAttribute(ax::mojom::FloatAttribute::kStepValueForRange,
                             static_cast<float>(*step));
    } else {
      data_.RemoveFloatAttribute(ax::mojom::FloatAttribute::kStepValueForRange);
    }

    if (const auto level = node.FindInt("level"); level && *level > 0) {
      SetHierarchicalLevel(*level);
    } else {
      data_.RemoveIntAttribute(ax::mojom::IntAttribute::kHierarchicalLevel);
    }

    if (const auto pos = node.FindInt("posInSet"); pos && *pos > 0) {
      SetPosInSet(*pos);
    } else {
      ClearPosInSet();
    }
    if (const auto size = node.FindInt("setSize"); size && *size > 0) {
      SetSetSize(*size);
    } else {
      ClearSetSize();
    }

    bool can_click = false;
    bool can_focus = focusable;
    bool can_blur = focusable;
    bool can_set_value = false;
    bool can_increment = false;
    bool can_decrement = false;
    if (const auto* actions = node.FindList("actions")) {
      for (const auto& entry : *actions) {
        const auto* action = entry.GetIfString();
        if (!action)
          continue;
        if (*action == "click")
          can_click = true;
        else if (*action == "focus")
          can_focus = true;
        else if (*action == "blur")
          can_blur = true;
        else if (*action == "setValue")
          can_set_value = true;
        else if (*action == "increment")
          can_increment = true;
        else if (*action == "decrement")
          can_decrement = true;
      }
    }
    SetSupportedActions(can_click, can_focus, can_blur, can_set_value,
                        can_increment, can_decrement);
  }

  bool HandleAccessibleAction(const ui::AXActionData& action_data) override {
    if (!on_action_)
      return false;
    base::DictValue payload;
    switch (action_data.action) {
      case ax::mojom::Action::kDoDefault:
        payload.Set("action", "click");
        break;
      case ax::mojom::Action::kFocus:
        payload.Set("action", "focus");
        break;
      case ax::mojom::Action::kBlur:
        payload.Set("action", "blur");
        break;
      case ax::mojom::Action::kSetValue:
        payload.Set("action", "setValue");
        payload.Set("value", action_data.value);
        break;
      case ax::mojom::Action::kIncrement:
        payload.Set("action", "increment");
        break;
      case ax::mojom::Action::kDecrement:
        payload.Set("action", "decrement");
        break;
      default:
        return views::AXVirtualView::HandleAccessibleAction(action_data);
    }
    const auto json = base::WriteJson(payload).value_or("{}");
    auto callback = on_action_;
    const uint64_t id = node_id_;
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(
                       [](GpuiA11y::ActionCallback cb, uint64_t node_id,
                          std::string action_json) {
                         cb.Run(node_id, action_json);
                       },
                       std::move(callback), id, json));
    return true;
  }

 protected:
  // InputView itself is focusable so it can own keyboard and IME focus. Keep
  // non-focusable GPUI descendants (labels, headings, groups) visible in the
  // virtual accessibility tree instead of auto-ignoring them under a focusable
  // ancestor.
  void UpdateIgnoredState() override {
    const bool is_ignored =
        should_be_ignored_ || pruned_ ||
        GetCachedRole() == ax::mojom::Role::kNone;
    SetState(ax::mojom::State::kIgnored, is_ignored);
    UpdateFocusableState();
  }

 private:
  void SetSupportedActions(bool click, bool focus, bool blur, bool set_value,
                          bool increment, bool decrement) {
    auto toggle = [this](ax::mojom::Action action, bool enabled) {
      if (enabled)
        data_.AddAction(action);
      else
        data_.RemoveAction(action);
    };
    toggle(ax::mojom::Action::kDoDefault, click);
    toggle(ax::mojom::Action::kFocus, focus);
    toggle(ax::mojom::Action::kBlur, blur);
    toggle(ax::mojom::Action::kSetValue, set_value);
    toggle(ax::mojom::Action::kIncrement, increment);
    toggle(ax::mojom::Action::kDecrement, decrement);
    if (click)
      SetDefaultActionVerb(ax::mojom::DefaultActionVerb::kPress);
    else
      RemoveDefaultActionVerb();
  }

  const uint64_t node_id_;
  GpuiA11y::ActionCallback on_action_;
};

GpuiA11y::GpuiA11y(views::View* owner,
                   ActionCallback on_action,
                   base::RepeatingClosure on_active)
    : owner_(owner),
      on_action_(std::move(on_action)),
      on_active_(std::move(on_active)) {
  if (owner_) {
    auto& ax = owner_->GetViewAccessibility();
    ax.SetIsLeaf(false);
    ax.SetIsEditable(false);
    ax.SetRole(ax::mojom::Role::kPane);
    ax.RemoveDefaultActionVerb();
  }
  ax_mode_observation_.Observe(&ui::AXPlatform::GetInstance());
}

GpuiA11y::~GpuiA11y() {
  Detach();
}

// static
bool GpuiA11y::IsPlatformActive() {
  return ui::AXPlatform::GetInstance().GetMode().has_mode(
      ui::AXMode::kNativeAPIs);
}

void GpuiA11y::OnAXModeAdded(ui::AXMode mode) {
  if (!mode.has_mode(ui::AXMode::kNativeAPIs) || !on_active_)
    return;
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(
                     [](base::WeakPtr<GpuiA11y> self) {
                       if (self && self->on_active_)
                         self->on_active_.Run();
                     },
                     weak_factory_.GetWeakPtr()));
}

void GpuiA11y::Clear() {
  nodes_.clear();
  children_by_node_.clear();
  last_tree_json_.clear();
  if (!owner_)
    return;
  auto& ax = owner_->GetViewAccessibility();
  ax.ClearActiveDescendant();
  ax.RemoveAllVirtualChildViews();
}

void GpuiA11y::Detach() {
  weak_factory_.InvalidateWeakPtrs();
  ax_mode_observation_.Reset();
  Clear();
  owner_ = nullptr;
}

void GpuiA11y::ApplyTreeJson(const std::string& tree_json) {
  if (!owner_ || tree_json == last_tree_json_)
    return;
  auto parsed = base::JSONReader::ReadDict(tree_json, base::JSON_PARSE_RFC);
  if (!parsed)
    return;
  const auto* nodes_list = parsed->FindList("nodes");
  if (!nodes_list)
    return;

  std::map<uint64_t, const base::DictValue*> indexed;
  for (const auto& entry : *nodes_list) {
    const auto* dict = entry.GetIfDict();
    if (!dict)
      continue;
    if (const auto id = ParseNodeId(dict->Find("id")))
      indexed[*id] = dict;
  }

  const uint64_t root_id = ParseNodeId(parsed->Find("root")).value_or(0);
  const auto root_it = indexed.find(root_id);
  if (root_it == indexed.end()) {
    Clear();
    return;
  }

  auto& owner_ax = owner_->GetViewAccessibility();
  if (const auto* root_label = root_it->second->FindString("label");
      root_label && !root_label->empty()) {
    owner_ax.SetName(*root_label);
  }

  std::set<uint64_t> visited{root_id};
  std::map<uint64_t, std::vector<uint64_t>> new_topology;
  CollectTopology(root_id, indexed, visited, new_topology);

  if (new_topology == children_by_node_) {
    for (const auto& [id, view] : nodes_) {
      if (const auto it = indexed.find(id); it != indexed.end())
        view->ApplyAttributes(*it->second);
    }
  } else {
    Clear();
    auto build = [&](auto&& self, uint64_t id) -> std::unique_ptr<GpuiVirtualView> {
      auto view = std::make_unique<GpuiVirtualView>(id, on_action_);
      if (const auto it = indexed.find(id); it != indexed.end())
        view->ApplyAttributes(*it->second);
      GpuiVirtualView* raw = view.get();
      nodes_[id] = raw;
      if (const auto children_it = new_topology.find(id);
          children_it != new_topology.end()) {
        for (uint64_t child_id : children_it->second)
          raw->AddChildView(self(self, child_id));
      }
      return view;
    };
    if (const auto root_children = new_topology.find(root_id);
        root_children != new_topology.end()) {
      for (uint64_t child_id : root_children->second)
        owner_ax.AddVirtualChildView(build(build, child_id));
    }
    children_by_node_ = std::move(new_topology);
  }

  const auto focus_id = ParseNodeId(parsed->Find("focus"));
  if (focus_id && *focus_id != root_id) {
    if (const auto focused = nodes_.find(*focus_id); focused != nodes_.end())
      owner_ax.SetActiveDescendant(*focused->second);
    else
      owner_ax.ClearActiveDescendant();
  } else {
    owner_ax.ClearActiveDescendant();
  }
  last_tree_json_ = tree_json;
}

}  // namespace bay::gpui
