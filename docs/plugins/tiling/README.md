# Tiling shell

Install this folder as a local plugin. Open two web tabs in a public window and run **Tile This Window**. The command keeps the active split or creates one with a compatible tab in the same space. Use **Stack** and **Side by side** to rearrange the live views. **Restore browser** removes the custom layout and leaves the browser split intact.

Run the command in a second public window in the same profile to give that window its own layout. Each window retains its own panes when focus changes. Commands and button actions act on the focused window. A closed or moved tab, a changed split, a browser prompt or a page crash can also return the window to the stock layout. Run the command again after changing the selection.

**Tile With Reference Page** places a sandboxed frame next to the selected page or two-pane split. The frame uses the granted HTTPS origin and blocks top navigation, popup windows and form submission. A site can refuse framing. A page can still load its own subresources. Closing the layout or its window destroys the frame.

A root can present up to three distinct surfaces. Each live tab must belong to the focused window and profile. Include the active tab and every member of its split exactly once. Use rows and columns around pages. A virtual list cannot own a page.
