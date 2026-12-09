package dev.harrison.panellibgpui.api

/**
 * Public API, shaped like panel-lib's PanelLibApi so mods port with minimal changes. Mods contribute
 * through the "panellib_gpui" entrypoint. Panel content is declared each frame with the [Ui] builder
 * (immediate-mode style); state lives in the mod, events call back into it.
 */
fun interface PanelLibGpuiEntrypoint {
    fun init(api: PanelLibGpuiApi)
}

interface PanelLibGpuiApi {
    /** [icon]: a Font Awesome glyph shown before the toolbar menu title. */
    fun registerMod(id: String, name: String, icon: String? = null): ModHandle
    fun openOverlay()
    fun closeOverlay()
    fun toggleOverlay()
    fun isOverlayOpen(): Boolean
    fun isOverlayFocused(): Boolean
    fun anyPanelOpen(): Boolean
    fun panel(fullId: String): PanelHandle?
    fun closeTopPanel(): Boolean
    fun closeAllPanels()
    fun confirm(title: String, message: String, confirmLabel: String = "Confirm", danger: Boolean = false, onConfirm: () -> Unit)
    fun setAccent(hex: String)
    fun accent(): String
    fun setStatus(text: String?)
    /**
     * The label at the left of the shared toolbar (default "panel-lib"; Font Awesome glyphs render as icons). null
     * restores the default, "" hides it. The toolbar is shared by every mod: the last call wins.
     */
    fun setToolbarBrand(label: String?)
    /** Take keyboard focus away from any text input (see [PanelHandle.focusInput]). */
    fun blurInput()
    /**
     * Replace the whole layout: opens every listed panel. Each side is a list of tab groups (stacked as a
     * split); panels in [float] (and any other open panel) float. Sizes ("left"/"right"/"bottom") in px.
     */
    fun applyLayout(layout: Layout)
    /**
     * The native view kinds the loaded host provides (see [Ui.nativeView]): panel-lib's own ("panel-lib.sample") and
     * any an extended host registers. Empty when the native library did not load.
     */
    fun nativeViewKinds(): Set<String>
    /**
     * Register or replace a binary image accessible to native gpui views via `panel_host::native_view::image(key)`.
     * [bgra] must hold at least `width * height * 4` remaining bytes of straight (non-premultiplied) BGRA8 pixels,
     * row-major top-down (matching gpui's `RenderImage`). A direct buffer at position 0 is read zero-copy across JNI;
     * heap buffers or non-zero-position slices are copied into a temporary direct buffer without mutating [bgra]'s
     * position. Safe to call before the first frame (e.g. in `init`) or during gameplay; GPU atlas eviction and
     * window refresh run on Minecraft's render thread. Throws [IllegalArgumentException] on invalid key, dimensions
     * outside 1..4096, or a short buffer.
     */
    fun putNativeImage(key: String, width: Int, height: Int, bgra: java.nio.ByteBuffer)
    /** Remove a native image previously registered under [key] and free its GPU atlas slot. No-op if absent. */
    fun removeNativeImage(key: String)
}

/** A dock layout preset. Each inner list is one tab group of full panel ids ("modId:panelId"). */
data class Layout(
    val left: List<List<String>> = emptyList(),
    val right: List<List<String>> = emptyList(),
    val bottom: List<List<String>> = emptyList(),
    val float: List<String> = emptyList(),
    val sizes: Map<String, Float> = emptyMap(),
)

/**
 * The look of one mod's panels: its accent, surfaces, text colours and corner radius. Unset fields keep the default
 * dark theme (surfaces left unset are derived from [surface]: lighter steps on a dark surface, darker ones on a light
 * one). Colours are "#rrggbb" or "#rrggbbaa". Each mod's panels keep their own theme next to other mods' panels.
 */
