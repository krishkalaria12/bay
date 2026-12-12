# Browser state and actions

A v2 plugin reads the focused public main window through `await bay.browser.snapshot()`.
Declare `browser.read` to obtain the snapshot and `browser.mutate` to make changes.
For access limited to the current public window and its active profile, use these entries in
the manifest's `capabilities` array.

```json
[
  {"kind":"browser.read","scope":{"type":"browser","profile":"current","window":"current","private":false}},
  {"kind":"browser.mutate","scope":{"type":"browser","profile":"current","window":"current","private":false}}
]
```

The snapshot contains `window` with `id`, `spaceId` and nullable `activeTabId`, the current
`profile.id`, and arrays of `spaces`, `tabs`, `groups` and `splits`. A space is a workspace.
Multiple spaces can share a sign-in profile. A tab belongs to the window that owns its
page, even when several windows display the same sidebar list. The snapshot excludes
private windows, Little Bay, peeks, live items, internal pages, local files, and groups
or splits with hidden members. Only HTTP, HTTPS and empty new tabs appear. Snapshots
over 120 KiB fail instead of returning a partial layout.

The following command puts the first two unpinned tabs of the current space side by side.
Declare the command in the manifest and run it from Bay.

```js
bay.commands.on("compare", async () => {
  const { window, profile, tabs } = await bay.browser.snapshot();
  const pair = tabs.filter(t => !t.pinned && t.spaceId === window.spaceId).slice(0, 2);
  if (pair.length !== 2) return;
  return bay.browser.mutate({
    windowId: window.id,
    profileId: profile.id,
    action: "split",
    tabIds: pair.map(t => t.id),
    orientation: "horizontal",
    sizes: [0.4, 0.6],
  });
});
```

Every mutation requires the snapshot's `windowId` and `profileId` as shown above.
Mutations run only during a user-initiated invocation, such as a command the person chose.
The result is `{ id }` for the affected object. Each running instance is bound to the window and
profile focused at startup. If focus changes, return to the original window and profile or
reload the plugin in the new one. Read another snapshot before retrying a stale operation. The host rejects unknown fields,
duplicate layout members, stale targets and mixed-space layouts before changing state.

| Action | Other fields | Behavior |
| --- | --- | --- |
| `open` | `url`, optional `background` | Open an HTTP or HTTPS tab in the current space. |
| `navigate` | `tabId`, `url` | Navigate an existing tab. Both navigation actions reject embedded credentials. |
| `activate` | `tabId` | Show this tab in its space. |
| `close` | `tabId` | Follow normal tab close behavior, including unloading pinned pages. Refuse if closing would close the window. |
| `pin` | `tabId`, boolean `pinned` | Set or clear the Essential tile. |
| `move` | `tabId`, integer `index` | Reorder within this space's visible section, zero-based, subject to Bay's pin ordering. |
| `moveToSpace` | `tabId`, `spaceId` | Move the tab to another space sharing this profile and show it. |
| `group` | `tabIds`, optional `name` | Group 2–100 distinct unpinned pages in the supplied order. |
| `ungroup` | `groupId` | Dissolve a visible group while retaining its pages. |
| `split` | `tabIds`, `orientation`, optional `sizes` | Use 2–3 tabs, horizontal or vertical. Give each pane a fraction of at least 0.05, totaling 1. |
| `unsplit` | `splitId` | Separate panes without closing the tabs. |
| `switchSpace` | `spaceId` | Switch within the current profile if the target page belongs to this window. |
| `createProfile` | `name` | Create a fresh independent space and profile without switching focus or gaining access to it. |
| `createSpace` | `name` | Create a workspace sharing this profile's sign-ins. |
| `renameSpace` | `spaceId`, `name` | Change a workspace's display name within this profile. |

Use names of 1–100 characters without control characters. The browser state API does
not expose page contents, cookies, other profiles' data, or profile deletion. Page
automation requires its own `page.control` grant and can read authenticated content
and perform actions with that page's access.
