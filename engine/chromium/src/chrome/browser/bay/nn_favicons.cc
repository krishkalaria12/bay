// Copyright 2026 Bay. Apache-2.0.
//
// Favicons: Chrome's FaviconService is the one store. Chrome saves a page's
// icon itself when the page shows it (ContentFaviconDriver), and drops it with
// the page's history; the app asks for icons by page and keeps only an
// in-memory cache.
//
//   nn_favicons_get({pages: [url…], icons: [url…], size})
//     -> {pages: {url: {png, icon}}, icons: {url: {png}}}: base64 PNGs at about
//        |size| pixels. A page with no icon of its own falls back to its host's
//        (Chrome's fallback_to_host); one with none at all is left out. |icons|
//        asks by icon URL (the app's light/dark pick).
//   nn_favicons_set({page, icon, png}) -> {stored}: an icon fetched for a page
//        that was never visited (an imported bookmark), stored as Chrome stores
//        on-demand icons: only if the page has none, and expiring unless used.
//        stored: whether it was kept.

#include <memory>
#include <string>
#include <utility>
#include <vector>

#include "base/barrier_closure.h"
#include "base/base64.h"
#include "base/memory/ref_counted_memory.h"
#include "base/no_destructor.h"
#include "base/task/cancelable_task_tracker.h"
#include "chrome/browser/favicon/favicon_service_factory.h"
#include "chrome/browser/bay/nn_engine.h"
#include "chrome/browser/profiles/profile.h"
#include "components/favicon/core/favicon_service.h"
#include "components/favicon_base/favicon_types.h"
#include "components/keyed_service/core/service_access_type.h"
#include "ui/gfx/image/image.h"
#include "url/gurl.h"

namespace bay {

namespace {

constexpr int kDefaultSize = 32;
constexpr size_t kMaxPerCall = 500;

base::CancelableTaskTracker& Tracker() {
  static base::NoDestructor<base::CancelableTaskTracker> tracker;
  return *tracker;
}

favicon::FaviconService* FaviconsFor(Profile* profile) {
  return profile && !profile->IsOffTheRecord()
             ? FaviconServiceFactory::GetForProfile(
                   profile, ServiceAccessType::EXPLICIT_ACCESS)
             : nullptr;
}

// The results of one call, filled by its lookups; replies when the last ends.
struct Results {
  explicit Results(ReplyOf<calls::Favicons> reply) : reply(std::move(reply)) {}
  ReplyOf<calls::Favicons> reply;
  calls::Favicons answer;
};

std::string Png(const favicon_base::FaviconRawBitmapResult& result) {
  return base::Base64Encode(*result.bitmap_data);
}

}  // namespace

}  // namespace bay

NN_ENGINE_SERVICE(nn_favicons_get, FaviconsGet) {
  favicon::FaviconService* service = bay::FaviconsFor(call.profile());
  if (!service) {
    return call.TakeReply().Error("no favicons");
  }
  const int size = call->size.value_or(bay::kDefaultSize);
  std::vector<std::string>& pages = call->pages;
  std::vector<std::string>& icons = call->icons;
  pages.resize(std::min(pages.size(), bay::kMaxPerCall));
  icons.resize(std::min(icons.size(), bay::kMaxPerCall));
  auto results = std::make_shared<bay::Results>(call.TakeReply());
  base::RepeatingClosure done = base::BarrierClosure(
      pages.size() + icons.size(),
      base::BindOnce(
          [](std::shared_ptr<bay::Results> r) {
            r->reply.Send(std::move(r->answer));
          },
          results));
  for (const std::string& page : pages) {
    service->GetRawFaviconForPageURL(
        GURL(page), {favicon_base::IconType::kFavicon}, size,
        /*fallback_to_host=*/true,
        base::BindOnce(
            [](std::shared_ptr<bay::Results> r, std::string page,
               base::RepeatingClosure done,
               const favicon_base::FaviconRawBitmapResult& result) {
              if (result.is_valid()) {
                bay::calls::PageIcon& found = r->answer.pages[page];
                found.png = bay::Png(result);
                found.icon = result.icon_url.spec();
              }
              done.Run();
            },
            results, page, done),
        &bay::Tracker());
  }
  for (const std::string& icon : icons) {
    service->GetRawFavicon(
        GURL(icon), favicon_base::IconType::kFavicon, size,
        base::BindOnce(
            [](std::shared_ptr<bay::Results> r, std::string icon,
               base::RepeatingClosure done,
               const favicon_base::FaviconRawBitmapResult& result) {
              if (result.is_valid()) {
                r->answer.icons[icon].png = bay::Png(result);
              }
              done.Run();
            },
            results, icon, done),
        &bay::Tracker());
  }
}

NN_ENGINE_SERVICE(nn_favicons_set, FaviconsSet) {
  favicon::FaviconService* service = bay::FaviconsFor(call.profile());
  if (!service) {
    return call.TakeReply().Error("no favicons");
  }
  GURL page(call->page);
  GURL icon(call->icon);
  std::optional<std::vector<uint8_t>> png = base::Base64Decode(call->png);
  if (!page.is_valid() || !icon.is_valid() || !png || png->empty()) {
    return call.TakeReply().Error("bad arguments");
  }
  gfx::Image image = gfx::Image::CreateFrom1xPNGBytes(*png);
  if (image.IsEmpty()) {
    return call.TakeReply().Error("not a PNG");
  }
  service->SetOnDemandFavicons(
      page, icon, favicon_base::IconType::kFavicon, image,
      base::BindOnce(
          [](bay::ReplyOf<bay::calls::FaviconStored> reply, bool stored) {
            reply.Send({.stored = stored});
          },
          call.TakeReply()));
}
