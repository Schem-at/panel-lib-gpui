package dev.harrison.panellibgpui.demo

import dev.harrison.panellibgpui.api.*
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents
import net.fabricmc.fabric.api.client.message.v1.ClientReceiveMessageEvents
import net.minecraft.client.Minecraft
import net.minecraft.core.registries.BuiltInRegistries
import java.time.LocalTime
import java.time.format.DateTimeFormatter
import kotlin.math.*

/**
 * Example "mods" for the README: each registers itself like a separate mod would, with its own toolbar menu and its
 * own [Theme], and works on live game data. Dev runs only (-Dpanellib.gpui.demos=true).
 *
 *  - Wayfinder (FROST): waypoints with live distance, bearing and a radar
 *  - Builder's Ledger (PARCHMENT): material checklist for a build, counted from the real inventory
 *  - Tickwatch (TERMINAL): server console that runs commands, with tick timings
 *  - Chronicle (NEON): quest journal with auto-tracked objectives and notes
 *  - Theme Studio: edits its own theme live, next to the others
 */
class Examples : PanelLibGpuiEntrypoint {
    override fun init(api: PanelLibGpuiApi) {
        if (!demosEnabled()) return
        if (Preview.enabled()) { Preview.init(api); return }
        Wayfinder.init(api)
        Ledger.init(api)
        Tickwatch.init(api)
        Chronicle.init(api)
        Studio.init(api)
        ClientTickEvents.END_CLIENT_TICK.register {
            Tickwatch.tick()
            Ledger.tick()
        }
        ClientReceiveMessageEvents.GAME.register { msg, overlay -> if (!overlay) Tickwatch.say(msg.string, "dim") }
        // "Showcase": every example at once, each in its own theme.
        api.registerMod("wayfinder", "Wayfinder").menuItem("Showcase layout", icon = Icons.LAYER_GROUP) {
            api.applyLayout(Layout(left = listOf(listOf("wayfinder:list")), bottom = listOf(listOf("tickwatch:console")),
                float = listOf("ledger:build", "chronicle:journal"), sizes = mapOf("left" to 300f, "bottom" to 230f)))
        }
    }
}

private fun f1(v: Float) = "%.1f".format(v)
private fun itemPath(stack: net.minecraft.world.item.ItemStack) = BuiltInRegistries.ITEM.getKey(stack.item).path

/** Counts of every item in the player's inventory, by registry path. */
private fun inventoryCounts(): Map<String, Int> {
    val p = Minecraft.getInstance().player ?: return emptyMap()
    val inv = p.inventory
    val out = HashMap<String, Int>()
    for (i in 0 until inv.containerSize) {
        val st = inv.getItem(i)
        if (!st.isEmpty) out.merge(itemPath(st), st.count, Int::plus)
    }
    return out
}

// ---------------------------------------------------------------- Wayfinder
private object Wayfinder {
    class Waypoint(val name: String, val x: Int, val y: Int, val z: Int, val color: String)
    val colors = listOf("#4cc2ff", "#ff6b6b", "#ffd166", "#06d6a0", "#c77dff", "#f8f9fa")
    val points = mutableListOf(
        Waypoint("Spawn", 0, 70, 0, "#4cc2ff"),
        Waypoint("Mine entrance", 120, 64, -48, "#ffd166"),
        Waypoint("Village", -260, 68, 190, "#06d6a0"),
    )
    var selected: Int? = 0
    var name = ""
    var color = 0
    lateinit var api: PanelLibGpuiApi

    fun init(api: PanelLibGpuiApi) {
        this.api = api
        val mod = api.registerMod("wayfinder", "Wayfinder", Icons.COMPASS)
        mod.theme = Theme.FROST
        mod.panel("list", "Waypoints", 300f, 560f, icon = Icons.LOCATION) { list() }
        mod.panel("radar", "Radar", 260f, 320f, icon = Icons.COMPASS) { radar() }
    }

