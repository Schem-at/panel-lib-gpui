package dev.harrison.panellibgpui.demo

import dev.harrison.panellibgpui.api.*

/**
 * A fixed preview mod for theme screenshots: the same panels, menu, dock and dialog under one theme picked with
 * -Dpanellib.gpui.preview=light|dark|os-light|os-dark. With the property set, the other examples stay off.
 */
object Preview {
    fun enabled() = System.getProperty("panellib.gpui.preview") != null

    private fun theme(): Theme = when (System.getProperty("panellib.gpui.preview")) {
        "light" -> Theme.DAYLIGHT
        "os-light" -> Theme.OPENSCHEMATIC
        "os-dark" -> Theme.OPENSCHEMATIC_DARK
        else -> Theme.DEFAULT
    }

    private var query = "keep"
    private var autoSync = true
    private var snap = false
    private var quality = 0.6f
    private var format: Int? = 0
    private var selected: Int? = 1
    private var tab = 0

    fun init(api: PanelLibGpuiApi) {
        val mod = api.registerMod("openschematic", "OpenSchematic", Icons.GEM)
        mod.theme = theme()
        mod.panel("library", "Schematics", 380f, 600f) { library(mod) }
        mod.panel("activity", "Activity", 320f, 560f, dock = Dock.RIGHT) { activity() }
        mod.panel("settings", "Settings", 320f, 560f, dock = Dock.RIGHT) { settings() }
        mod.menuSeparator()
        mod.menuItem("Upload schematic…", icon = Icons.FLAG) {}
        mod.menuItem("Sync now") {}
        mod.menuItem("Sign out", enabled = { false }) {}
    }

    private val rows = listOf(
        listOf("Castle Keep", "64×48×64", "48,213"),
        listOf("Harbour Crane", "22×41×18", "6,402"),
        listOf("Redstone ALU", "38×12×30", "9,877"),
        listOf("Spruce Cabin", "14×11×16", "1,240"),
    )

    private fun Ui.library(mod: ModHandle) {
        heading("Library", 3)
        row(justify = "between") {
            heading("Castle Keep")
            tag("Verified", "success")
        }
        text("A walled keep with a gatehouse, two towers and a working portcullis.", dim = true)
        row(gap = 6f) { badge("litematic"); badge("1.21.4"); badge("v3") }
        textField("q", query, placeholder = "Search schematics", onChange = { query = it })
        table("list", listOf(Column("Name", weight = 1.6f), Column("Size"), Column("Blocks", align = "right")), rows, selected = selected,
            height = 150f) { selected = it }
        separator()
        grid(2, gap = 8f) {
            stat("Downloads", "12,480", delta = "+8.2%", good = true, trend = floatArrayOf(4f, 6f, 5f, 8f, 7f, 9f, 12f, 11f, 14f))
            stat("Blocks", "48,213", delta = "-1.4%", good = false)
        }
        sparkline(floatArrayOf(3f, 5f, 4f, 7f, 6f, 9f, 8f, 11f, 10f, 13f, 12f, 15f), height = 34f)
        row(gap = 6f) {
            button("dl", "Download", variant = "primary") {}
            button("pv", "Preview") {}
            spacer()
            button("rm", "Delete", variant = "danger") {
                mod.confirm("Delete Castle Keep?", "The schematic and its 3 versions are removed from your library.", "Delete", danger = true) {}
            }
        }
    }

    private fun Ui.activity() {
        heading("This week", 3)
        lineChart(listOf(
            Series("Downloads", floatArrayOf(12f, 18f, 15f, 22f, 28f, 24f, 31f), fill = true),
            Series("Uploads", floatArrayOf(4f, 6f, 5f, 9f, 7f, 10f, 12f)),
        ), height = 120f)
        barChart(listOf(Bar("Mon", 12f), Bar("Tue", 18f), Bar("Wed", 15f), Bar("Thu", 22f), Bar("Fri", 28f)), height = 90f)
        progress(0.68f, label = "Storage 6.8 / 10 GB")
        keyValue("Last sync", "2 min ago")
        keyValue("Server", "eu-west")
        log("events", listOf(LogLine("synced Castle Keep", "ok"), LogLine("uploaded Harbour Crane"), LogLine("conflict in Redstone ALU", "error")), height = 70f)
    }

    private fun Ui.settings() {
        heading("Sync", 3)
        switch("sync", "Sync automatically", autoSync) { autoSync = it }
        checkbox("snap", "Snap previews to grid", snap) { snap = it }
        slider("q", "Preview quality", quality, 0f, 1f, decimals = 2) { quality = it }
        heading("Format", 3)
        radio("fmt", listOf("Litematic", "Sponge .schem", "Structure NBT"), format) { format = it }
        select("srv", listOf("eu-west", "us-east", "ap-south"), 0) {}
    }
}