data class Theme(
    val accent: String? = null,
    /** Panel background. */
    val surface: String? = null,
    /** Title bars, cards, inputs. */
    val surfaceAlt: String? = null,
    /** Buttons, hovered rows. */
    val surfaceRaised: String? = null,
    val border: String? = null,
    val text: String? = null,
    val textDim: String? = null,
    /** Panel corner radius in px (controls use 3/4 of it). */
    val radius: Float? = null,
    /** Panel background opacity, 0..1. */
    val opacity: Float? = null,
    /** A bundled font family for the mod's text: "Inter" (default) or "OpenMono". */
    val font: String? = null,
    /** Weight of titles, headings and bold text (default 600). */
    val titleWeight: Int? = null,
    /** Stronger hairline: hovered outlines, chart grids. */
    val borderStrong: String? = null,
    /** Faintest text: axis labels. */
    val textFaint: String? = null,
    /** Fill of primary buttons (default: the accent), and its hover. */
    val accentFill: String? = null,
    val accentFillHover: String? = null,
    /** The accent used for text (default: the accent). */
    val accentText: String? = null,
    /** Success / failure colours (tags, deltas, log lines, danger buttons). */
    val positive: String? = null,
    val negative: String? = null,
    /** Chart series colours (default: the accent, then a fixed set). */
    val series: List<String>? = null,
    /** Flat surfaces: no panel shadow, outlined buttons whose outline darkens on hover, dashed dividers. */
    val flat: Boolean = false,
    /** Dots: dot-grid panel backgrounds, dot-matrix chart fills, dotted sparklines. */
    val dots: Boolean = false,
    /** Section labels as small tracked capitals led by an accent dot. */
    val capsLabels: Boolean = false,
) {
    companion object {
        /** The default look. */
        val DEFAULT = Theme()
        /** Warm light paper. */
        val PARCHMENT = Theme(accent = "#b4532a", surface = "#f4ecd8", text = "#3b2f20", border = "#d8c9a6", radius = 4f, opacity = 0.97f)
        /** Green phosphor on black, square corners. */
        val TERMINAL = Theme(accent = "#39d353", surface = "#070a08", text = "#b6f5c0", textDim = "#5f8f68", border = "#1d3a24", radius = 0f, opacity = 0.93f)
        /** Cool blue-grey glass. */
        val FROST = Theme(accent = "#4cc2ff", surface = "#1b2433", text = "#e8f1ff", radius = 14f, opacity = 0.82f)
        /** Deep purple with a pink accent. */
        val NEON = Theme(accent = "#ff4fd8", surface = "#160f24", text = "#f3e8ff", radius = 10f, opacity = 0.94f)
        /** Light, neutral. */
        val DAYLIGHT = Theme(accent = "#2563eb", surface = "#fbfbfd", text = "#1d1f24", radius = 8f, opacity = 0.97f)
        /**
         * OpenSchematic ("Artisan"): flat, quiet, documentation-like. OpenMono throughout, hairline outlines, a faint dot
         * grid, dot-matrix charts and one red accent used sparingly.
         */
        val OPENSCHEMATIC = Theme(
            accent = "#f53003", surface = "#fdfdfc", surfaceAlt = "#ffffff", surfaceRaised = "#f7f7f5",
            border = "#e3e3e0", borderStrong = "#cfcfca", text = "#1b1b18", textDim = "#5f5e5b", textFaint = "#706f6c",
            accentFill = "#e02c00", accentFillHover = "#c22500", positive = "#1a6e44", negative = "#c92a05",
            series = listOf("#f53003", "#1b1b18", "#706f6c", "#cfcfca"),
            radius = 8f, opacity = 1f, font = "OpenMono", titleWeight = 500, flat = true, dots = true, capsLabels = true,
        )
        /** [OPENSCHEMATIC] on a near-black page. */
        val OPENSCHEMATIC_DARK = OPENSCHEMATIC.copy(
            accent = "#ff4d26", accentText = "#ff6a4d", surface = "#0a0a0a", surfaceAlt = "#161615", surfaceRaised = "#1f1f1d",
            border = "#2a2a27", borderStrong = "#3e3e3a", text = "#ededec", textDim = "#a1a09a", textFaint = "#8a8983",
            positive = "#3fae74", negative = "#ff5a3c",
            series = listOf("#ff4d26", "#ededec", "#8a8983", "#3e3e3a"),
        )
    }
}