    private fun Ui.list() {
        val p = Minecraft.getInstance().player
        if (p == null) { text("Join a world to use waypoints.", dim = true); return }
        row(justify = "between") {
            text("${p.blockX}, ${p.blockY}, ${p.blockZ}", mono = true, dim = true)
            badge("${points.size} saved")
        }
        for ((i, w) in points.withIndex()) {
            val dx = w.x + 0.5 - p.x; val dz = w.z + 0.5 - p.z
            val dist = sqrt(dx * dx + dz * dz)
            val bearing = ((Math.toDegrees(atan2(-dx, dz)) - p.yRot) % 360 + 540) % 360 - 180
            val dir = when {
                abs(bearing) < 20 -> "${Icons.ARROW_UP} ahead"
                abs(bearing) > 160 -> "${Icons.ARROW_DOWN} behind"
                bearing < 0 -> "${Icons.ARROW_LEFT} ${abs(bearing).roundToInt()}°"
                else -> "${Icons.ARROW_RIGHT} ${bearing.roundToInt()}°"
            }
            clickable("wp${i}", selected = selected == i, row = true, onClick = { selected = i }) {
                box(width = 10f, height = 10f, bg = w.color, radius = 5f) {}
                column(gap = 2f) {
                    text(w.name, bold = true)
                    text("${w.x}, ${w.y}, ${w.z}", dim = true, mono = true, size = 11f)
                }
                spacer()
                column(gap = 2f) {
                    text(if (dist < 1000) "${dist.roundToInt()} m" else "%.1f km".format(dist / 1000), bold = true)
                    text(dir, dim = true, size = 11f)
                }
            }
        }
        separator()
        heading("New waypoint", 3)
        textField("name", name, "Name", onSubmit = { add() }) { name = it }
        swatches("color", colors, color) { color = it }
        row {
            button("add", "${Icons.LOCATION}  Add here", "primary", disabled = name.isBlank()) { add() }
            val sel = selected?.let(points::getOrNull)
            button("del", "${Icons.TRASH}  Delete", "ghost", disabled = sel == null) {
                if (sel != null) api.confirm("Delete waypoint", "Delete \"${sel.name}\"?", "Delete", danger = true) {
                    points.remove(sel); selected = null
                }
            }
        }
    }

    private fun add() {
        val p = Minecraft.getInstance().player ?: return
        if (name.isBlank()) return
        points += Waypoint(name.trim(), p.blockX, p.blockY, p.blockZ, colors[color])
        selected = points.lastIndex
        name = ""
    }

    private fun Ui.radar() {
        val p = Minecraft.getInstance().player ?: return
        val n = 41; val c = n / 2; val range = 300.0
        val cells = IntArray(n * n) { i ->
            val x = i % n - c; val y = i / n - c
            val r = sqrt((x * x + y * y).toDouble())
            when {
                r > c -> 0x0b1220
                abs(r - c) < 0.6 || abs(r - c / 2.0) < 0.5 -> 0x2b4a6b
                x == 0 || y == 0 -> 0x1c2f47
                else -> 0x111c2e
            }
        }
        val yaw = Math.toRadians(p.yRot.toDouble())
        val markers = ArrayList<Marker>()
        for (w in points) {
            val dx = w.x - p.x; val dz = w.z - p.z
            // Rotate so the player faces up.
            val rx = -(dx * cos(yaw) + dz * sin(yaw))
            val ry = -(dx * -sin(yaw) + dz * cos(yaw))
            val s = c / range
            var mx = rx * s; var my = ry * s
            val len = sqrt(mx * mx + my * my)
            if (len > c - 1) { mx *= (c - 1) / len; my *= (c - 1) / len }
            markers += Marker((c + mx).toFloat(), (c - my).toFloat(), w.color)
        }
        markers += Marker(c.toFloat(), c.toFloat(), "#ffffff", 0f)
        box(center = true) { heatmap(n, n, cells, 5.5f, markers) }
        val facing = listOf("south", "west", "north", "east")[((p.yRot / 90f).roundToInt() % 4 + 4) % 4]
        text("Facing ${facing} · range ${range.toInt()} m", dim = true, center = true, size = 11f)
    }
}

