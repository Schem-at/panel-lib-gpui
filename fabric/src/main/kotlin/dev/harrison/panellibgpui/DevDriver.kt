package dev.harrison.panellibgpui

import net.minecraft.client.KeyboardHandler
import net.minecraft.client.Minecraft
import net.minecraft.client.MouseHandler
//? if >=1.21.9 {
import net.minecraft.client.input.CharacterEvent
import net.minecraft.client.input.KeyEvent
import net.minecraft.client.input.MouseButtonInfo
//?}
import org.lwjgl.opengl.GL11
import org.lwjgl.opengl.GL30
import java.awt.image.BufferedImage
import java.io.File
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder
import javax.imageio.ImageIO

/**
 * Dev-only test driver for Minecraft versions MC-Inspector does not cover. Off unless the JVM is started with
 * -Dpanellib.gpui.driver=<file> (the dev run sets it with -PgpuiDriver=<file>). Each frame it runs the lines appended
 * to that file since the previous frame:
 *
 *     key <glfw key code>      press and release a key
 *     text <string>            type text
 *     click <x> <y>            move the mouse there and left-click (window coordinates, logical px)
 *     overlay                  toggle the overlay
 *     open <panel id>          open a panel
 *     shot <file.png>          save the presented frame, overlay included
 *     state                    log overlay and demo state as JSON ([driver] state: {...}) for scripted checks
 *     close <panel id>         close a panel
 *     dock <panel id> <left|right|bottom|float>
 *     place <panel id> <x> <y> move a floating panel (logical px)
 *     run <command>            send a chat command as the player (no leading slash)
 *
 * Timed commands, for recordings; the lines after one wait until it is done:
 *
 *     wait <ms>                pause
 *     glide <x> <y> <ms>       move the mouse there smoothly
 *     tap <x> <y> <ms>         glide there, then left-click
 *     drag <x> <y> <ms>        press at the current position, glide there, release
 *     type <ms> <text>         type text, one character every <ms>
 *
 *     record <file> [fps]      start writing presented frames to <file> as raw RGB, bottom row first (OpenGL);
 *                              logs the size to give ffmpeg (-f rawvideo -pix_fmt rgb24 -s WxH -r fps -vf vflip)
 *     record stop
 *
 * Input goes through Minecraft's own KeyboardHandler and MouseHandler methods, so the input mixins and the per-version
 * translation (SDL scancodes and buttons on 26.3) run exactly as for real input. Results go to the log as [driver].
 */
internal object DevDriver {
    private val file: File? = System.getProperty("panellib.gpui.driver")?.let(::File)
    private var offset = 0L
    private var pendingShot: String? = null
    private val mc get() = Minecraft.getInstance()
    private val queue = ArrayDeque<String>()
    private var mouseX = 0.0
    private var mouseY = 0.0

    /** Frame recorder: fixed frame rate, frames repeated when the game was slower, written on a background thread. */
    private class Recorder(val file: File, val fps: Int) {
        val pool = java.util.concurrent.Executors.newSingleThreadExecutor { r -> Thread(r, "panel-lib-gpui recorder").apply { isDaemon = true } }
        val out = java.io.BufferedOutputStream(java.io.FileOutputStream(file), 1 shl 22)
        var start = 0L
        var written = 0L
        var w = 0
        var h = 0
        var buf: ByteBuffer? = null
    }
    private var rec: Recorder? = null

    /** Present time, every frame (overlay open or not): append the default framebuffer while recording. */
    fun recordFrame() {
        val r = rec ?: return
        if (!Compat.isOpenGl()) return
        val (w, h) = Compat.framebufferSize()
        if (w <= 0 || h <= 0) return
        val now = System.nanoTime()
        if (r.w == 0) { r.w = w; r.h = h; r.start = now; PanelLibGpui.LOG.info("[driver] recording {}x{} at {} fps to {}", w, h, r.fps, r.file) }
        if (w != r.w || h != r.h) return
        val due = (now - r.start) * r.fps / 1_000_000_000L + 1
        if (due <= r.written) return
        val n = w * h * 3
        val buf = r.buf?.takeIf { it.capacity() >= n } ?: ByteBuffer.allocateDirect(n).also { r.buf = it }
        buf.clear()
        GL30.glBindFramebuffer(GL30.GL_READ_FRAMEBUFFER, 0)
        GL11.glPixelStorei(GL11.GL_PACK_ALIGNMENT, 1)
        GL11.glReadPixels(0, 0, w, h, GL11.GL_RGB, GL11.GL_UNSIGNED_BYTE, buf)
        val bytes = ByteArray(n).also { buf.get(it, 0, n) }
        val copies = (due - r.written).toInt().coerceAtMost(r.fps)
        r.written = due
        r.pool.execute { repeat(copies) { r.out.write(bytes) } }
    }

