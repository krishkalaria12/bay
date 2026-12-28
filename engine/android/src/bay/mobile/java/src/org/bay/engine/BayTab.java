// Copyright 2026 Bay authors.
// Use of this source code is governed by a BSD-style license that can be found in the LICENSE file.

package org.bay.engine;

import android.app.Activity;
import android.graphics.Bitmap;
import android.os.Handler;
import android.os.Looper;
import android.view.View;

import androidx.annotation.Nullable;

import org.chromium.base.TerminationStatus;
import org.chromium.base.ThreadUtils;
import org.chromium.components.embedder_support.delegate.WebContentsDelegateAndroid;
import org.chromium.content_public.browser.GestureListenerManager;
import org.chromium.content_public.browser.GestureStateListener;
import org.chromium.content_public.browser.LoadUrlParams;
import org.chromium.content_public.browser.NavigationHandle;
import org.chromium.content_public.browser.RenderFrameHost;
import org.chromium.content_public.browser.WebContents;
import org.chromium.content_public.browser.WebContentsObserver;
import org.chromium.content_public.browser.navigation_controller.UserAgentOverrideOption;
import org.chromium.content_public.common.ContentUrlConstants;
import org.chromium.ui.base.PageTransition;
import org.chromium.url.GURL;
import org.jni_zero.CalledByNative;
import org.jni_zero.JNINamespace;
import org.jni_zero.NativeMethods;
import org.json.JSONException;
import org.json.JSONObject;

import java.util.HashMap;
import java.util.Map;

/**
 * One page: its WebContents, its Android view, and the page's questions for the person, which go to the {@link
 * BayTabClient} and come back through the {@code answer…} methods. UI thread only.
 */
@JNINamespace("bay")
public final class BayTab extends WebContentsDelegateAndroid {
    public static final int DIALOG_ALERT = 0;
    public static final int DIALOG_CONFIRM = 1;
    public static final int DIALOG_PROMPT = 2;

    public static final int PERMISSION_LOCATION = 0;
    public static final int PERMISSION_CAMERA = 1;
    public static final int PERMISSION_MICROPHONE = 2;
    public static final int PERMISSION_CAMERA_AND_MICROPHONE = 3;

    /** A page script that hasn't answered by then is rejected. */
    private static final long EVALUATION_TIMEOUT_MS = 10_000;

    /** The result of {@link #evaluate}. */
    public interface EvaluationCallback {
        /** The script's value as JSON text ({@code null} when it returned nothing). */
        void onResult(String json);

        void onError(String message);
    }

    /** The result of {@link #captureSnapshot}: the page's picture, or null when it has none to give. */
    public interface SnapshotCallback {
        void onSnapshot(@Nullable Bitmap bitmap);
    }

    private long mNativeTab;
    private final BayProfile mProfile;
    private final BayTabClient mClient;
    private final WebContents mWebContents;
    private final BayTabView mView;
    private final WebContentsObserver mObserver;
    private final GestureStateListener mScrollListener;
    private final Handler mHandler = new Handler(Looper.getMainLooper());
    private final Map<String, EvaluationCallback> mEvaluations = new HashMap<>();
    private int mNextEvaluation;
    private final Map<Integer, SnapshotCallback> mSnapshots = new HashMap<>();
    private int mNextSnapshot;
    private boolean mDesktopMode;
    private boolean mFullscreen;
    private float mLastScrollOffset;
    private int mBottomControlsHeight;
    private int mBottomControlsMinHeight;

    public BayTab(Activity activity, BayProfile profile, BayTabClient client) {
        ThreadUtils.assertOnUiThread();
        mProfile = profile;
        mClient = client;
        mNativeTab = BayTabJni.get().create(this, profile.nativePointer());
        mWebContents = (WebContents) BayTabJni.get().getWebContents(mNativeTab);
        mView =
                new BayTabView(
                        activity,
                        mWebContents,
                        BayEngine.windowFor(activity),
                        BayEngine.getVersion(),
                        offset -> mClient.onBottomControlsChanged(offset));
        BayTabJni.get().initializeAutofill(mNativeTab);
        mObserver = new Observer(mWebContents);
        mScrollListener =
                new GestureStateListener() {
                    @Override
                    public void onScrollOffsetOrExtentChanged(int scrollOffsetY, int scrollExtentY) {
                        float density = mView.getResources().getDisplayMetrics().density;
                        float offset = Math.max(0, scrollOffsetY / density);
                        mClient.onScroll(offset, offset - mLastScrollOffset);
                        mLastScrollOffset = offset;
                    }
                };
        GestureListenerManager gestures = GestureListenerManager.fromWebContents(mWebContents);
        if (gestures != null) gestures.addListener(mScrollListener);
        profile.addTab(this);
    }