// ---------------------------------------------------------------- Builder's Ledger
private object Ledger {
    class Need(val label: String, val match: (String) -> Boolean, val count: Int)
    val projects = linkedMapOf(
        "Lighthouse" to listOf(
            Need("Stone bricks", { it == "stone_bricks" }, 384), Need("Glass", { it.endsWith("glass") }, 48),
            Need("Glowstone", { it == "glowstone" }, 12), Need("Oak planks", { it == "oak_planks" }, 96),
            Need("Any logs", { it.endsWith("_log") }, 32), Need("Torches", { it == "torch" }, 24)),
        "Farmhouse" to listOf(
            Need("Oak planks", { it == "oak_planks" }, 256), Need("Cobblestone", { it == "cobblestone" }, 160),
            Need("Glass panes", { it == "glass_pane" }, 24), Need("Hay bales", { it == "hay_block" }, 16),
            Need("Any logs", { it.endsWith("_log") }, 40)),
        "Rail bridge" to listOf(
            Need("Rails", { it == "rail" }, 128), Need("Powered rails", { it == "powered_rail" }, 16),
            Need("Iron ingots", { it == "iron_ingot" }, 32), Need("Stone bricks", { it == "stone_bricks" }, 200)),
    )
    var project = 0
    var hideDone = false
    var counts: Map<String, Int> = emptyMap()
    private var t = 0

    fun init(api: PanelLibGpuiApi) {
        val mod = api.registerMod("ledger", "Builder's Ledger", Icons.HAMMER)
        mod.theme = Theme.PARCHMENT
        mod.panel("build", "Materials", 420f, 430f, icon = Icons.SCROLL) { build() }
    }

    fun tick() { if (++t % 10 == 0) counts = inventoryCounts() }

    private fun have(n: Need) = counts.entries.filter { n.match(it.key) }.sumOf { it.value }

    private fun Ui.build() {
        val names = projects.keys.toList()
        row(justify = "between") {
            select("project", names, project) { project = it }
            switch("hide", "Hide done", hideDone) { hideDone = it }
        }
        val needs = projects.getValue(names[project])
        val got = needs.map { min(have(it), it.count) }
        val total = needs.sumOf { it.count }.toFloat()
        val done = got.sum() / total
        columns {
            gauge(done, label = "gathered", text = "${(done * 100).roundToInt()}%", size = 100f)
            donut(needs.map { Bar(it.label, it.count.toFloat()) }.take(5), size = 100f, center = "${total.toInt()}", legend = false)
        }
        val rows = needs.withIndex().filter { (i, n) -> !(hideDone && got[i] >= n.count) }
        table("mats", listOf(Column("Material", weight = 2f), Column("Have", "right"), Column("Need", "right")),
            rows.map { (i, n) -> listOf((if (got[i] >= n.count) "${Icons.CHECK}  " else "") + n.label, got[i].toString(), n.count.toString()) },
            height = 190f)
        text("Counts come from your inventory and update as you pick things up.", dim = true, size = 11f)
    }
}

// ---------------------------------------------------------------- Tickwatch
private object Tickwatch {
    val log = ArrayDeque<LogLine>()
    val mspt = Ring(120); val fps = Ring(120)
    var cmd = ""
    private var t = 0

    fun init(api: PanelLibGpuiApi) {
        val mod = api.registerMod("tickwatch", "Tickwatch", Icons.TERMINAL)
        mod.theme = Theme.TERMINAL
        mod.panel("console", "Console", 640f, 300f, icon = Icons.TERMINAL) { console() }
        mod.panel("ticks", "Tick timings", 340f, 360f, icon = Icons.CLOCK) { ticks() }
        say("tickwatch ready · type a command, e.g. time set noon", "ok")
    }

