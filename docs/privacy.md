# What Bay contacts, and why

This is Bay's maintained inventory of addresses contacted by its own app, native adapters and engine code.
Changes to those endpoints need a corresponding review of this page. Feature-specific privacy tests cover
individual behaviors; there is no automatic check that this inventory contains every endpoint. Pages you
open, and the extensions you install, contact whatever they contact. So do plugins you add (Settings › Extensions & Apps › Plugins), but
only the hosts their manifest lists, which Bay shows before you add one, and never with your cookies
([plugins.md](plugins.md)). This list covers only what Bay itself does.

Reserved example names (`example.com`, `*.test`, `*.example`, `localhost`) don't count. Neither do the two files
that only name sites: `crates/core/bay-core/data/bangs.txt` (search shortcuts and site searches, opened only when you
type one) and `crates/ui/bay-widgets/assets/lucide-symbols.json` (icon name tables).

## Phishing and malware lists

By default the desktop content blocker checks addresses locally against the Phishing URL Blocklist,
URLhaus and uBlock Badware rules. Bay downloads list updates from curbengh.github.io,
malware-filter.gitlab.io and the uBlock mirrors in the [catalogue](../packages/chromium/macos/filter_lists.json).
These updates send no visited addresses. Saved list selections are preserved. Use **Block known phishing sites** in Privacy & Passwords or choose individual lists under
Lists and filters → Malware and scams. Selected security lists keep updating and checking addresses in
Chromium and WebKit when you turn off ad blocking or pause it for a site or tab.
Chromium does not use Google’s online Safe Browsing lookups. WebKit also has its own deceptive-site warning.
On WebKit, Bay may only see a redirect destination after the server has received the request.

## Bay's own services

| Host | When | Why |
| --- | --- | --- |
| baybrowser.in | Sharing a folder, split or Easel, at launch and every six hours | Shared links and the signed list of features a release turned off (`switches.json`) |
| baybrowser.in/otel/v1/logs | When you enable sharing in Settings › Privacy & Passwords, including a temporary 14-day follow-up | Crash and error diagnostics, performance, feature counts and selected settings. What’s Sent lists each category. |
| baybrowser.in/otel/v1/logs | Once per active day, unless you turn off the daily count in Settings › Privacy & Passwords | A separate daily count, on by default, with a fresh random ID, app version, channel, system, architecture and first-use, weekly and monthly flags. It carries no install or session ID. |
| baybrowser.in/api/feedback | Only when you send a problem report | The report, optional contact and files you choose. If you share diagnostics, a report reference links them to this report for up to 14 days. |
| bay.krishkalaria.in | Opening an old shared link | Bay's former website address, for links shared before the move |
| github.com | Checking for updates | Bay's releases and its update feed (appcast) |
| bay-sync.codewithkrish12.workers.dev | Syncing with your phone or another computer through the relay | Bay's sync relay: keeps your synced files, sealed on your device so the relay can't read them |

### Diagnostics and problem reports

Sharing starts off. The choice applies to this device. Turning it off clears pending diagnostics.
With sharing on, the bay command queues usage reports separately and sends them in batches in the background.
It drops reports older than seven days and does not retry a failed batch.
The daily count has its own switch next to sharing, on until you turn it off. Turning it off drops any count
not sent yet, and later counts leave out the days it was off. With both switches off, Bay sends no usage data.
Counts of tabs, pages and features leave out private windows. A few app-wide totals, such as window
control clicks and blocker speed, don't tell private windows apart. Shared diagnostics use a random install ID, which stays the same when you
turn sharing off and on again. **Reset my anonymous ID** starts a new identity and session, clears
queued events and deletes the local copy. It does not remove previously submitted reports.

Bay keeps a local copy of diagnostic events for up to seven days or 8 MB, whichever comes first.
**View My Data** in Settings › Privacy & Passwords saves a ZIP to Downloads. You control that exported file.
Automatic diagnostics exclude page addresses, page contents, passwords, searches and typed text.

