package dev.harrison.panellibgpui.demo

import dev.harrison.panellibgpui.Compat
import dev.harrison.panellibgpui.api.PanelHandle
import dev.harrison.panellibgpui.api.PanelLibGpuiApi
import dev.harrison.panellibgpui.api.PanelLibGpuiEntrypoint
import net.minecraft.client.Minecraft

/** Demo state, readable from tests via exec_script (DemoState.INSTANCE). */
object DemoState {
    @JvmField var counter = 0
    @JvmField var showPlayer = true
    @JvmField var name = ""
    @JvmField var submitted = ""
    /** Last count and event the native sample view reported (smoke checks read these through state). */
    @JvmField var nativeCount = 0
    @JvmField var nativeEvents = 0
    /** Number of times the demo has put "demo:swatch" via putNativeImage. */
    @JvmField var imageGen = 0
    /** The colour picked in the example extended host's swatches (native/examples/extended_host), if it is loaded. */
    @JvmField var nativePick = ""
    /** flow.code test panel (with an extended host that has it, e.g. the connector's): last saved source, dirty flag. */
    @JvmField var scriptSaved = ""
    @JvmField var scriptDirty = false
    @JvmField var scriptRuns = 0
}

/** Built-in demo consumer of the API: exercises every widget, menus, modal, two panels. */
class DemoPanels : PanelLibGpuiEntrypoint {
    override fun init(api: PanelLibGpuiApi) {
        if (!demosEnabled()) return
        val s = DemoState
        val mod = api.registerMod("demo", "Demo")
        lateinit var second: PanelHandle
        mod.panel("main", "GPUI Demo", 340f, 480f) {
            heading("Hello from GPUI")
            text("Rendered by gpui over Minecraft (${Compat.rendererName()}).", dim = true)
            row {
                button("inc", "Increment", "primary") { s.counter++ }
                button("reset", "Reset…", "danger") {
                    api.confirm("Reset counter?", "The counter goes back to 0.", "Reset", danger = true) { s.counter = 0 }
                }
            }
            keyValue("Counter", s.counter.toString())
            progress((s.counter % 10) / 10f)
            checkbox("player", "Show player info", s.showPlayer) { s.showPlayer = it }
            if (s.showPlayer) {
                val mc = Minecraft.getInstance()
                val p = mc.player
                keyValue("Position", p?.let { "%.1f  %.1f  %.1f".format(it.x, it.y, it.z) } ?: "-")
                keyValue("FPS", mc.fps.toString())
            }
            textField("name", s.name, "Type here…", onSubmit = { s.submitted = it }) { s.name = it }
            if (s.submitted.isNotEmpty()) text("Submitted: " + s.submitted)
            row { tag("gpui"); tag("fabric", "success"); tag(net.fabricmc.loader.api.FabricLoader.getInstance().getModContainer("minecraft").map { it.metadata.version.friendlyString }.orElse("?"), "warning") }
            separator()
            button("second", "Toggle second panel") { second.toggle() }
        }
        second = mod.panel("second", "Second panel", 280f, 240f) {
            text("Panels stack; clicking one raises it.")
            keyValue("Counter (shared)", s.counter.toString())
        }
        // Generated 32x32 BGRA8 gradient with a 1px border for demo:native's panel-lib.sample view.
        // Put when the Native view panel builds, and re-put with a new colour whenever DemoState.counter changes.
        var lastSwatchCounter = Int.MIN_VALUE
        fun putDemoSwatch(step: Int) {
            val w = 32; val h = 32
            val buf = java.nio.ByteBuffer.allocateDirect(w * h * 4)
            val hue = Math.floorMod(step, 4)
            for (y in 0 until h) for (x in 0 until w) {
                val border = x == 0 || y == 0 || x == w - 1 || y == h - 1
                val (r, g, b) = if (border) {
                    Triple(235, 240, 248)
                } else {
                    val u = x * 255 / (w - 1)
                    val v = y * 255 / (h - 1)
                    when (hue) {
                        0 -> Triple(28 + u / 3, 110 + v / 2, 240)
                        1 -> Triple(245, 85 + v / 2, 28 + u / 4)
                        2 -> Triple(32 + u / 4, 175 + v / 4, 70 + u / 2)
                        else -> Triple(230, 50 + v / 2, 165 + u / 3)
                    }
                }
                buf.put(b.toByte()).put(g.toByte()).put(r.toByte()).put(0xff.toByte())
            }
            buf.flip()
            api.putNativeImage("demo:swatch", w, h, buf)
            s.imageGen++
        }
        // The native view slot with panel-lib's built-in sample view (Up/Down/Enter/Escape once it has focus).
        mod.panel("native", "Native view", 320f, 280f) {
            if (lastSwatchCounter != s.counter) {
                lastSwatchCounter = s.counter
                putDemoSwatch(s.counter)
            }
            text("A gpui view of the host's own, inside a panel.", dim = true)
            // Only with an extended host that registers it (native/examples/extended_host).
            if ("example.swatches" in api.nativeViewKinds())
                nativeView("swatches", "example.swatches", mapOf("colors" to listOf("#e84e24", "#5b8def", "#3fb950")), height = 56f) { name, data ->
                    if (name == "pick") s.nativePick = data as? String ?: ""
                }
            nativeView("sample", "panel-lib.sample", mapOf("label" to "counter ${s.counter}", "image" to "demo:swatch")) { name, data ->
                s.nativeEvents++
                if (name == "count") s.nativeCount = (data as? Double)?.toInt() ?: s.nativeCount
            }
            keyValue("Events from the view", "${s.nativeEvents} (count ${s.nativeCount})")
            text("Host kinds: " + api.nativeViewKinds().sorted().joinToString(), dim = true)
        }
        // FlowNodes' code editor, when the loaded host has it (the connector's extended host).
        mod.panel("script", "Script editor", 520f, 420f) {
            if ("flow.code" !in api.nativeViewKinds()) {
                text("This host has no flow.code view.", dim = true)
                return@panel
            }
            val doc = mapOf("id" to "demo/pillar.ts", "title" to "pillar.ts", "source" to "// demo script\nconst h = 5;\n")
            nativeView("code", "flow.code", mapOf("doc" to doc, "run" to mapOf("state" to if (s.scriptRuns > 0) "ok" else "idle",
                "message" to "ran ${s.scriptRuns}x"))) { name, data ->
                val m = data as? Map<*, *>
                when (name) {
                    "change" -> s.scriptDirty = m?.get("dirty") == true
                    "save" -> { s.scriptSaved = m?.get("source") as? String ?: ""; s.scriptDirty = false }
                    "run" -> s.scriptRuns++
                }
            }
        }
        mod.menuSeparator()
        mod.menuItem("Reset counter") { s.counter = 0 }
        mod.menuItem("Accent: pink") { api.setAccent("#ff5da2") }
        mod.menuItem("Accent: blue") { api.setAccent("#5b8def") }
    }
}