    private fun stopRecording() {
        val r = rec ?: return
        rec = null
        r.pool.execute { r.out.close() }
        r.pool.shutdown()
        r.pool.awaitTermination(30, java.util.concurrent.TimeUnit.SECONDS)
        PanelLibGpui.LOG.info("[driver] recorded {} frames {}x{} at {} fps to {}", r.written, r.w, r.h, r.fps, r.file)
    }

    /** A command that runs over several frames; [step] returns true when finished. */
    private class Timed(val start: Long, val step: (Long) -> Boolean)
    private var timed: Timed? = null

    /** Start of Overlay.render: run new commands. */
    fun poll() {
        val f = file ?: return
        if (f.exists() && f.length() > offset) {
            val text = RandomAccessFile(f, "r").use { raf ->
                raf.seek(offset)
                ByteArray((raf.length() - offset).toInt()).also { raf.readFully(it) }
            }
            val end = text.lastIndexOf('\n'.code.toByte())
            if (end >= 0) {
                offset += end + 1
                String(text, 0, end + 1).lines().map { it.trim() }.filter { it.isNotEmpty() && !it.startsWith("#") }.forEach(queue::addLast)
            }
        }
        while (true) {
            val t = timed
            if (t != null) {
                val done = try { t.step(System.currentTimeMillis() - t.start) } catch (e: Throwable) {
                    PanelLibGpui.LOG.error("[driver] timed command failed", e); true
                }
                if (!done) return
                timed = null
            }
            val line = queue.removeFirstOrNull() ?: return
            try {
                run(line)
                PanelLibGpui.LOG.info("[driver] ok: {}", line)
            } catch (e: Throwable) {
                PanelLibGpui.LOG.error("[driver] failed: {}", line, e)
            }
        }
    }

    private fun ease(t: Double) = if (t < 0.5) 2 * t * t else 1 - (-2 * t + 2).let { it * it } / 2

    /** Smooth mouse move to (x, y) over [ms]; then [after]. */
    private fun glide(x: Double, y: Double, ms: Long, after: () -> Unit = {}) {
        val (x0, y0) = mouseX to mouseY
        timed = Timed(System.currentTimeMillis()) { el ->
            val t = if (ms <= 0) 1.0 else (el.toDouble() / ms).coerceIn(0.0, 1.0)
            val e = ease(t)
            move(x0 + (x - x0) * e, y0 + (y - y0) * e)
            if (t >= 1.0) { after(); true } else false
        }
    }

    /** A requested screenshot path, for renderers that capture frames themselves (OffscreenOverlay). */
    fun takePendingShot(): String? = pendingShot.also { pendingShot = null }

    /** After the overlay drew into the default framebuffer: save a requested screenshot. */
    fun afterFrame(width: Int, height: Int) {
        val path = pendingShot ?: return
        pendingShot = null
        val buf = ByteBuffer.allocateDirect(width * height * 4).order(ByteOrder.nativeOrder())
        GL30.glBindFramebuffer(GL30.GL_READ_FRAMEBUFFER, 0)
        GL11.glPixelStorei(GL11.GL_PACK_ALIGNMENT, 1)
        GL11.glReadPixels(0, 0, width, height, GL11.GL_RGBA, GL11.GL_UNSIGNED_BYTE, buf)
        val img = BufferedImage(width, height, BufferedImage.TYPE_INT_RGB)
        for (y in 0 until height) for (x in 0 until width) {
            val i = ((height - 1 - y) * width + x) * 4
            val r = buf.get(i).toInt() and 0xff
            val g = buf.get(i + 1).toInt() and 0xff
            val b = buf.get(i + 2).toInt() and 0xff
            img.setRGB(x, y, (r shl 16) or (g shl 8) or b)
        }
        ImageIO.write(img, "png", File(path))
        PanelLibGpui.LOG.info("[driver] shot {} ({}x{})", path, width, height)
    }

