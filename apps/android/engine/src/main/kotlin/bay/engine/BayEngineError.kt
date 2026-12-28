package bay.engine

/** An engine operation failed with this code and message. */
internal data class BayEngineError(val code: String, val message: String, val cause: Throwable? = null)
