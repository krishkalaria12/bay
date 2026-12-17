package bay.engine

import java.security.MessageDigest

/**
 * Compatibility for engines which report an attachment on the originating tab and then, asynchronously,
 * a global download with no source ID. Each refusal is single-use. No view or cleartext URL survives dismissal.
 * Engines with BayTabClient.canDownload reject previews before a download exists.
 */
internal class PreviewDownloadRefusals {
  class Entry(val address: ByteArray, val profile: String, val isPrivate: Boolean)
  private val pending = mutableListOf<Entry>()

  private fun fingerprint(url: String) =
    MessageDigest.getInstance("SHA-256").digest(url.substringBefore('#').toByteArray())

  fun record(url: String, profile: String, isPrivate: Boolean) =
    Entry(fingerprint(url), profile, isPrivate).also(pending::add)

  fun forget(entry: Entry) = pending.remove(entry)

  fun consume(url: String, profile: String, isPrivate: Boolean): Boolean {
    if (pending.isEmpty()) return false
    val address = fingerprint(url)
    val match = pending.firstOrNull {
      isPrivate == it.isPrivate && (profile.isEmpty() || isPrivate || it.profile == profile) &&
        it.address.contentEquals(address)
    } ?: return false
    return forget(match)
  }
}