    private fun run(line: String) {
        val cmd = line.substringBefore(' ')
        val arg = line.substringAfter(' ', "")
        when (cmd) {
            "key" -> { key(arg.trim().toInt(), Compat.PRESS); key(arg.trim().toInt(), Compat.RELEASE) }
            // "chord <glfw key> <GLFW modifier bits>", e.g. "chord 83 2" = Ctrl+S.
            "chord" -> {
                val (k, m) = arg.trim().split(Regex("\\s+")).map { it.toInt() }
                key(k, Compat.PRESS, m); key(k, Compat.RELEASE, m)
            }
            "text" -> arg.codePoints().forEach(::char)
            "click" -> {
                val (x, y) = arg.trim().split(Regex("\\s+")).map { it.toDouble() }
                move(x, y); button(0, Compat.PRESS); button(0, Compat.RELEASE)
            }
            "wheel" -> {
                // Through panel-lib's input routing (as the scroll mixin would), at a window position.
                val (x, y, dy) = arg.trim().split(Regex("\\s+")).map { it.toDouble() }
                move(x, y); InputRouter.onScroll(0.0, dy)
            }
            "overlay" -> Overlay.toggle()
            "open" -> (PanelLibGpui.api().panel(arg.trim()) ?: error("no panel")).open()
            "shot" -> pendingShot = arg.trim()
            "screen" -> describeScreen()
            "button" -> clickButton(arg.trim())
            "state" -> PanelLibGpui.LOG.info("[driver] state: {}", stateJson())
            "close" -> (PanelLibGpui.api().panel(arg.trim()) ?: error("no panel")).close()
            "dock" -> {
                val (id, to) = arg.trim().split(Regex("\\s+"))
                (PanelLibGpui.api().panel(id) ?: error("no panel")).dock(dev.harrison.panellibgpui.api.Dock.valueOf(to.uppercase()))
            }
            "record" -> {
                val p = arg.trim().split(Regex("\\s+"))
                stopRecording()
                if (p[0] != "stop") rec = Recorder(File(p[0]), p.getOrNull(1)?.toInt() ?: 20)
            }
            "run" -> mc.player?.connection?.sendCommand(arg.trim().removePrefix("/")) ?: error("no player")
            "place" -> {
                val p = arg.trim().split(Regex("\\s+"))
                Registry.queueCommand(Json.write(mapOf("op" to "import", "positions" to mapOf(p[0] to listOf(p[1].toFloat(), p[2].toFloat())))))
            }
            "wait" -> { val ms = arg.trim().toLong(); timed = Timed(System.currentTimeMillis()) { it >= ms } }
            "glide", "tap", "drag" -> {
                val p = arg.trim().split(Regex("\\s+"))
                val (x, y, ms) = Triple(p[0].toDouble(), p[1].toDouble(), p.getOrNull(2)?.toLong() ?: 400L)
                when (cmd) {
                    "glide" -> glide(x, y, ms)
                    "tap" -> glide(x, y, ms) { button(0, Compat.PRESS); button(0, Compat.RELEASE) }
                    else -> { button(0, Compat.PRESS); glide(x, y, ms) { button(0, Compat.RELEASE) } }
                }
            }
            "type" -> {
                val ms = arg.substringBefore(' ').toLong()
                val cps = arg.substringAfter(' ', "").codePoints().toArray()
                var typed = 0
                timed = Timed(System.currentTimeMillis()) { el ->
                    while (typed < cps.size && (typed + 1) * ms <= el) char(cps[typed++])
                    typed >= cps.size
                }
            }
            else -> error("unknown command")
        }
    }

    /** Logs the open vanilla screen and its buttons with their centers in window coordinates. */
    private fun describeScreen() {
        val screen = Compat.screen()
        if (screen == null) { PanelLibGpui.LOG.info("[driver] screen: none"); return }
        val gui = mc.window.guiScale
        val widgets = screen.children().filterIsInstance<net.minecraft.client.gui.components.AbstractWidget>()
            .joinToString("; ") { w -> "'${w.message.string}' @ ${((w.x + w.width / 2) * gui).toInt()},${((w.y + w.height / 2) * gui).toInt()}" }
        PanelLibGpui.LOG.info("[driver] screen: {} [{}]", screen.javaClass.name, widgets)
    }

