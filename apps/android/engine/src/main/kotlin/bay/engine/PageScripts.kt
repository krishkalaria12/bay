package bay.engine

import android.content.Context
import org.json.JSONObject

/**
 * The page scripts Bay runs in pages: one copy of each, shared with iOS (packages/mobile-pagescripts, D13), bundled
 * as the asset `pagescripts.json`. A script that takes arguments reads them from `args`.
 */
enum class PageScript(val key: String) {
  CLEAR_SITE_DATA("clear-site-data"),
  CLOSE_READER("close-reader"),
  COMPARISON_LINKS("comparison-links"),
  FAVICON("favicon"),
  FIND_CLEAR("find-clear"),
  FORCE_DARK("force-dark"),
  HIDE_ELEMENTS("hide-elements"),
  IMAGE_BACKDROP("image-backdrop"),
  INSPECT("inspect"),
  KEEP_PREVIEW("keep-preview"),
  LINK_ACTIVATION("link-activation"),
  MARKDOWN("markdown"),
  MARKDOWN_DOCUMENT("markdown-document"),
  OPEN_READER("open-reader"),
  PAGE_COLOR("page-color"),
  PAGE_OUTLINE("page-outline"),
  PAGE_FONT("page-font"),
  PAGE_TWEAKS("page-tweaks"),
  PAUSE_MEDIA("pause-media"),
  PICK_PARENT("pick-parent"),
  PIP_MEDIA("pip-media"),
  READER_HIGHLIGHTS("reader-highlights"),
  SEEK_MEDIA("seek-media"),
  START_PICKER("start-picker"),
  STOP_PICKER("stop-picker"),
  TOGGLE_MEDIA("toggle-media"),
  UPDATE_READER("update-reader"),
  WATCH_ACTIVITY("watch-activity"),
  WATCH_IMAGES("watch-images"),
  DISCOVER_SITE("discover-site"),
  WATCH_READING("watch-reading"),
  WATCH_SELECTION("watch-selection"),
  WATCH_MEDIA("watch-media");

  /** The script's text, with `args` declared ahead of it as JSON when it takes arguments. */
  internal fun source(context: Context, args: Map<String, Any?>? = null): String = scriptSource(context, key, args)

  internal companion object {
    @Volatile private var table: JSONObject? = null

    fun sources(context: Context): JSONObject =
      table ?: synchronized(this) {
        table ?: JSONObject(context.assets.open("pagescripts.json").bufferedReader().use { it.readText() }).also { table = it }
      }
  }
}

/** Runs one of Bay's page scripts and answers with its result as JSON text (see `evaluate`). */
suspend fun BayEngineView.runScript(script: PageScript, args: Map<String, Any?>? = null): String = evaluate(script.source(context, args))

private enum class SharedScript(val key: String) {
  READABILITY("readability");
}

private fun preambles(key: String): List<SharedScript> = when (key) {
  PageScript.OPEN_READER.key, PageScript.MARKDOWN.key -> listOf(SharedScript.READABILITY)
  else -> emptyList()
}

private fun scriptSource(context: Context, key: String, args: Map<String, Any?>?): String {
  val sources = PageScript.sources(context)
  val body = sources.getString(key)
  require(body.isNotEmpty()) { "Empty script: $key" }
  val deps = preambles(key)
  val combined = if (deps.isEmpty()) body else buildString {
    for (dep in deps) {
      val shared = sources.getString(dep.key)
      require(shared.isNotEmpty()) { "Empty script: ${dep.key}" }
      append(shared)
      append('\n')
    }
    append(body)
  }
  if (args == null) return combined
  val json = checkNotNull(JSONObject(args).toString())
  return "const args = $json;\n$combined"
}

private enum class TypedScript(val key: String) {
  FIND("find"),
  FIND_STEP("find-step"),
  EDIT_ELEMENTS("edit-elements"),
  TRANSLATE_PAGE("translate-page");
}

private suspend fun BayEngineView.runTyped(script: TypedScript, args: Map<String, Any?>): String =
  evaluate(scriptSource(context, script.key, args))

suspend fun BayEngineView.findMatches(query: String, matchCase: Boolean, wholeWords: Boolean): String =
  runTyped(TypedScript.FIND, mapOf("query" to query, "matchCase" to matchCase, "wholeWords" to wholeWords))

enum class FindDirection { PREVIOUS, NEXT }

suspend fun BayEngineView.stepMatch(direction: FindDirection): String {
  val step = when (direction) {
    FindDirection.PREVIOUS -> -1
    FindDirection.NEXT -> 1
  }
  return runTyped(TypedScript.FIND_STEP, mapOf("step" to step))
}

sealed interface TranslationRequest {
  data class Probe(val id: String, val url: String, val hintOnly: Boolean) : TranslationRequest
  data class Batch(val id: String, val sequence: Int, val values: List<String>) : TranslationRequest
  data class Restore(val id: String) : TranslationRequest
}

suspend fun BayEngineView.translate(request: TranslationRequest): String = runTyped(TypedScript.TRANSLATE_PAGE,
  when (request) {
    is TranslationRequest.Probe -> mapOf("op" to "probe", "id" to request.id, "url" to request.url, "hintOnly" to request.hintOnly)
    is TranslationRequest.Batch -> mapOf("op" to "batch", "id" to request.id, "sequence" to request.sequence, "values" to request.values)
    is TranslationRequest.Restore -> mapOf("op" to "restore", "id" to request.id)
  }
)

sealed interface ElementEdit {
  enum class Axis { X, Y, WIDTH, HEIGHT }
  enum class Direction(val delta: Int) { DECREASE(-1), INCREASE(1) }
  data class Preview(val rule: String) : ElementEdit
  data class Step(val axis: Axis, val direction: Direction) : ElementEdit
  data object Clear : ElementEdit
  data object Begin : ElementEdit
  data object Save : ElementEdit
  data object Hide : ElementEdit
}

sealed interface ElementEditResult {
  data object Accepted : ElementEditResult
  data object Rejected : ElementEditResult
  data class Rule(val json: String) : ElementEditResult
}

suspend fun BayEngineView.editElement(edit: ElementEdit, selector: String, labels: List<String>): ElementEditResult {
  val args = when (edit) {
    is ElementEdit.Preview -> mapOf("op" to "preview", "rule" to edit.rule)
    is ElementEdit.Step -> mapOf("op" to edit.axis.name.lowercase(), "delta" to edit.direction.delta)
    ElementEdit.Clear -> mapOf("op" to "clear")
    ElementEdit.Begin -> mapOf("op" to "begin")
    ElementEdit.Save -> mapOf("op" to "save")
    ElementEdit.Hide -> mapOf("op" to "hide")
  }
  val result = runTyped(TypedScript.EDIT_ELEMENTS, args + mapOf("selector" to selector, "labels" to labels))
  return when {
    edit == ElementEdit.Hide || edit == ElementEdit.Save ->
      if (result.startsWith("{")) ElementEditResult.Rule(result) else ElementEditResult.Rejected
    result == "true" -> ElementEditResult.Accepted
    else -> ElementEditResult.Rejected
  }
}
