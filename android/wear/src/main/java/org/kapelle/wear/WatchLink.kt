package org.kapelle.wear

import android.content.Context
import android.net.Uri
import android.util.Log
import com.google.android.gms.wearable.CapabilityClient
import com.google.android.gms.wearable.DataClient
import com.google.android.gms.wearable.DataEvent
import com.google.android.gms.wearable.DataItem
import com.google.android.gms.wearable.DataMapItem
import com.google.android.gms.wearable.PutDataRequest
import com.google.android.gms.wearable.Wearable
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.tasks.await
import kotlinx.coroutines.withTimeoutOrNull
import org.kapelle.wearlink.Done
import org.kapelle.wearlink.Paths
import org.kapelle.wearlink.ThreadLines
import org.kapelle.wearlink.WatchAction
import org.kapelle.wearlink.WatchLook
import org.kapelle.wearlink.WatchState
import org.kapelle.wearlink.WholePage
import org.kapelle.wearlink.read
import org.kapelle.wearlink.toBytes

/** How long the phone has to answer a request: it may have to connect to its computer first. */
const val REQUEST_MS = 20_000L

/** A request that takes this long is logged. */
const val SLOW_MS = 1_000L

/** The watch's side of the Wearable Data Layer: the phone's [WatchState], and requests to it. */
class WatchLink(context: Context) {
    private val data = Wearable.getDataClient(context)
    private val messages = Wearable.getMessageClient(context)
    private val capabilities = Wearable.getCapabilityClient(context)

    private val _state = MutableStateFlow<WatchState?>(null)
    /** What the phone last said; null until it has said anything. */
    val state: StateFlow<WatchState?> = _state.asStateFlow()

    private val listener = DataClient.OnDataChangedListener { events ->
        events.filter { it.type == DataEvent.TYPE_CHANGED && it.dataItem.uri.path == Paths.STATE }.forEach { take(it.dataItem) }
    }

    /** Follows the phone's changes until [stop]. */
    fun listen() {
        data.addListener(listener)
    }

    fun stop() {
        data.removeListener(listener)
    }

    /** What the phone said last, even while the watch app wasn't running. */
    suspend fun load() {
        try {
            val items = data.getDataItems(Uri.Builder().scheme(PutDataRequest.WEAR_URI_SCHEME).path(Paths.STATE).build()).await()
            try {
                items.forEach(::take)
            } finally {
                items.release()
            }
        } catch (e: Exception) {
            Log.w("Kapelle", "watch: the phone's state couldn't be read", e)
        }
    }

    private fun take(item: DataItem) {
        val bytes = DataMapItem.fromDataItem(item).dataMap.getByteArray(Paths.KEY_STATE) ?: return
        val read = runCatching { bytes.read<WatchState>() }.getOrNull() ?: return
        // Items from more than one phone: the newest wins.
        if (read.at >= (_state.value?.at ?: 0)) _state.value = read
    }

    /** What [lines] last brought: there at once when a thread is come back to. */
    var seen: ThreadLines? = null
        private set

    suspend fun lines(thread: String): ThreadLines =
        (request(Paths.THREAD, thread.toByteArray(Charsets.UTF_8))?.let { runCatching { it.read<ThreadLines>() }.getOrNull() }
            ?: ThreadLines(thread, problem = "The phone didn't answer.")).also { seen = it }

    suspend fun whole(look: WatchLook): WholePage =
        request(Paths.ITEM, look.toBytes())?.let { runCatching { it.read<WholePage>() }.getOrNull() }
            ?: WholePage(problem = "The phone didn't answer.")

    suspend fun act(action: WatchAction): Done =
        request(Paths.ACT, action.toBytes())?.let { runCatching { it.read<Done>() }.getOrNull() }
            ?: Done(false, "The phone didn't answer.")

    /** The phone's answer to `bytes` at `path`; null when there's no phone with the app, or no answer. */
    private suspend fun request(path: String, bytes: ByteArray): ByteArray? = try {
        withTimeoutOrNull(REQUEST_MS) {
            val start = System.nanoTime()
            val nodes = capabilities.getCapability(Paths.PHONE_CAPABILITY, CapabilityClient.FILTER_REACHABLE).await().nodes
            val found = (System.nanoTime() - start) / 1_000_000
            val phone = nodes.firstOrNull { it.isNearby } ?: nodes.firstOrNull() ?: return@withTimeoutOrNull null
            messages.sendRequest(phone.id, path, bytes).await().also {
                // A slow one says where its time went: finding the phone, or the phone's answer.
                val took = (System.nanoTime() - start) / 1_000_000
                if (took >= SLOW_MS) Log.i("Kapelle", "watch: $path took $took ms (the phone found in $found ms), ${it.size} bytes")
            }
        }
    } catch (e: CancellationException) {
        // The screen asking went away, or asks anew: not the phone's failing.
        throw e
    } catch (e: Exception) {
        Log.w("Kapelle", "watch: $path failed", e)
        null
    }
}
