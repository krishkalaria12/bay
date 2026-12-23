# `bay browse` Reference

All `bay browse` subcommands share global flags: `--session NAME`, `--tab TARGET_ID`, `--timeout SECS`, `--json`, `--data-dir DIR`.

## Navigation & Sessions

```sh
bay browse status
bay browse tabs
bay browse here
bay browse clone
bay browse open https://example.com --lean --instant-motion --viewport 1280x800
bay browse goto https://example.com
bay browse back
bay browse forward
bay browse reload
bay browse close --all-owned
bay browse stop
```

## Snapshots & Discovery

```sh
bay browse snapshot -i
bay browse snapshot -i -c -d 4 --fold
bay browse snapshot -i --all --full
bay browse snapshot --find "Submit"
bay browse snapshot -i --with-screenshot /tmp/snap.png
bay browse find "Continue"
bay browse diff
```

## Locators & Confirmed Actions

Unified locators work everywhere: `@eN`, CSS selectors, `text=...`, `role=button[name="..."]`, `:has-text(...)`, `>> nth=N`, chained `>>`, `xpath=...`, `label=...`, `placeholder=...`, `testid=...`, and plain field labels.

```sh
bay browse click @e5
bay browse click 'role=button[name="Save"]' --humanize
bay browse fill "Email" "user@example.com"
bay browse select "Plan" "Pro"
bay browse check @e8
bay browse uncheck @e8
bay browse fill-otp 123456
bay browse edit-cell @e14 "42"
bay browse drag @e3 @e9
bay browse press Enter
bay browse scroll --dy 600
bay browse wait '#results'
```

## High-Throughput Reads, Batches, Flows & Diagnostics

```sh
bay browse batch '[{"cmd":"fill","params":{"selector":"@e1","value":"Ana"}},{"cmd":"click","params":{"selector":"@e2"}}]'
bay browse read --fast
bay browse read --scroll
bay browse read --data
bay browse read-urls https://example.com/1 https://example.com/2
bay browse query 'article.card'
bay browse form
bay browse links
bay browse flow list
bay browse console
bay browse errors
bay browse issues
bay browse vitals
bay browse perf
bay browse a11y
bay browse network requests
bay browse pdf /tmp/page.pdf
bay browse tools
bay browse script 'page.title()'
```