    public View getView() {
        return mView;
    }

    public WebContents getWebContents() {
        return mWebContents;
    }

    public BayProfile getProfile() {
        return mProfile;
    }

    public boolean isDestroyed() {
        return mNativeTab == 0;
    }

    // Navigation -------------------------------------------------------------------------------------------------

    /** Loads an address the person typed or chose. */
    public void loadUrl(String url) {
        LoadUrlParams params = new LoadUrlParams(url, PageTransition.TYPED);
        params.setOverrideUserAgent(
                mDesktopMode ? UserAgentOverrideOption.TRUE : UserAgentOverrideOption.FALSE);
        mWebContents.getNavigationController().loadUrl(params);
    }

    /**
     * Desktop site (B12): the site is asked again as Chrome on a Mac, so it answers with its desktop layout.
     * Changing it reloads the page; the page's links and history keep the choice.
     */
    public void setDesktopMode(boolean desktop) {
        if (mDesktopMode == desktop) return;
        mDesktopMode = desktop;
        if (mNativeTab != 0) BayTabJni.get().setDesktopMode(mNativeTab, desktop);
        mWebContents
                .getNavigationController()
                .setUseDesktopUserAgent(
                        desktop, /* reloadOnChange= */ !getUrl().isEmpty(), /* skipOnInitialNavigation= */ false);
    }

    /**
     * Force dark: the engine darkens a page that has no dark look of its own, at once and for the pages after it, until
     * it's turned off. A page with its own dark look is left as it is.
     */
    public void setForceDark(boolean dark) {
        if (mNativeTab != 0) BayTabJni.get().setForceDark(mNativeTab, dark);
    }

    /**
     * The look the person prefers, as pages read it (`prefers-color-scheme`): dark when the app is dark. A page with a
     * dark look of its own shows it at once; light until set.
     */
    public void setPrefersDark(boolean dark) {
        if (mNativeTab != 0) BayTabJni.get().setPrefersDark(mNativeTab, dark);
    }

    /**
     * How much of the page's bottom the app's bar covers, in physical pixels (0 for none), as Chrome's bottom toolbar
     * does. The page keeps its size: as the bar shows, the compositor lifts what the page pins to its bottom above it and
     * lets the last of the page scroll clear of it; scrolling down slides the bar away with the page, and scrolling up
     * brings it back ({@link BayTabClient#onBottomControlsChanged} says where it is). Nothing is laid out again.
     */
    public void setBottomControlsHeight(int height) {
        if (mBottomControlsHeight == height) return;
        mBottomControlsHeight = height;
        mWebContents.notifyBrowserControlsHeightChanged();
    }

    /**
     * How much of the bar stays when the page scrolls it away, in physical pixels (0, the default, for none): the app's
     * bar shrinks to a pill instead of leaving. The page keeps that much room at its bottom throughout, so what it pins
     * there rests above the pill, and the bar's offset ({@link BayTabClient#onBottomControlsChanged}) goes only as far
     * as the height less this.
     */
    public void setBottomControlsMinHeight(int height) {
        if (mBottomControlsMinHeight == height) return;
        mBottomControlsMinHeight = height;
        mWebContents.notifyBrowserControlsHeightChanged();
    }

    /** Brings the bar back, as a new page does. */
    public void showBrowserControls(boolean animate) {
        if (mNativeTab != 0) BayTabJni.get().showBrowserControls(mNativeTab, animate);
    }

    /** The back/forward history with each page's scroll position and form text, or null with nothing to keep. */
    public @Nullable String saveState() {
        return mNativeTab == 0 ? null : BayTabJni.get().saveState(mNativeTab);
    }

    /** Puts a {@link #saveState} back, before the tab's first load, and loads its current page. */
    public boolean restoreState(String state) {
        return mNativeTab != 0 && BayTabJni.get().restoreState(mNativeTab, state);
    }

    /** A picture of the page as it is on screen, at most {@code maxWidth} pixels wide. */
    public void captureSnapshot(int maxWidth, SnapshotCallback callback) {
        if (mNativeTab == 0) {
            callback.onSnapshot(null);
            return;
        }
        int id = ++mNextSnapshot;
        mSnapshots.put(id, callback);
        BayTabJni.get().captureSnapshot(mNativeTab, id, maxWidth);
    }