enum class Dock(val wire: String) { FLOAT("float"), LEFT("left"), RIGHT("right"), BOTTOM("bottom") }

interface ModHandle {
    val id: String
    val name: String
    /** This mod's look (its panels and the tint of its toolbar menu). Settable at any time. */
    var theme: Theme
    /** [dock]: where the panel goes the first time it opens (the user can move it; the choice is remembered). */
    /** [listed] = false keeps the panel out of the toolbar menu (opened from code only). [icon] prefixes the title. */
    fun panel(id: String, title: String, width: Float = 320f, height: Float = 420f, dock: Dock = Dock.FLOAT, listed: Boolean = true,
              icon: String? = null, content: Ui.() -> Unit): PanelHandle
    fun menuItem(label: String, visible: () -> Boolean = { true }, enabled: () -> Boolean = { true }, icon: String? = null, action: () -> Unit)
    fun menuSeparator()
    /**
     * A labelled item in the shared toolbar, right after this mod's menu title (in registration order), e.g. the
     * mod's main places. [active] is read every frame (ink with an accent underline when true); [label] may hold Font
     * Awesome glyphs. Keyboard: bind keys to the same actions with [onOverlayKey].
     */
    fun toolbarAction(id: String, label: String, active: () -> Boolean = { false }, visible: () -> Boolean = { true },
                      tooltip: String? = null, onClick: () -> Unit)
    /** A confirm dialog in this mod's theme. */
    fun confirm(title: String, message: String, confirmLabel: String = "Confirm", danger: Boolean = false, onConfirm: () -> Unit)
    fun frameHook(keepsOverlayOpen: () -> Boolean = { false }, hook: () -> Unit)
    /**
     * Keys while the overlay has focus and no text input takes them (Escape: always, even while typing).
     * [handler] gets the GLFW key code and modifier bits for presses and repeats, and returns true to consume the
     * key: it then reaches neither Minecraft nor the overlay's own Escape handling. Mods are asked in registration
     * order until one consumes the key.
     */
    fun onOverlayKey(handler: (key: Int, mods: Int) -> Boolean)
    fun keybind(name: String, defaultKey: Int, action: () -> Unit)
}

interface PanelHandle {
    /** "modId:panelId" */
    val id: String
    /** Settable: panels can show what they are looking at. */
    var title: String
    val isOpen: Boolean
    fun open()
    fun close()
    fun toggle()
    /**
     * Bring this panel to the front without changing dock layout or user-resized dock sizes:
     * selects its tab if docked in a tab group, raises it if floating, and opens it first if closed.
     */
    fun activate()
    /** Move the panel into a dock (joins that dock's first tab group) or float it. Opens it if closed. */
    fun dock(to: Dock)
    fun onClose(callback: () -> Unit): PanelHandle
    /**
     * Give keyboard focus to the text field [widgetId] of this panel (opens the panel and leaves game focus).
     * Applied once the field has been drawn; gives up after about 30 frames if it never is.
     */
    fun focusInput(widgetId: String)
}

/** A widget event from the native side. */
data class UiEvent(val kind: String, val id: String, val value: Any?)

data class Column(val label: String, val align: String? = null, val weight: Float = 1f)
data class Bar(val label: String, val value: Float, val color: String? = null)
data class TreeItem(val id: String, val label: String, val children: List<TreeItem> = emptyList(), val badge: String? = null)
data class LogLine(val s: String, val kind: String? = null)
data class Marker(val x: Float, val y: Float, val color: String? = null, val angle: Float? = null)
data class Series(val name: String, val values: FloatArray, val color: String? = null, val fill: Boolean = false)

