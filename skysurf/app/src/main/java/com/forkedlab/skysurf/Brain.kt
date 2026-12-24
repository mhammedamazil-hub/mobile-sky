package com.forkedlab.skysurf

import com.forkedlab.skysurf.core.LineBuffer
import org.json.JSONArray
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder

class BrainError(message: String) : Exception(message)

/**
 * Talks to Google's Gemini API with streaming (SSE). Plain HTTP on purpose: no extra libraries to load at start,
 * and a line can be acted on the moment it arrives.
 */
class Brain(private val config: Config) {
    @Volatile private var live: HttpURLConnection? = null
    @Volatile var cancelled = false; private set

    class Reply(val text: String, val stop: String, val cached: Long, val input: Long, val output: Long, val written: Long = 0)

    fun begin() { cancelled = false }
    fun cancel() {
        cancelled = true
        val c = live
        Thread { runCatching { c?.disconnect() } }.start()
    }

    /** Opens the connection while the person is still talking, so the first request doesn't pay for the handshake. */
    fun warmUp() = Thread {
        runCatching {
            (URL("https://generativelanguage.googleapis.com/").openConnection() as HttpURLConnection).run {
                requestMethod = "HEAD"; connectTimeout = 3000; readTimeout = 3000
                responseCode
                (errorStream ?: inputStream)?.use { it.readBytes() }
            }
        }
    }.start()

    private class Silent(e: Exception) : Exception(e)

    /** An answer normally starts within about a second. If nothing at all comes back, the connection is stuck, so ask once more on a new one. */
    fun ask(system: String, messages: JSONArray, onFirstText: () -> Unit, onLine: (String) -> Unit): Reply =
        try { once(system, messages, onFirstText, onLine, 6000) } catch (_: Silent) {
            try { once(system, messages, onFirstText, onLine, 12000) } catch (e: Silent) { throw BrainError("No connection to Gemini (${e.cause?.javaClass?.simpleName}).") }
        }

    private fun once(system: String, messages: JSONArray, onFirstText: () -> Unit, onLine: (String) -> Unit, patience: Int): Reply {
        var answered = false
        val key = config.apiKey
        if (key.isEmpty()) throw BrainError("Add your Gemini API key in the app first.")
        val model = config.model
        val body = JSONObject()
            .put("systemInstruction", JSONObject().put("parts", JSONArray().put(JSONObject().put("text", system))))
            // Speed first: thinking off so every word is an action, not a thought.
            .put("generationConfig", JSONObject()
                .put("maxOutputTokens", 4096)
                .put("thinkingConfig", JSONObject().put("thinkingBudget", 0)))
            .put("contents", toContents(messages))
        val url = "https://generativelanguage.googleapis.com/v1beta/models/" +
            URLEncoder.encode(model, "UTF-8") + ":streamGenerateContent?alt=sse&key=" + URLEncoder.encode(key, "UTF-8")
        val c = URL(url).openConnection() as HttpURLConnection
        live = c
        try {
            if (cancelled) throw BrainError("cancelled")
            c.requestMethod = "POST"; c.doOutput = true
            c.connectTimeout = 4000; c.readTimeout = patience
            c.setRequestProperty("content-type", "application/json")
            val bytes = body.toString().toByteArray()
            c.setFixedLengthStreamingMode(bytes.size)
            c.outputStream.use { it.write(bytes) }
            val code = c.responseCode; answered = true
            if (code != 200) {
                val e = c.errorStream?.bufferedReader()?.use { it.readText() }.orEmpty()
                val msg = runCatching { JSONObject(e).optJSONObject("error")?.optString("message") }.getOrDefault("") ?: ""
                val hint = if (msg.contains("API_KEY", true) || msg.contains("API key", true)) " Check the key and that the Generative Language API is enabled." else ""
                throw BrainError((msg.take(200) + hint).ifBlank { "error $code" })
            }
            val all = StringBuilder()
            var stop = ""; var first = true; var input = 0L; var output = 0L
            val lines = LineBuffer { if (!cancelled) onLine(it) }
            c.inputStream.bufferedReader().use { r ->
                while (!cancelled) {
                    val s = r.readLine() ?: break
                    val data = s.trim()
                    if (!data.startsWith("data:")) continue
                    val json = data.substring(5).trim()
                    if (json.isEmpty() || json == "[DONE]") continue
                    val d = runCatching { JSONObject(json) }.getOrNull() ?: continue
                    // A blocked prompt comes back as promptFeedback with no candidates.
                    d.optJSONObject("promptFeedback")?.optString("blockReason")?.takeIf { it.isNotBlank() }?.let {
                        throw BrainError("Blocked by Google: $it")
                    }
                    val cands = d.optJSONArray("candidates")
                    if (cands != null) for (k in 0 until cands.length()) {
                        val cand = cands.getJSONObject(k)
                        cand.optJSONObject("content")?.optJSONArray("parts")?.let { parts ->
                            for (p in 0 until parts.length()) {
                                val part = parts.getJSONObject(p)
                                if (part.has("text")) {
                                    val t = part.getString("text")
                                    if (first) { first = false; onFirstText() }
                                    all.append(t); lines.add(t)
                                }
                            }
                        }
                        cand.optString("finishReason", "").takeIf { it.isNotBlank() && it != "null" }?.let { stop = mapStop(it) }
                    }
                    d.optJSONObject("usageMetadata")?.let { u ->
                        input = u.optLong("promptTokenCount")
                        output = u.optLong("candidatesTokenCount")
                    }
                }
            }
            if (stop.isEmpty()) stop = "STOP"
            // A half-written last line after the length limit could be a wrong action, so it is dropped.
            if (stop != "max_tokens" && stop != "refusal") lines.end()
            return Reply(all.toString(), if (cancelled) "cancelled" else stop, 0, input, output, 0)
        } catch (e: java.io.IOException) {
            if (cancelled) return Reply("", "cancelled", 0, 0, 0)
            if (!answered) throw Silent(e)
            throw BrainError("No connection to Gemini (${e.javaClass.simpleName}).")
        } finally { live = null }
    }

