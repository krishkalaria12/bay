package bay.app.browser

import bay.core.ComparisonSource
import bay.core.comparisonExcerpt
import bay.core.comparisonRequest
import java.io.ByteArrayOutputStream
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Proxy
import java.net.Socket
import javax.net.ssl.SSLContext
import javax.net.ssl.SNIHostName
import javax.net.ssl.SSLSocket
import kotlin.coroutines.resume
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.asExecutor
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withTimeoutOrNull

/** No browser profile, redirects, proxy or cookies. Pin the vetted IP while checking the certificate against the site's name. */
internal suspend fun readComparisonSource(source: ComparisonSource): String? = withTimeoutOrNull(12_000) {
    suspendCancellableCoroutine<String?> { continuation ->
        val socket = Socket(Proxy.NO_PROXY)
        continuation.invokeOnCancellation { runCatching { socket.close() } }
        Dispatchers.IO.asExecutor().execute {
            val excerpt = runCatching {
                socket.use {
                    if (!continuation.isActive) return@use null
                    val addresses = InetAddress.getAllByName(source.host + ".")
                    val request = comparisonRequest(source, addresses.map { it.hostAddress.orEmpty() }, false) ?: return@use null
                    if (!continuation.isActive) return@use null
                    socket.soTimeout = 8000
                    socket.connect(InetSocketAddress(addresses.first(), 443), 8000)
                    val context = SSLContext.getInstance("TLS").apply { init(emptyArray(), null, null) }
                    val tls = context.socketFactory.createSocket(socket, source.host, 443, true) as SSLSocket
                    tls.use {
                        tls.sslParameters = tls.sslParameters.apply {
                            endpointIdentificationAlgorithm = "HTTPS"
                            serverNames = listOf(SNIHostName(source.host))
                            applicationProtocols = arrayOf("http/1.1")
                        }
                        tls.startHandshake()
                        if (continuation.isActive) {
                            tls.outputStream.write(request.request.toByteArray(Charsets.US_ASCII))
                            val bytes = ByteArrayOutputStream()
                            val buffer = ByteArray(32768)
                            val input = tls.inputStream
                            while (continuation.isActive) {
                                val count = input.read(buffer)
                                if (count < 0) return@runCatching comparisonExcerpt(bytes.toByteArray())
                                if (bytes.size() + count > request.byteLimit.toInt()) break
                                bytes.write(buffer, 0, count)
                            }
                        }
                        null
                    }
                }
            }.getOrNull()
            continuation.resume(excerpt)
        }
    }
}
