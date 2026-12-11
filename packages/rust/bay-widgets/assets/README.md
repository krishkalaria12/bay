Lucide vectors for GPUI icons on Windows and Linux. The app keeps SF Symbol names in saved state. These assets use the same mapping as the existing web renderer, including its composed icons.

`lucide-symbols.json` is a checked-in bundle of Lucide 1.66.0 vectors, keyed by the SF Symbol names saved state keeps. It changes only when that mapping changes.

The Rust renderer keeps the mapping's aliases, filled variants, skip-arrow names and the warning fallback for unmapped user choices. A new mapping needs no runtime downloads or host asset loader. AppKit continues drawing SF Symbols on macOS.

Lucide icons are copyright Lucide Icons and Contributors, licensed under ISC with inherited Feather icons under MIT. See LICENSE.lucide and https://lucide.dev/license. The original license text comes from the Lucide 1.66.0 tag at https://github.com/lucide-icons/lucide/blob/1.66.0/LICENSE. Hosts can include `bay_widgets::LUCIDE_LICENSE` in their notices.