/** Declarative panel content. Widget ids are scoped to the panel ("modId:panel/widgetId"). */
class Ui internal constructor(
    private val panelId: String,
    internal val nodes: MutableList<Map<String, Any?>>,
    private val handlers: MutableMap<String, (UiEvent) -> Unit>,
) {
    private fun full(id: String) = "$panelId/$id"
    private fun sub(content: Ui.() -> Unit): List<Map<String, Any?>> = Ui(panelId, ArrayList(), handlers).apply(content).nodes
    private fun node(t: String, vararg kv: Pair<String, Any?>) { nodes += mapOf("t" to t, *kv) }
    private fun num(v: Any?): Double? = (v as? Number)?.toDouble()

    // ---- text & decoration
    /** Plain text; Font Awesome glyphs (U+E000..U+F8FF) inside [s] render with the icon font. */
    /** [truncate]: one line, cut with an ellipsis at the available width. */
    fun text(s: String, dim: Boolean = false, mono: Boolean = false, size: Float? = null, color: String? = null, bold: Boolean = false,
             center: Boolean = false, truncate: Boolean = false) =
        node("text", "s" to s, "dim" to dim, "mono" to mono, "size" to size, "color" to color, "bold" to bold, "center" to center,
            "truncate" to truncate)
    /** [level] 1 = title, 2 = section (default), 3 = small uppercase label. */
    fun heading(s: String, level: Int = 2) = node("heading", "s" to s, "level" to level)
    fun tag(s: String, kind: String? = null) = node("tag", "s" to s, "kind" to kind)
    fun badge(s: String, color: String? = null) = node("badge", "s" to s, "color" to color)
    fun keyValue(k: String, v: String, color: String? = null) = node("key_value", "k" to k, "v" to v, "color" to color)
    fun progress(value: Float, label: String? = null, color: String? = null) = node("progress", "value" to value, "label" to label, "color" to color)
    /**
     * A KPI tile: big value, optional delta (green when [good], red when not) and a sparkline trend. The value is in
     * the accent (in ink in flat themes) unless [color] is set, and is cut with an ellipsis when it does not fit;
     * [compact] uses smaller text and padding for narrow tiles.
     */
    fun stat(label: String, value: String, delta: String? = null, good: Boolean? = null, trend: FloatArray? = null, color: String? = null,
             compact: Boolean = false) =
        node("stat", "label" to label, "value" to value, "delta" to delta, "good" to good, "trend" to trend, "color" to color,
            "compact" to compact)
    // ---- images & containers
    /**
     * An OpenGL texture (same context as Minecraft, e.g. `(texture as GlTexture).glId()`). 0 shows [placeholder].
     * Size: [width] + [height], or one of them with [aspect] (w / h), or neither = full width at [aspect].
     * [flip] for bottom-up textures (framebuffer colour attachments); [opaque] ignores alpha (Minecraft's
     * main target leaves it at 0 where the world is drawn). [fit]: "fill" (default, stretch to the box) or "cover"
     * (keep the texture's aspect ratio and crop what overflows, centred).
     */
    fun image(tex: Int, width: Float? = null, height: Float? = null, aspect: Float? = null, flip: Boolean = false,
              radius: Float = 4f, placeholder: String? = null, opaque: Boolean = false, fit: String? = null) =
        node("image", "tex" to tex, "w" to width, "h" to height, "aspect" to aspect, "flip" to flip, "radius" to radius,
            "placeholder" to placeholder, "opaque" to opaque, "fit" to fit)
    /** An image that reports pointer drags ([onDrag] dx, dy in px, button 0 = left / 1 = right) and wheel steps. */
    fun interactiveImage(id: String, tex: Int, width: Float? = null, height: Float? = null, aspect: Float? = null, flip: Boolean = false,
                         radius: Float = 4f, placeholder: String? = null, opaque: Boolean = false, fit: String? = null,
                         onWheel: (Float) -> Unit = {}, onDrag: (Float, Float, Int) -> Unit) {
        node("image", "id" to id, "tex" to tex, "w" to width, "h" to height, "aspect" to aspect, "flip" to flip, "radius" to radius,
            "placeholder" to placeholder, "interactive" to true, "opaque" to opaque, "fit" to fit)
        handlers[full(id)] = { e ->
            when (e.kind) {
                "drag" -> (e.value as? String)?.split(',')?.let { p ->
                    if (p.size == 3) onDrag(p[0].toFloat(), p[1].toFloat(), p[2].toInt())
                }
                "wheel" -> num(e.value)?.let { onWheel(it.toFloat()) }
            }
        }
    }
    /** A hoverable, clickable container: cards, list rows. [row] lays the children out horizontally. */
    fun clickable(id: String, width: Float? = null, selected: Boolean = false, tooltip: String? = null, pad: Float? = null,
                  row: Boolean = false, onClick: () -> Unit, content: Ui.() -> Unit) {
        node("clickable", "id" to id, "w" to width, "selected" to selected, "tooltip" to tooltip, "pad" to pad, "row" to row,
            "children" to sub(content))
        handlers[full(id)] = { if (it.kind == "click") onClick() }
    }
    /** A sized container. [grow] takes the remaining space in a row; [bg] is a hex colour. */
    fun box(width: Float? = null, height: Float? = null, grow: Boolean = false, row: Boolean = false, gap: Float? = null,
            pad: Float? = null, center: Boolean = false, bg: String? = null, border: Boolean = false, radius: Float? = null,
            content: Ui.() -> Unit) =
        node("box", "w" to width, "h" to height, "grow" to grow, "row" to row, "gap" to gap, "pad" to pad, "center" to center,
            "bg" to bg, "border" to border, "radius" to radius, "children" to sub(content))
    /** Hover text for [content]. */
    fun tooltip(s: String, content: Ui.() -> Unit) = node("tooltip", "s" to s, "children" to sub(content))

    fun separator() = node("separator")
    fun space(h: Float = 8f) = node("space", "h" to h)
    fun spacer() = node("spacer")

    // ---- layout
    /** Horizontal, wrapping. [justify]: "between" | "end" | "center". */
    fun row(gap: Float? = null, justify: String? = null, content: Ui.() -> Unit) = node("row", "children" to sub(content), "gap" to gap, "justify" to justify)
    fun column(gap: Float? = null, content: Ui.() -> Unit) = node("column", "children" to sub(content), "gap" to gap)
    /** Children share the width equally. */
    fun columns(gap: Float? = null, content: Ui.() -> Unit) = node("columns", "children" to sub(content), "gap" to gap)
    fun grid(cols: Int = 2, gap: Float? = null, content: Ui.() -> Unit) = node("grid", "cols" to cols, "children" to sub(content), "gap" to gap)
    fun card(title: String? = null, content: Ui.() -> Unit) = node("card", "title" to title, "children" to sub(content))
    fun collapsible(id: String, title: String, open: Boolean = true, content: Ui.() -> Unit) =
        node("collapsible", "id" to id, "title" to title, "open" to open, "children" to sub(content))
    /**
     * A vertical scroll area. [height]: its maximum height in px; null fills the rest of the panel's height (also
     * inside a column, a box without a height, or a tab). [onReachBottom] runs when the end comes into view: once,
     * then again after the user scrolls away or the content's height changes (e.g. after a page loads).
     */
    fun scroll(id: String, height: Float? = null, onReachBottom: (() -> Unit)? = null, content: Ui.() -> Unit) {
        node("scroll", "id" to id, "h" to height, "bottom" to (onReachBottom != null), "children" to sub(content))
        if (onReachBottom != null) handlers[full(id)] = { if (it.kind == "bottom") onReachBottom() }
    }

    class Tabs internal constructor(private val ui: Ui) {
        internal val tabs = ArrayList<Map<String, Any?>>()
        fun tab(label: String, content: Ui.() -> Unit) { tabs += mapOf("label" to label, "children" to ui.sub(content)) }
    }
    /** Tab strip. Leave [active] null to let the UI remember the selection; [onSelect] reports clicks. */
    fun tabs(id: String, active: Int? = null, onSelect: ((Int) -> Unit)? = null, content: Tabs.() -> Unit) {
        val t = Tabs(this).apply(content)
        node("tabs", "id" to id, "tabs" to t.tabs, "active" to active)
        if (onSelect != null) handlers[full(id)] = { e -> num(e.value)?.let { onSelect(it.toInt()) } }
    }

    // ---- native views
    /**
     * A gpui view of the host's, registered under [kind] (see native_view.rs; [PanelLibGpuiApi.nativeViewKinds] lists
     * them). [props] go to the view as JSON whenever they change; [onEvent] gets what it emits (name, data: maps, lists,
     * Double, Boolean, String or null). [height] null fills the panel's remaining height. While the view has keyboard
     * focus it sees every key first; panel-lib's Escape and the overlay keys only get the keys it leaves.
     * [PanelHandle.focusInput] with this [id] focuses the view.
     */
    fun nativeView(id: String, kind: String, props: Map<String, Any?> = emptyMap(), height: Float? = null,
                   onEvent: (name: String, data: Any?) -> Unit = { _, _ -> }) {
        node("native", "id" to id, "kind" to kind, "props" to props, "h" to height)
        handlers[full(id)] = { e ->
            val m = e.value as? Map<*, *>
            if (e.kind == "native" && m != null) onEvent(m["name"] as? String ?: "", m["data"])
        }
    }

    // ---- inputs
    /** [variant]: null, "primary", "danger", "success", "warning", "ghost", "outline". */
    fun button(id: String, label: String, variant: String? = null, disabled: Boolean = false, selected: Boolean = false,
               tooltip: String? = null, width: Float? = null, onClick: () -> Unit) {
        node("button", "id" to id, "label" to label, "variant" to variant, "disabled" to disabled, "selected" to selected,
            "tooltip" to tooltip, "w" to width)
        handlers[full(id)] = { if (it.kind == "click") onClick() }
    }
    fun checkbox(id: String, label: String, checked: Boolean, disabled: Boolean = false, onChange: (Boolean) -> Unit) {
        node("checkbox", "id" to id, "label" to label, "checked" to checked, "disabled" to disabled)
        handlers[full(id)] = { if (it.kind == "toggle") onChange(it.value as? Boolean ?: !checked) }
    }
    fun switch(id: String, label: String, on: Boolean, disabled: Boolean = false, onChange: (Boolean) -> Unit) {
        node("switch", "id" to id, "label" to label, "on" to on, "disabled" to disabled)
        handlers[full(id)] = { if (it.kind == "toggle") onChange(it.value as? Boolean ?: !on) }
    }
    /** Text input. [multiline] / [rows] / [masked] are read when the field is first shown. [grow] takes the rest of a row. */
    fun textField(id: String, value: String, placeholder: String = "", onSubmit: ((String) -> Unit)? = null,
                  multiline: Boolean = false, rows: Int = 4, masked: Boolean = false, disabled: Boolean = false, width: Float? = null,
                  grow: Boolean = false, onChange: (String) -> Unit) {
        node("input", "id" to id, "value" to value, "placeholder" to placeholder, "multiline" to multiline, "rows" to rows,
            "masked" to masked, "disabled" to disabled, "w" to width, "grow" to grow)
        handlers[full(id)] = {
            val v = it.value as? String ?: ""
            when (it.kind) {
                "change" -> onChange(v)
                "submit" -> onSubmit?.invoke(v)
            }
        }
    }
    /** [step] 0 = 1/100 of the range. [decimals] null = compact formatting. */
    fun slider(id: String, label: String?, value: Float, min: Float = 0f, max: Float = 1f, step: Float = 0f, decimals: Int? = null, suffix: String? = null,
               disabled: Boolean = false, onChange: (Float) -> Unit) {
        node("slider", "id" to id, "label" to label, "value" to value, "min" to min, "max" to max, "step" to step, "decimals" to decimals, "suffix" to suffix,
            "disabled" to disabled)
        handlers[full(id)] = { e -> if (e.kind == "change") num(e.value)?.let { onChange(it.toFloat()) } }
    }
    fun radio(id: String, options: List<String>, selected: Int?, horizontal: Boolean = false, onSelect: (Int) -> Unit) {
        node("radio", "id" to id, "options" to options, "selected" to selected, "horizontal" to horizontal)
        handlers[full(id)] = { e -> num(e.value)?.let { onSelect(it.toInt()) } }
    }
    /** Dropdown. */
    fun select(id: String, options: List<String>, selected: Int?, placeholder: String = "Select…", disabled: Boolean = false, onSelect: (Int) -> Unit) {
        node("select", "id" to id, "options" to options, "selected" to selected, "placeholder" to placeholder, "disabled" to disabled)
        handlers[full(id)] = { e -> num(e.value)?.let { onSelect(it.toInt()) } }
    }
    fun swatches(id: String, colors: List<String>, selected: Int?, onSelect: (Int) -> Unit) {
        node("swatches", "id" to id, "colors" to colors, "selected" to selected)
        handlers[full(id)] = { e -> num(e.value)?.let { onSelect(it.toInt()) } }
    }

    // ---- data
    /** Sortable (click a header) table. [onSelect] gets the index into [rows], whatever the sort. */
    fun table(id: String, columns: List<Column>, rows: List<List<String>>, selected: Int? = null, height: Float? = null, sortable: Boolean = true, onSelect: ((Int) -> Unit)? = null) {
        node("table", "id" to id, "selected" to selected, "h" to height, "sortable" to sortable, "rows" to rows,
            "columns" to columns.map { mapOf("label" to it.label, "align" to it.align, "w" to it.weight) })
        if (onSelect != null) handlers[full(id)] = { e -> num(e.value)?.let { onSelect(it.toInt()) } }
    }
    fun tree(id: String, items: List<TreeItem>, selected: String? = null, onSelect: ((String) -> Unit)? = null) {
        fun enc(t: TreeItem): Map<String, Any?> = mapOf("id" to t.id, "label" to t.label, "badge" to t.badge, "children" to t.children.map(::enc))
        node("tree", "id" to id, "nodes" to items.map(::enc), "selected" to selected)
        if (onSelect != null) handlers[full(id)] = { e -> (e.value as? String)?.let(onSelect) }
    }
    /** Monospace log that follows its tail. Line kinds: "error" | "warn" | "ok" | "dim" | "accent" | "#rrggbb". */
    fun log(id: String, lines: List<LogLine>, height: Float = 180f) =
        node("log", "id" to id, "h" to height, "lines" to lines.map { mapOf("s" to it.s, "kind" to it.kind) })

    // ---- charts
    fun lineChart(series: List<Series>, height: Float = 120f, min: Float? = null, max: Float? = null, unit: String? = null, legend: Boolean = true) =
        node("line_chart", "h" to height, "min" to min, "max" to max, "unit" to unit, "legend" to legend,
            "series" to series.map { mapOf("name" to it.name, "values" to it.values, "color" to it.color, "fill" to it.fill) })
    fun barChart(bars: List<Bar>, height: Float = 120f, unit: String? = null, horizontal: Boolean = false) =
        node("bar_chart", "h" to height, "unit" to unit, "horizontal" to horizontal, "bars" to bars.map(::bar))
    fun sparkline(values: FloatArray, color: String? = null, height: Float = 28f, fill: Boolean = true) =
        node("sparkline", "values" to values, "color" to color, "h" to height, "fill" to fill)
    /** 270° arc gauge. [text] replaces the centre value. */
    fun gauge(value: Float, min: Float = 0f, max: Float = 1f, label: String? = null, text: String? = null, color: String? = null, size: Float = 110f) =
        node("gauge", "value" to value, "min" to min, "max" to max, "label" to label, "text" to text, "color" to color, "size" to size)
    fun donut(slices: List<Bar>, size: Float = 110f, center: String? = null, legend: Boolean = true) =
        node("donut", "slices" to slices.map(::bar), "size" to size, "center" to center, "legend" to legend)
    /** Grid of 0xRRGGBB cells (row-major) with optional markers (cell coordinates; angle 0 = up, clockwise). */
    fun heatmap(cols: Int, rows: Int, cells: IntArray, cell: Float = 4f, markers: List<Marker> = emptyList()) =
        node("heatmap", "cols" to cols, "rows" to rows, "cells" to cells, "cell" to cell,
            "markers" to markers.map { mapOf("x" to it.x, "y" to it.y, "color" to it.color, "angle" to it.angle) })

    private fun bar(b: Bar) = mapOf("label" to b.label, "value" to b.value, "color" to b.color)
}