    /** Gemini's finish reasons aren't all the same words the app keys on, so map the ones it cares about. */
    private fun mapStop(reason: String) = when (reason) {
        "MAX_TOKENS" -> "max_tokens"
        "SAFETY", "PROHIBITED_CONTENT", "RECITATION" -> "refusal"
        else -> reason
    }

    /** Turns the app's messages (Anthropic-shaped: role + content blocks) into Gemini's contents, keeping roles alternating. */
    private fun toContents(messages: JSONArray): JSONArray {
        val out = JSONArray()
        for (i in 0 until messages.length()) {
            val m = messages.optJSONObject(i) ?: continue
            val role = if (m.optString("role") == "assistant") "model" else "user"
            val parts = JSONArray()
            val content = m.optJSONArray("content") ?: JSONArray()
            for (j in 0 until content.length()) {
                val b = content.optJSONObject(j) ?: continue
                when (b.optString("type")) {
                    "text" -> parts.put(JSONObject().put("text", b.optString("text")))
                    "image" -> {
                        val src = b.optJSONObject("source")
                        if (src != null) parts.put(JSONObject().put("inlineData",
                            JSONObject().put("mimeType", src.optString("media_type", "image/jpeg"))
                                .put("data", src.optString("data"))))
                    }
                }
            }
            if (parts.length() == 0) continue
            val last = if (out.length() > 0) out.getJSONObject(out.length() - 1) else null
            if (last != null && last.optString("role") == role) {
                val lp = last.getJSONArray("parts")
                for (k in 0 until parts.length()) lp.put(parts.get(k))
            } else out.put(JSONObject().put("role", role).put("parts", parts))
        }
        // Gemini wants to start with a user turn and never two of the same role in a row.
        if (out.length() == 0) out.put(JSONObject().put("role", "user").put("parts", JSONArray().put(JSONObject().put("text", ""))))
        else if (out.getJSONObject(0).optString("role") != "user") out.put(0, JSONObject().put("role", "user").put("parts", JSONArray().put(JSONObject().put("text", ""))))
        return out
    }
}
