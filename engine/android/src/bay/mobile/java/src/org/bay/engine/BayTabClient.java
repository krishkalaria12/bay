// Copyright 2026 Bay authors.
// Use of this source code is governed by a BSD-style license that can be found in the LICENSE file.

package org.bay.engine;

/**
 * What a {@link BayTab} tells the app, on the UI thread. Requests carry an id: answer each with the matching {@code
 * answer…} call on the tab. {@link #onRequestsCancelled} means every open request was answered as declined (its page
 * went away), so the app should close whatever it shows for them.
 */
public interface BayTabClient {
    /** URL, title, progress, loading or back/forward changed: read them from the tab. */
    void onNavigationStateChanged();

    /** The main frame failed to load. {@code code} is Chromium's net error name, such as {@code ERR_NAME_NOT_RESOLVED}. */
    void onMainFrameError(String url, String code, String description);

    /** Checked against the requesting page before Chromium creates a download. */
    default boolean canDownload() {
        return true;
    }

    /** A navigation became a download ({@link BayDownloads} follows it). {@code blank}: the tab had no page before. */
    void onDownloadStarted(String url, boolean blank);

    /** A page tool's {@code post(message)}, as JSON text. */
    void onPageMessage(String json);

    /** A new window the page opened ({@code target=_blank}, {@code window.open}), for a new tab in the same session. */
    void onNewWindow(String url, boolean userGesture);

    /** {@code type}: {@link BayTab#DIALOG_ALERT}, {@link BayTab#DIALOG_CONFIRM} or {@link BayTab#DIALOG_PROMPT}. */
    void onJavaScriptDialog(int requestId, int type, String message, String defaultText, String url);

    /** The server asks for a username and password. */
    void onHttpAuth(int requestId, String host, String realm);

    /** {@code kind}: one of {@link BayTab}'s {@code PERMISSION_…} values. The app also asks Android before granting. */
    void onPermissionRequest(int requestId, int kind, String origin);

    /** An {@code <input type=file>}. {@code acceptTypes} is the comma-separated accept list. */
    void onFileChooser(int requestId, String acceptTypes, boolean multiple, boolean capture);

    /**
     * A long press on a link or an image: {@code linkUrl} or {@code imageUrl} is empty when it isn't one. {@code x} and
     * {@code y} are where, as fractions of the tab's view.
     */
    void onContextMenu(String linkUrl, String linkText, String imageUrl, float x, float y);

    /** A link to another app (tel:, mailto:, intent:, an app's scheme). The page stays where it is. */
    void onExternalUrl(String url, boolean userGesture);

    /**
     * A link the person tapped in the page, to another site (C19). Return true when the app opened it in another app
     * that claims it (Android's verified app links), which stops the tab's navigation; false loads it in the tab.
     */
    boolean onAppLink(String url);

    /** How many requests the content blocker stopped on the current page (C18); 0 as each new page commits. */
    void onBlockedCount(int count);

    void onRequestsCancelled();

    void onFullscreenChanged(boolean fullscreen);

    /** The page's renderer process ended. {@code crashed} is false when the system reclaimed it for memory. */
    void onRendererGone(boolean crashed);

    /** Vertical scroll, in CSS pixels. */
    void onScroll(float offsetY, float deltaY);

    /**
     * Where the bar ({@link BayTab#setBottomControlsHeight}) is, in physical pixels below its place: 0 when it shows in
     * full, its height when it has scrolled away. Called each frame it moves, in step with the page.
     */
    default void onBottomControlsChanged(int offset) {}
}
