// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/page_menu.h"

#include "bay/core/nn_page_menu.h"
#include "chrome/browser/bay/desktop/page_message_events.h"
#include "chrome/browser/bay/desktop/window_registry.h"
#include "url/gurl.h"
#include "ui/menus/simple_menu_model.h"

namespace content {
class WebContents;
}

// Defined in Chrome's page menu (chromium-context-menu-items-webui.patch).
extern void (*g_bay_context_menu_built)(content::WebContents* contents,
                                        ui::SimpleMenuModel* menu,
                                        const GURL& link);
extern bool (*g_bay_context_peek)(content::WebContents* contents,
                                 int command,
                                 const GURL& link,
                                 bool execute);

namespace bay {
namespace {

void MenuBuilt(content::WebContents* contents,
               ui::SimpleMenuModel* menu,
               const GURL& link) {
  if (!WindowRegistry::Get().HoldsTab(contents))
    return;
  nncore::RemoveViewlessItems(*menu);
  if (link.is_valid() && link.SchemeIsHTTPOrHTTPS())
    nncore::AddPeekItem(*menu);
}

bool PeekCommand(content::WebContents* contents,
                 int command,
                 const GURL& link,
                 bool execute) {
  if (command != nncore::kOpenLinkInPeek ||
      !WindowRegistry::Get().HoldsTab(contents))
    return false;
  if (execute)
    PageMessageEvents::OpenLinkInPeek(contents, link);
  return true;
}

}  // namespace

// static
void PageMenu::Start() {
  g_bay_context_menu_built = &MenuBuilt;
  g_bay_context_peek = &PeekCommand;
}

}  // namespace bay