    fun say(s: String, kind: String? = null) {
        log.addLast(LogLine(LocalTime.now().format(DateTimeFormatter.ofPattern("HH:mm:ss")) + "  " + s, kind))
        while (log.size > 200) log.removeFirst()
    }

    fun tick() {
        val mc = Minecraft.getInstance()
        if (++t % 2 == 0) {
            mc.singleplayerServer?.let { mspt.add(it.currentSmoothedTickTime) }
            fps.add(mc.fps.toFloat())
        }
    }

    private fun run(c: String) {
        val p = Minecraft.getInstance().player ?: return
        val line = c.trim().removePrefix("/")
        if (line.isEmpty()) return
        say("> /${line}", "accent")
        p.connection.sendCommand(line)
        cmd = ""
    }

    private fun Ui.console() {
        row(gap = 6f) {
            for (q in listOf("time set day", "time set night", "weather clear", "weather thunder")) button("q:${q}", q, "outline") { run(q) }
            spacer()
            button("clear", "${Icons.TRASH}  Clear", "ghost") { log.clear() }
        }
        log("log", log.toList(), 160f)
        row(gap = 6f) {
            box(grow = true) { textField("cmd", cmd, "command…", onSubmit = ::run) { cmd = it } }
            button("run", "${Icons.PLAY}  Run", "primary") { run(cmd) }
        }
    }

    private fun Ui.ticks() {
        val m = mspt.last()
        grid(2) {
            stat("MSPT", f1(m), delta = if (m < 50f) "healthy" else "lagging", good = m < 50f, trend = mspt.toArray(60))
            stat("FPS", fps.last().roundToInt().toString(), trend = fps.toArray(60))
        }
        lineChart(listOf(Series("mspt", mspt.toArray(), fill = true)), height = 120f, min = 0f, unit = "ms")
        val tps = if (m <= 50f) 20f else 1000f / max(m, 1f)
        progress(tps / 20f, "TPS ${f1(tps)} / 20")
    }
}

// ---------------------------------------------------------------- Chronicle
private object Chronicle {
    class Objective(val label: String, val progress: () -> Float)
    class Quest(val title: String, val tag: String, val objectives: List<Objective>, val reward: String)
    val quests = listOf(
        Quest("Into the deep", "exploration", listOf(
            Objective("Descend below Y=0") { Minecraft.getInstance().player?.let { if (it.y < 0) 1f else 0f } ?: 0f },
            Objective("Carry 16 coal") { (inventoryCounts()["coal"] ?: 0) / 16f },
            Objective("Light the way") { 0f }), "Diamond pickaxe"),
        Quest("Lumberjack", "gathering", listOf(
            Objective("Collect 64 logs") { inventoryCounts().filterKeys { it.endsWith("_log") }.values.sum() / 64f },
            Objective("Plant 8 saplings") { 0f }), "Efficiency III axe"),
        Quest("Sky high", "exploration", listOf(
            Objective("Climb to Y=150") { Minecraft.getInstance().player?.let { ((it.y - 64) / (150 - 64)).toFloat() } ?: 0f }), "Elytra"),
    )
    val checked = HashSet<String>()
    var tab = 0
    var difficulty = 1
    var notes = "Village to the south-west has a blacksmith.\nBring beds."
    var tracking = true

    fun init(api: PanelLibGpuiApi) {
        val mod = api.registerMod("chronicle", "Chronicle", Icons.BOOK)
        mod.theme = Theme.NEON
        mod.panel("journal", "Quest journal", 400f, 560f, icon = Icons.BOOK) { journal() }
    }

    private fun done(q: Quest, o: Objective) = "${q.title}/${o.label}" in checked || o.progress() >= 1f

