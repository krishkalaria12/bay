// One place for the facts the pages and their metadata repeat.
export const site = {
  name: "Bay",
  // The production origin; astro.config.mjs `site`, public/robots.txt and public/llms.txt repeat it.
  url: "https://baybrowser.in",
  // Under 60 characters: what Bay is, then what it brings.
  title: "Bay: your tabs, finally in order",
  // Around 155 characters, the answer first.
  description:
    "Bay is a browser for Mac and Linux that keeps your tabs tidy: a Space for each part of your life, a sidebar that clears itself, and Chrome’s engine underneath.",
  // public/_redirects sends it to the latest GitHub release's Bay.dmg.
  downloadUrl: "/download",
  nightlyDownloadUrl: "/nightly",
  // The source, releases and issues.
  github: "https://github.com/krishkalaria12/bay",
  requirement: "macOS 14 Sonoma or later",
} as const;

/** The hero's screenshot: public/screenshots has its stable copy, for search engines. */
export const heroShotAlt =
  "The Bay browser for Mac in a lavender Studio space: favorites, a Launch folder of pinned tabs and today's tabs in the sidebar, beside a restaurant's booking page";

export const heroShotUrl = `${site.url}/screenshots/bay-browser-for-mac.jpg`;

/**
 * Spread on every download link: it redirects off the site to a large file, so the client router must
 * leave it to the browser (a full navigation, which downloads) and never prefetch it.
 */
export const downloadLink = { "data-astro-reload": true, "data-astro-prefetch": "false" } as const;

const id = (name: string) => `${site.url}/#${name}`;
export const ids = { org: id("organization"), site: id("website"), app: id("app") };

/** Where each Arc feature is in Bay, by Arc's name for it. The switching guide lists it. */
export const fromArc = [
  ["The sidebar", "The sidebar", "Tabs down the side: favorites on top, pinned tabs under them, today’s below."],
  ["Spaces", "Spaces", "Each with its own icon, theme and profile, so sign-ins stay apart. Swipe between them."],
  ["Favorites", "Favorites", "The tiles above the sidebar, in every window."],
  ["Pinned tabs", "Pinned tabs", "Kept open, a click away, never closed by tidying."],
  ["Folders", "Folders", "Tabs grouped under a name, opened in place."],
  ["Archive", "Old tabs put away", "Unused tabs leave after a time you set for each space, and stay searchable."],
  ["Peek", "Peek", "A link opens over the page; keep it as a tab or put it beside the page."],
  ["Split View", "Split View", "Two or three tabs side by side in one tab."],
  ["Little Arc", "Little Bay", "Links from Slack, Mail or Discord open in a small window."],
  ["Air Traffic Control", "Link rules", "Send links from other apps to the Space you choose, by their address or the app they came from."],
  ["Live Folders", "Live folders", "Your pull requests and the ones waiting for your review, from GitHub, GitLab or Bitbucket."],
  ["Command Bar", "Command bar", "Addresses, searches, open tabs and the ones put away."],
  ["Boosts", "Boosts", "Change a site’s colours and fonts, hide parts of a page, or add your own CSS and JavaScript."],
  ["Easels", "Easels", "A whiteboard for captures, images, links, text and drawings."],
] as const;

/** What Bay brings of its own, for the switching guide. Each is in the version people download, not only on main. */
export const baysOwn = [
  ["Ad blocking, built in", "On from the start, with no extension to add. Turn it off for any site you like."],
  ["Encrypted sync", "Spaces, pinned tabs, bookmarks, history and passwords, sealed with a key only you hold, in a folder you pick."],
  ["Netflix that plays", "On a Mac, Netflix opens in WebKit, Safari’s engine, which can play its protected video. Set other sites to open there too."],
  ["Tabs across the top", "Prefer a row of tabs to a sidebar? Switch in Settings › Tabs, and back whenever you like."],
] as const;

/** One JSON-LD node: string keys holding JSON values, nested as deep as a page's schema goes. */
export type JsonLd = { [key: string]: string | number | boolean | null | JsonLd | JsonLd[] };

export const faqs = [
  {
    q: "What is Bay?",
    a: "A browser for Mac and Linux with your tabs down the side. Each part of your life gets its own Space, pinned tabs and folders stay put, old tabs tidy themselves away, and ads are blocked from the first page. It runs on Chrome’s engine, so every site and extension works.",
  },
  {
    q: "Is Bay built on Chromium?",
    a: "Yes. Bay runs on Chrome’s own engine (built on ungoogled-chromium), so pages look, sign in and behave just as they do in Chrome. Everything around the page, from the sidebar to the command bar, is Bay’s own, drawn natively.",
  },
  {
    q: "Do my Chrome extensions work?",
    a: "They do. Install them straight from the Chrome Web Store. Their buttons sit in the toolbar, and side panels open beside the page.",
  },
  {
    q: "Can I bring my bookmarks and passwords?",
    a: "Yes, and Bay offers to the first time you open it. Bookmarks, history and passwords come over from Chrome, Safari, Firefox, Arc and Dia. From Arc, your Spaces, pinned tabs, folders and Favorites come too.",
  },
  {
    q: "What happens to tabs I haven’t looked at in a while?",
    a: "Bay puts them away after a time you choose for each Space, say twelve hours for work and a week for home. Pinned and playing tabs stay. The rest are one search away, never lost.",
  },
  {
    q: "Which computers does Bay run on?",
    a: "Macs with Apple silicon running macOS 14 Sonoma or later, and x86_64 Linux distributions via signed APT/RPM repositories, AUR, AppImage, .deb, .rpm, tarball or NixOS.",
  },
  {
    q: "Does Bay sync between my devices?",
    a: "Yes, encrypted end to end with a key only you hold. Your data is sealed into files in a folder you choose, like one in iCloud Drive, and only your own devices can open them.",
  },
  {
    q: "Is Bay made by The Browser Company?",
    a: "No. Bay is made independently and isn’t affiliated with The Browser Company or Arc.",
  },
] as const;

export const faqPage = (list: readonly { q: string; a: string }[], url: string) => ({
  "@type": "FAQPage",
  "@id": `${url}#faq`,
  mainEntity: list.map((f) => ({ "@type": "Question", name: f.q, acceptedAnswer: { "@type": "Answer", text: f.a } })),
});

/**
 * The nodes every page shares, linked by @id: who makes Bay, the site, and the app. No offers or rating on the app:
 * the page shows neither, and Google only marks up what the page shows.
 */
export const graph = [
  {
    "@type": "Organization",
    "@id": ids.org,
    name: site.name,
    url: site.url,
    sameAs: [site.github],
    logo: { "@type": "ImageObject", url: `${site.url}/icon-512.png`, width: 512, height: 512 },
  },
  {
    "@type": "WebSite",
    "@id": ids.site,
    name: site.name,
    url: site.url,
    description: site.description,
    inLanguage: "en",
    publisher: { "@id": ids.org },
  },
  {
    "@type": "SoftwareApplication",
    "@id": ids.app,
    name: site.name,
    alternateName: "Bay browser",
    description: site.description,
    url: site.url,
    image: `${site.url}/og.png`,
    screenshot: { "@type": "ImageObject", url: heroShotUrl, caption: heroShotAlt },
    applicationCategory: "BrowserApplication",
    operatingSystem: "macOS 14 or later, Linux x86_64",
    downloadUrl: new URL(site.downloadUrl, site.url).href,
    publisher: { "@id": ids.org },
    featureList: fromArc.map(([, bay]) => bay).join(", "),
  },
];