    private fun stateJson(): String {
        val d = dev.harrison.panellibgpui.demo.DemoState
        return "{\"fps\":" + mc.fps + ",\"renderer\":" + Json.write(Compat.rendererName()) +
            ",\"nativeLoaded\":" + dev.harrison.panellibgpui.bridge.Native.isLoaded() +
            ",\"failureNotified\":" + PanelLibGpui.isFailureNotified() +
            ",\"overlay\":" + PanelLibGpui.debugState() + ",\"demo\":{\"counter\":" + d.counter +
            ",\"name\":" + Json.write(d.name) + ",\"submitted\":" + Json.write(d.submitted) + ",\"nativeCount\":" + d.nativeCount +
            ",\"nativeEvents\":" + d.nativeEvents + ",\"imageGen\":" + d.imageGen + ",\"nativePick\":" + Json.write(d.nativePick) +
            ",\"scriptSaved\":" + Json.write(d.scriptSaved) + ",\"scriptDirty\":" + d.scriptDirty + ",\"scriptRuns\":" + d.scriptRuns + "}}"
    }

    /** Clicks the first button on the open screen whose label contains [label]. */
    private fun clickButton(label: String) {
        val screen = Compat.screen() ?: error("no screen")
        val gui = mc.window.guiScale
        val w = screen.children().filterIsInstance<net.minecraft.client.gui.components.AbstractWidget>()
            .firstOrNull { it.message.string.contains(label, ignoreCase = true) } ?: error("no button '$label'")
        // A synthetic click can be dropped while the window is unfocused, so press the button directly.
        generateSequence<Class<*>>(w.javaClass) { it.superclass }.flatMap { it.declaredMethods.asSequence() }
            .first { it.name == "onPress" }
            .apply { isAccessible = true }
            .let { m -> m.invoke(w, *arrayOfNulls<Any>(m.parameterCount)) }
    }

    private fun method(owner: Class<*>, name: String, vararg types: Class<*>) =
        owner.getDeclaredMethod(name, *types).apply { isAccessible = true }

    private val J = java.lang.Long.TYPE
    private val I = Integer.TYPE
    private val D = java.lang.Double.TYPE

    /** glfwKey and action in GLFW numbering; converted to this version's numbering like real input would be. */
    private fun key(glfwKey: Int, action: Int, mods: Int = 0) {
        val code = Compat.nativeKey(glfwKey)
        //? if >=1.21.9 {
        method(KeyboardHandler::class.java, "keyPress", J, I, KeyEvent::class.java)
            .invoke(mc.keyboardHandler, Compat.windowHandle(), action, KeyEvent(code, 0, Compat.nativeMods(mods)))
        //?} else {
        /*method(KeyboardHandler::class.java, "keyPress", J, I, I, I, I)
            .invoke(mc.keyboardHandler, Compat.windowHandle(), code, 0, action, Compat.nativeMods(mods))
        *///?}
    }

    private fun char(codepoint: Int) {
        //? if >=1.21.9 {
        val ctor = CharacterEvent::class.java.constructors.first()
        val event = ctor.newInstance(*Array<Any>(ctor.parameterCount) { if (it == 0) codepoint else 0 })
        method(KeyboardHandler::class.java, "charTyped", J, CharacterEvent::class.java)
            .invoke(mc.keyboardHandler, Compat.windowHandle(), event)
        //?} else {
        /*method(KeyboardHandler::class.java, "charTyped", J, I, I).invoke(mc.keyboardHandler, Compat.windowHandle(), codepoint, 0)
        *///?}
    }

    private fun move(x: Double, y: Double) {
        mouseX = x
        mouseY = y
        //? if >=26.3 {
        /*method(MouseHandler::class.java, "onMove", J, D, D, D, D).invoke(mc.mouseHandler, Compat.windowHandle(), x, y, 0.0, 0.0)
        *///?} else {
        method(MouseHandler::class.java, "onMove", J, D, D).invoke(mc.mouseHandler, Compat.windowHandle(), x, y)
        //?}
    }

    /** button in GLFW numbering (0 left). */
    private fun button(glfwButton: Int, action: Int) {
        //? if >=26.3 {
        /*val native = when (glfwButton) { 0 -> 1; 1 -> 3; 2 -> 2; else -> glfwButton + 1 }
        *///?} else {
        val native = glfwButton
        //?}
        //? if >=1.21.9 {
        method(MouseHandler::class.java, "onButton", J, MouseButtonInfo::class.java, I)
            .invoke(mc.mouseHandler, Compat.windowHandle(), MouseButtonInfo(native, 0), action)
        //?} else {
        /*method(MouseHandler::class.java, "onPress", J, I, I, I).invoke(mc.mouseHandler, Compat.windowHandle(), native, action, 0)
        *///?}
    }
}
