package bay.engine

import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream

/** A tab keeps its ID when it moves. Its navigation state belongs to a single Chromium profile. */
internal object TabSessionState {
  private const val VERSION = 0x42415901 // BAY, version 1

  fun write(stream: OutputStream, profile: String, bytes: ByteArray) {
    DataOutputStream(stream).apply {
      writeInt(VERSION)
      writeUTF(profile)
      writeInt(bytes.size)
      write(bytes)
    }
  }

  /** Unscoped legacy sessions cannot prove ownership. The caller falls back to the tab's saved URL. */
  fun read(stream: InputStream, profile: String): ByteArray? {
    val input = DataInputStream(stream)
    return try {
      if (input.readInt() != VERSION || input.readUTF() != profile) return null
      val length = input.readInt()
      input.readBytes().takeIf { it.size == length && it.isNotEmpty() }
    } catch (_: IOException) {
      null
    }
  }
}
