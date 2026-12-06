Lucide vectors for GPUI icons on Windows and Linux. The app keeps SF Symbol names in saved state. These assets use the same mapping as the existing web renderer, including its composed icons.

`lucide-symbols.json` is generated from Lucide 1.66.0 by `packages/desktop/scripts/lucide-symbols.mjs`. Normal generation updates the web table and this bundle together. To regenerate only this bundle from the checked-in web table, run:

```
node packages/desktop/scripts/lucide-symbols.mjs --widgets-from-web
```

The Rust renderer follows `packages/desktop/src/symbols.web.tsx` for aliases, filled variants, skip-arrow names and the warning fallback for unmapped user choices. A new mapping needs no runtime downloads or host asset loader. AppKit continues drawing SF Symbols on macOS.

Lucide icons are copyright Lucide Icons and Contributors, licensed under ISC with inherited Feather icons under MIT. See LICENSE.lucide and https://lucide.dev/license. The original license text comes from the Lucide 1.66.0 tag at https://github.com/lucide-icons/lucide/blob/1.66.0/LICENSE. Hosts can include `bay_widgets::LUCIDE_LICENSE` in their notices.