    @CalledByNative
    private void onSnapshot(int requestId, @Nullable Bitmap bitmap) {
        SnapshotCallback callback = mSnapshots.remove(requestId);
        if (callback != null) callback.onSnapshot(bitmap);
    }

    @CalledByNative
    private boolean canDownload() {
        return mClient.canDownload();
    }

    /** Downloads {@code url} as this page would load it, with its cookies ({@link BayDownloads}). */
    public void download(String url) {
        if (mNativeTab != 0) BayTabJni.get().download(mNativeTab, url);
    }

    public void goBack() {
        if (mWebContents.getNavigationController().canGoBack()) mWebContents.getNavigationController().goBack();
    }

    public void goForward() {
        if (mWebContents.getNavigationController().canGoForward()) {
            mWebContents.getNavigationController().goForward();
        }
    }

    public void reload() {
        mWebContents.getNavigationController().reload(/* checkForRepost= */ false);
    }

    public void stop() {
        mWebContents.stop();
    }

    public String getUrl() {
        GURL url = mWebContents.getVisibleUrl();
        return url.isEmpty() || url.getSpec().equals(ContentUrlConstants.ABOUT_BLANK_DISPLAY_URL) ? "" : url.getSpec();
    }

    public String getTitle() {
        return mWebContents.getTitle();
    }

    public float getProgress() {
        return mWebContents.getLoadProgress();
    }

    public boolean isLoading() {
        return mWebContents.isLoading();
    }

    public boolean canGoBack() {
        return mWebContents.getNavigationController().canGoBack();
    }

    public boolean canGoForward() {
        return mWebContents.getNavigationController().canGoForward();
    }

    /**
     * The tab is the one on screen: its page takes the window's compositor from the tab that had it (one compositor
     * draws a window, see BayTabView).
     */
    public void showPage() {
        ThreadUtils.assertOnUiThread();
        if (mNativeTab == 0) return;
        mView.showPage();
    }

    /** A hidden tab keeps its page but stops drawing it; a playing one keeps playing. */
    public void setVisible(boolean visible) {
        mView.setPageVisible(visible);
    }

    // Page tools -------------------------------------------------------------------------------------------------

    /**
     * Runs {@code body} (the body of an async function) in Bay's isolated world of the main frame, where the page's
     * own scripts can't see it. Inside, {@code post(message)} reaches {@link BayTabClient#onPageMessage}. The result
     * belongs to this page: a navigation before it answers rejects it.
     */
    public void evaluate(String body, EvaluationCallback callback) {
        if (mNativeTab == 0) {
            callback.onError("The page is closed.");
            return;
        }
        String id = Integer.toString(++mNextEvaluation);
        String script =
                "(() => {\n"
                        + "const __bayPost = (payload) => __bayPage.postMessage(JSON.stringify(payload));\n"
                        + "const post = (message) => __bayPost({ kind: \"message\", message });\n"
                        + "(async () => {\n"
                        + body
                        + "\n})().then(\n"
                        + "(value) => __bayPost({ kind: \"result\", id: \""
                        + id
                        + "\", value: value === undefined ? null : value }),\n"
                        + "(error) => __bayPost({ kind: \"error\", id: \""
                        + id
                        + "\", message: String((error && error.message) || error) }));\n"
                        + "})();";
        if (!BayTabJni.get().evaluateInPageTools(mNativeTab, script)) {
            callback.onError("The page hasn't loaded.");
            return;
        }
        mEvaluations.put(id, callback);
        mHandler.postDelayed(() -> rejectEvaluation(id, "The page didn't answer."), EVALUATION_TIMEOUT_MS);
    }

    private void rejectEvaluation(String id, String message) {
        EvaluationCallback callback = mEvaluations.remove(id);
        if (callback != null) callback.onError(message);
    }

    private void rejectEvaluations(String message) {
        Map<String, EvaluationCallback> pending = new HashMap<>(mEvaluations);
        mEvaluations.clear();
        for (EvaluationCallback callback : pending.values()) callback.onError(message);
    }

    @CalledByNative
    private void onPageToolsMessage(String text) {
        JSONObject payload;
        try {
            payload = new JSONObject(text);
        } catch (JSONException e) {
            return;
        }
        switch (payload.optString("kind")) {
            case "message":
                Object message = payload.opt("message");
                mClient.onPageMessage(json(message));
                break;
            case "result":
                {
                    EvaluationCallback callback = mEvaluations.remove(payload.optString("id"));
                    Object value = payload.opt("value");
                    if (callback != null) callback.onResult(json(value));
                    break;
                }
            case "error":
                rejectEvaluation(payload.optString("id"), payload.optString("message"));
                break;
            default:
                break;
        }
    }