    private fun Ui.journal() {
        val finished = quests.filter { q -> q.objectives.all { done(q, it) } }
        tabs("tabs", tab, { tab = it }) {
            tab("Active (${quests.size - finished.size})") {
                for (q in quests - finished.toSet()) quest(q)
            }
            tab("Completed (${finished.size})") {
                if (finished.isEmpty()) text("Nothing yet. Go on an adventure.", dim = true)
                for (q in finished) quest(q)
            }
            tab("Notes") {
                radio("diff", listOf("Peaceful", "Normal", "Hardcore"), difficulty, horizontal = true) { difficulty = it }
                switch("track", "Show objectives on screen", tracking) { tracking = it }
                textField("notes", notes, "Notes…", multiline = true, rows = 6) { notes = it }
            }
        }
    }

    private fun Ui.quest(q: Quest) {
        collapsible("q:${q.title}", q.title) {
            row { tag(q.tag, "info"); badge("${Icons.GEM}  ${q.reward}") }
            for (o in q.objectives) {
                val p = o.progress().coerceIn(0f, 1f)
                val key = "${q.title}/${o.label}"
                checkbox("o:${key}", o.label, done(q, o)) { if (it) checked += key else checked -= key }
                if (p > 0f && p < 1f) progress(p)
            }
        }
    }
}

// ---------------------------------------------------------------- Theme Studio
private object Studio {
    val presets = linkedMapOf("Default" to Theme.DEFAULT, "Daylight" to Theme.DAYLIGHT, "Parchment" to Theme.PARCHMENT,
        "Terminal" to Theme.TERMINAL, "Frost" to Theme.FROST, "Neon" to Theme.NEON)
    val accents = listOf("#5b8def", "#ff4fd8", "#39d353", "#f5a524", "#ff6b6b", "#4cc2ff", "#a371f7")
    var preset = 0
    var accent: Int? = null
    var radius = 8f
    var opacity = 0.96f
    var name = "Steve"
    var on = true
    var level = 0.6f
    lateinit var mod: ModHandle

    fun init(api: PanelLibGpuiApi) {
        mod = api.registerMod("studio", "Theme Studio", Icons.PALETTE)
        mod.panel("studio", "Theme Studio", 380f, 600f, icon = Icons.PALETTE) { studio() }
    }

    private fun apply() {
        val base = presets.values.toList()[preset]
        mod.theme = base.copy(accent = accent?.let(accents::get) ?: base.accent, radius = radius, opacity = opacity)
    }

    private fun Ui.studio() {
        heading("Preset", 3)
        row(gap = 6f) {
            for ((i, n) in presets.keys.withIndex()) button("p${i}", n, if (i == preset) "primary" else null) {
                preset = i
                val t = presets.getValue(n)
                radius = t.radius ?: 8f; opacity = t.opacity ?: 0.96f; accent = null
                apply()
            }
        }
        heading("Accent", 3)
        swatches("accent", accents, accent) { accent = it; apply() }
        slider("radius", "Corner radius", radius, 0f, 18f, 1f, 0, " px") { radius = it; apply() }
        slider("opacity", "Opacity", opacity, 0.6f, 1f, 0.01f, 2) { opacity = it; apply() }
        separator()
        heading("Preview", 3)
        row(gap = 6f) {
            button("b1", "Primary", "primary") {}
            button("b2", "Default") {}
            button("b3", "Ghost", "ghost") {}
            button("b4", "Danger", "danger") {}
        }
        textField("name", name, "Your name") { name = it }
        row(gap = 12f) {
            switch("on", "Enabled", on) { on = it }
            checkbox("chk", "Remember me", on) { on = it }
        }
        slider("lvl", "Volume", level) { level = it }
        progress(level, "Download")
        row(gap = 6f) { tag("stable", "success"); tag("beta", "warning"); badge("v2.0") }
        table("t", listOf(Column("Mod"), Column("Theme"), Column("Panels", "right")),
            listOf(listOf("Wayfinder", "Frost", "2"), listOf("Builder's Ledger", "Parchment", "1"), listOf("Tickwatch", "Terminal", "2"),
                listOf("Chronicle", "Neon", "1")), selected = 0, height = 120f)
    }
}
