package org.kapelle.android

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.kapelle.android.model.Host
import org.kapelle.android.model.HostSession
import org.kapelle.android.model.HostState
import org.kapelle.android.model.Link
import org.kapelle.android.model.PairingLink
import org.kapelle.android.transport.AppKey
import org.kapelle.android.protocol.ItemBody
import org.kapelle.android.transport.Identity

/**
 * Against a real Kapelle host, only when given a fresh pairing link:
 * `./gradlew :app:testDebugUnitTest --tests '*LiveHostTest*' -PkapelleLink='kapelle://pair?...'`
 * With `-PkapelleSay=<text>` it also starts a thread in the first project
 * and waits for the agent's answer (an agent turn runs on the host).
 */
class LiveHostTest {
    private val link = System.getProperty("kapelle.link")?.takeIf { it.isNotBlank() }
    private val say = System.getProperty("kapelle.say")?.takeIf { it.isNotBlank() }
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    @After
    fun tearDown() = scope.cancel()

    private fun <T> waitFor(session: HostSession, what: String, millis: Long = 15_000, test: (HostState) -> T?): T = runBlocking {
        try {
            withTimeout(millis) { session.state.first { test(it) != null }.let { test(it)!! } }
        } catch (e: Exception) {
            throw AssertionError("Waited for $what; the link is ${session.state.value.link}", e)
        }
    }

    @Test
    fun pair_reconnect_and_be_refused_with_a_used_secret() {
        assumeTrue("No -PkapelleLink given", link != null)
        val pairing = PairingLink.parse(link!!).getOrThrow()
        val me = Identity(AppKey.generate(), "JVM live test", "android-test 0.1")
        var kept: Host? = null
        val session = HostSession(pairing.host, me, pairing.secret, scope, onPaired = { kept = it }).also { it.start() }
        val online = waitFor(session, "the welcome") { it.link as? Link.Online ?: (it.link as? Link.Refused)?.let { r -> throw AssertionError("Refused: ${r.reason}") } }
        println("Welcomed by ${online.hostName}, Kapelle ${online.version}")
        val synced = waitFor(session, "the sidebar and settings") { it.takeIf { s -> s.synced && s.settings != null } }
        println("Projects: ${synced.projects.map { it.title }}; threads: ${synced.threads.map { "${it.title} (${it.state})" }}")
        println("Default model: ${synced.settings!!.defaultModel}, ${synced.settings!!.defaultPermissionMode}")
        assertTrue(kept != null)

        if (say != null) {
            val project = synced.projects.firstOrNull { !it.scratch } ?: synced.projects.first()
            val thread = session.newThread(project.id)
            Thread.sleep(300)
            assertTrue(session.send(say!!))
            val answer = waitFor(session, "the agent's answer", millis = 180_000) { s ->
                s.chat?.items?.mapNotNull { it.body as? ItemBody.AssistantMessage }?.lastOrNull()?.takeIf { !it.streaming && it.text.isNotBlank() }
                    ?.takeIf { s.thread(thread)?.state != "working" }
            }
            println("The agent said: ${answer.text}")
            val items = session.state.value.chat!!.items
            println("Items: ${items.map { it.body.javaClass.simpleName }}")
            // One after another, whatever becomes of the connection: each is done once, in order.
            for (step in 1..60) {
                session.renameThread(thread, "step $step")
                Thread.sleep(50)
            }
            waitFor(session, "the last title", millis = 30_000) { s -> s.thread(thread)?.takeIf { it.title == "step 60" } }
            waitFor(session, "the link") { it.link as? Link.Online }
            session.settle(thread)
            waitFor(session, "the thread settled") { s -> s.thread(thread)?.takeIf { it.state == "settled" } }
        }
        session.stop()

        // Paired now: the same key gets in without a secret.
        val again = HostSession(kept!!, me, null, scope).also { it.start() }
        waitFor(again, "the welcome without a secret") { it.link as? Link.Online }
        again.stop()

        // The secret was good once: another key with it is refused.
        val stranger = HostSession(pairing.host, Identity(AppKey.generate(), "Stranger", "android-test 0.1"), pairing.secret, scope).also { it.start() }
        val refused = waitFor(stranger, "the refusal") { it.link as? Link.Refused }
        println("A used secret is refused: ${refused.reason}")
        assertEquals(false, stranger.state.value.synced)
    }
}