    /** A value out of a parsed payload, as JSON text again: a string keeps its quotes. */
    private static String json(@Nullable Object value) {
        if (value instanceof String) return JSONObject.quote((String) value);
        return value == null ? "null" : value.toString();
    }

    // Requests from the page -------------------------------------------------------------------------------------

    public void answerPermission(int requestId, boolean granted) {
        if (mNativeTab != 0) BayTabJni.get().answerPermission(mNativeTab, requestId, granted);
    }

    public void answerDialog(int requestId, boolean accepted, String text) {
        if (mNativeTab != 0) BayTabJni.get().answerDialog(mNativeTab, requestId, accepted, text);
    }

    public void answerHttpAuth(int requestId, boolean accepted, String username, String password) {
        if (mNativeTab != 0) {
            BayTabJni.get().answerHttpAuth(mNativeTab, requestId, accepted, username, password);
        }
    }

    /** {@code filesJson}: {@code [{"uri": "content://…", "name": "photo.jpg"}, …]}; an empty list cancels. */
    public void answerFileChooser(int requestId, String filesJson) {
        if (mNativeTab != 0) BayTabJni.get().answerFileChooser(mNativeTab, requestId, filesJson);
    }

    @CalledByNative
    private void requestPermission(int requestId, int kind, String origin) {
        mClient.onPermissionRequest(requestId, kind, origin);
    }

    @CalledByNative
    private void showJavaScriptDialog(
            int requestId, int type, String message, String defaultText, String url) {
        mClient.onJavaScriptDialog(requestId, type, message, defaultText, url);
    }

    @CalledByNative
    private void showHttpAuth(int requestId, String host, String realm) {
        mClient.onHttpAuth(requestId, host, realm);
    }

    @CalledByNative
    private void showFileChooser(int requestId, String acceptTypes, boolean multiple, boolean capture) {
        mClient.onFileChooser(requestId, acceptTypes, multiple, capture);
    }

    @CalledByNative
    private void onNewWindow(String url, boolean userGesture) {
        mClient.onNewWindow(url, userGesture);
    }

    @CalledByNative
    private void onExternalUrl(String url, boolean userGesture) {
        mClient.onExternalUrl(url, userGesture);
    }

    @CalledByNative
    private boolean openAppLink(String url) {
        return mClient.onAppLink(url);
    }

    @CalledByNative
    private void onBlockedCount(int count) {
        mClient.onBlockedCount(count);
    }

    /** Native coordinates are CSS pixels in the view; the client gets fractions of the view's size. */
    @CalledByNative
    private void onContextMenu(String linkUrl, String linkText, String imageUrl, int x, int y) {
        float density = mView.getResources().getDisplayMetrics().density;
        float width = Math.max(1, mView.getWidth());
        float height = Math.max(1, mView.getHeight());
        mClient.onContextMenu(
                linkUrl,
                linkText,
                imageUrl,
                Math.min(1f, Math.max(0f, x * density / width)),
                Math.min(1f, Math.max(0f, y * density / height)));
    }

    @CalledByNative
    private void onRequestsCancelled() {
        mClient.onRequestsCancelled();
    }

    // WebContentsDelegateAndroid ---------------------------------------------------------------------------------

    @Override
    public void navigationStateChanged(int flags) {
        mClient.onNavigationStateChanged();
    }

    @Override
    public void loadingStateChanged(boolean shouldShowLoadingUi) {
        mClient.onNavigationStateChanged();
    }

    @Override
    public void enterFullscreenModeForTab(
            RenderFrameHost renderFrameHost,
            boolean prefersNavigationBar,
            boolean prefersStatusBar,
            long displayId) {
        mFullscreen = true;
        mClient.onFullscreenChanged(true);
    }

    @Override
    public void exitFullscreenModeForTab() {
        mFullscreen = false;
        mClient.onFullscreenChanged(false);
    }

    @Override
    public boolean isFullscreenForTabOrPending() {
        return mFullscreen;
    }

    @Override
    public int getBottomControlsHeight() {
        return mBottomControlsHeight;
    }

    @Override
    public int getBottomControlsMinHeight() {
        return Math.min(mBottomControlsMinHeight, mBottomControlsHeight);
    }

