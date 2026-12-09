package dev.harrison.panellibgpui

import dev.harrison.panellibgpui.bridge.Native
import java.io.File

/**
 * Native hot reload for development (enabled by -Dpanellib.gpui.devNative=<cargo output>, which the Gradle
 * dev run sets). When cargo rewrites the library, on the render thread: export the dock layout, shut the old
 * host down, load a fresh copy (its JNI_OnLoad re-binds Native's methods), and restore the layout once the
 * new host has initialised. Kotlin keeps all mod state, so panels come back exactly as they were.
 */
object DevReload {
    private val lib = Native.DEV_NATIVE?.let(::File)
    private var seen = 0L
    private var candidate = 0L
    private var lastCheck = 0L
    private var pendingImport: String? = null
    @JvmStatic var reloads = 0
        private set
    @JvmStatic var lastError: String? = null
        private set

    fun enabled() = lib != null && Native.isDevNative()

    private fun stamp(f: File) = f.lastModified() xor (f.length() shl 20)

    /** Render thread, before the tree is sent. */
    fun poll() {
        val f = lib ?: return
        if (!Native.isDevNative()) return
        val now = System.currentTimeMillis()
        if (now - lastCheck < 400) return
        lastCheck = now
        if (!f.isFile) return
        val s = stamp(f)
        if (seen == 0L) { seen = s; return }
        if (s == seen) return
        // Wait until the file stops changing (the linker writes it in pieces).
        if (s != candidate) { candidate = s; return }
        seen = s
        reload()
    }

    @JvmStatic fun reload() {
        val f = lib ?: return
        val t0 = System.nanoTime()
        try {
            val exported = runCatching { Native.command("{\"op\":\"export\"}") }.getOrNull()
            InputRouter.releaseAll()
            Native.shutdown()
            Native.loadCopy(f.toPath())
            pendingImport = exported?.takeIf { it.startsWith("{") }?.let { "{\"op\":\"import\"," + it.substring(1) }
            reloads++
            lastError = null
            PanelLibGpui.LOG.info("native host hot-reloaded (#{}, {} ms)", reloads, (System.nanoTime() - t0) / 1_000_000)
        } catch (t: Throwable) {
            lastError = t.toString()
            PanelLibGpui.LOG.error("native hot reload failed", t)
        }
    }

    /** Render thread, after Native.frame: the new host exists now, so hand it the saved layout. */
    fun afterFrame() {
        val imp = pendingImport ?: return
        pendingImport = null
        runCatching { Native.command(imp) }.onFailure { PanelLibGpui.LOG.error("layout import failed", it) }
    }
}