Bay receives diagnostics and problem reports through a Cloudflare Worker and stores them in Cloudflare D1.
The service keeps ordinary events for 14 days and crashes, freezes and logs for 90 days. Unfinished
uploads expire after 24 hours. Bay keeps files attached to submitted reports for 180 days. If the
shared 150 MB attachment allowance is full, you can still send your report without files.
Daily totals and submitted reports, including contact information you supply, are kept indefinitely.
Review files before sending them. They can contain details that automatic diagnostics exclude.
A public issue, if created, contains only the report reference and category.

If sharing is off, choosing follow-up in Report a Problem enables it for up to 14 days.
You can turn it off earlier in Settings › Privacy & Passwords. If you already share diagnostics, sharing stays on
after the follow-up ends, and new events stop carrying the report reference.

## Services you turn on or choose

Search suggestions are on by default on desktop. While you type in a regular window, Bay can send text
to your selected search engine or a site you search directly. Bay filters likely addresses, passwords,
keys and long numbers before requesting suggestions. These checks can miss sensitive text. Turn off
search suggestions to stop these requests. When you submit a search, the provider receives the query.

| Host | When | Why |
| --- | --- | --- |
| suggestqueries.google.com | Typing in the address bar, with suggestions on and Google as your engine | Search suggestions |
| api.bing.com | The same, with Bing | Search suggestions |
| duckduckgo.com | The same, with DuckDuckGo; searching | Search suggestions and searches |
| ac.ecosia.org | The same, with Ecosia | Search suggestions |
| suggest.yandex.com | The same, with Yandex | Search suggestions |
| search.brave.com | The same, with Brave Search | Search suggestions and searches |
| search.yahoo.com | The same, with Yahoo | Search suggestions and searches |
| www.startpage.com | The same, with Startpage | Search suggestions and searches |
| www.baidu.com | The same, with Baidu | Search suggestions and searches |
| www.google.com, www.bing.com, www.ecosia.org, yandex.com, kagi.com, www.perplexity.ai, chatgpt.com | Searching with that engine | The search engines Bay offers |
| services.helium.imput.net | Using DuckDuckGo-style search shortcuts | The list of shortcuts (bangs) |
| open.er-api.com, api.frankfurter.dev, cdn.jsdelivr.net | Converting currencies in the command bar | Exchange rates |
| chromewebstore.google.com, clients2.google.com | Adding or updating extensions; importing another browser's extensions | The Chrome Web Store and its download service |
| accounts.google.com, oauth2.googleapis.com, www.googleapis.com | Connecting Google Calendar or Drive | Sign-in and the calendar and Drive data the live folders and meeting groups show |
| api.github.com, github.com | Connecting a GitHub live folder | Pull requests and their previews |
| api.notion.com | Connecting a Notion live folder | Its pages |
| gitlab.com | Connecting a GitLab live folder (or the self-managed GitLab site you enter instead) | Its merge requests and their pipelines |
| api.bitbucket.org, bitbucket.org | Connecting a Bitbucket live folder | Its pull requests |
| chrome.cloudflare-dns.com, dns.quad9.net, dns.google, dns.mullvad.net, dns.nextdns.io | Choosing that provider in Settings › Privacy & Passwords › Secure DNS | DNS over HTTPS |

## Named, not contacted

| Host | Where | Why |
| --- | --- | --- |
| docs.new, sheets.new, slides.new, forms.new, word.new, excel.new, powerpoint.new, figma.new, figjam.new, gist.new, repo.new, jira.new, confluence.new, linear.new, notion.new, meet.new, meeting.new | Command bar's quick create | Opened when you pick one |
| mail.google.com, calendar.google.com, docs.google.com, drive.google.com, app.slack.com, linear.app, www.figma.com, www.notion.so, open.spotify.com, outlook.office.com, www.youtube.com, github.com | First launch's site picker, previews | Sites you can pin; opened when you pick one |
| www.atlassian.com, your-team.atlassian.net | Live folder setup | A link and a placeholder |
| www.netflix.com | Settings › Advanced › Streaming sites | The streaming row's icon (its favicon, as for any site) |
| en.wikipedia.org | Settings › Search & Shortcuts | A placeholder |
| learn.microsoft.com, mozilla.org, www.w3.org, url.spec.whatwg.org | Code comments, the SVG namespace | References |
| a.com, b.com | An engine comment | Examples |
| www.apple.com | The .webloc files a shared folder holds | Their XML names Apple's property list DTD, as every .webloc does; nothing fetches it |