    @Override
    public boolean shouldAnimateBrowserControlsHeightChanges() {
        return true;
    }

    /**
     * The bar never resizes the page: Blink keeps the page's size and the compositor makes room for the bar as it
     * shows, so a page isn't laid out again as the bar comes and goes.
     */
    @Override
    public boolean controlsResizeView() {
        return false;
    }

    /** Leaves a page's fullscreen video (the app's Back button). */
    public void exitFullscreen() {
        if (mFullscreen) mWebContents.exitFullscreen();
    }

    // Lifetime ---------------------------------------------------------------------------------------------------

    public void destroy() {
        ThreadUtils.assertOnUiThread();
        if (mNativeTab == 0) return;
        rejectEvaluations("The page closed before the script finished.");
        Map<Integer, SnapshotCallback> snapshots = new HashMap<>(mSnapshots);
        mSnapshots.clear();
        for (SnapshotCallback callback : snapshots.values()) callback.onSnapshot(null);
        mHandler.removeCallbacksAndMessages(null);
        GestureListenerManager gestures = GestureListenerManager.fromWebContents(mWebContents);
        if (gestures != null) gestures.removeListener(mScrollListener);
        mObserver.observe(null);
        mView.destroy();
        BayTabJni.get().destroy(mNativeTab);
        mNativeTab = 0;
        mProfile.removeTab(this);
    }

    private final class Observer extends WebContentsObserver {
        Observer(WebContents webContents) {
            super(webContents);
        }

        @Override
        public void didStartNavigationInPrimaryMainFrame(NavigationHandle navigation) {
            mClient.onNavigationStateChanged();
        }

        @Override
        public void didFinishNavigationInPrimaryMainFrame(NavigationHandle navigation) {
            if (navigation.isDownload()) {
                if (canDownload()) {
                    mClient.onDownloadStarted(navigation.getUrl().getSpec(), getUrl().isEmpty());
                }
            } else if (navigation.isErrorPage()) {
                String description = navigation.errorDescription();
                String code = description == null ? "ERR_FAILED" : description.replace("net::", "");
                mClient.onMainFrameError(navigation.getUrl().getSpec(), code, description == null ? "" : description);
            }
            if (navigation.hasCommitted() && !navigation.isSameDocument()) {
                // Page tools' answers belong to the document that ran them.
                rejectEvaluations("The page changed before the script finished.");
                mLastScrollOffset = 0;
                // A new page starts with the bar showing, as in Chrome.
                showBrowserControls(true);
            }
            mClient.onNavigationStateChanged();
        }

        @Override
        public void loadProgressChanged(float progress) {
            mClient.onNavigationStateChanged();
        }

        @Override
        public void titleWasSet(String title) {
            mClient.onNavigationStateChanged();
        }

        @Override
        public void primaryMainFrameRenderProcessGone(int terminationStatus) {
            rejectEvaluations("The page's process ended.");
            // Killed, out of memory or evicted: the system reclaimed it. Anything else is a crash. (Android has no
            // PROCESS_WAS_KILLED_BY_OOM; that one is ChromeOS's.)
            mClient.onRendererGone(
                    terminationStatus != TerminationStatus.PROCESS_WAS_KILLED
                            && terminationStatus != TerminationStatus.OOM
                            && terminationStatus != TerminationStatus.OOM_PROTECTED
                            && terminationStatus != TerminationStatus.EVICTED_FOR_MEMORY);
        }
    }

    @NativeMethods
    interface Natives {
        long create(Object tab, long profilePtr);

        Object getWebContents(long tabPtr);

        void destroy(long tabPtr);

        boolean evaluateInPageTools(long tabPtr, String script);

        void answerPermission(long tabPtr, int requestId, boolean granted);

        void answerDialog(long tabPtr, int requestId, boolean accepted, String text);

        void answerHttpAuth(
                long tabPtr, int requestId, boolean accepted, String username, String password);

        void answerFileChooser(long tabPtr, int requestId, String filesJson);

        String saveState(long tabPtr);

        boolean restoreState(long tabPtr, String state);

        void captureSnapshot(long tabPtr, int requestId, int maxWidth);

        void download(long tabPtr, String url);

        void initializeAutofill(long tabPtr);

        void setDesktopMode(long tabPtr, boolean desktop);

        void setForceDark(long tabPtr, boolean dark);

        void setPrefersDark(long tabPtr, boolean dark);

        void showBrowserControls(long tabPtr, boolean animate);
    }
}
