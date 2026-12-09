package dev.harrison.panellibgpui

import com.google.gson.JsonParser
import dev.harrison.panellibgpui.api.*
import dev.harrison.panellibgpui.bridge.Native

/** Mods, panels, menus, modal and theme; builds the UI tree each frame and routes events back. */
internal object Registry : PanelLibGpuiApi {
    val mods = LinkedHashMap<String, ModImpl>()
    val panels = LinkedHashMap<String, PanelImpl>()
    var modal: Modal? = null
    private var modalSeq = 0
    private var accentHex = "#5b8def"
    private var status: String? = null
    private var brand: String? = null
    /** A text field to focus once it exists: (full widget id, frames left). */
    private var pendingFocus: Pair<String, Int>? = null
    private var handlers: MutableMap<String, (UiEvent) -> Unit> = HashMap()
    /** Most recently opened last: fallback for "top panel" before the native side reports z-order. */
    private val openOrder = ArrayList<String>()
    /** Layout commands for the native side, sent after the next tree so newly opened panels exist there. */
    private val pendingCommands = ArrayList<String>()

    fun queueCommand(json: String) { pendingCommands += json }
    fun flushCommands() {
        if (pendingCommands.isEmpty() || !Native.isLoaded()) return
        val cmds = ArrayList(pendingCommands); pendingCommands.clear()
        for (c in cmds) runCatching { Native.command(c) }.onFailure { PanelLibGpui.LOG.error("layout command failed", it) }
    }

    /** After the tree is set: retry a pending focusInput until the field has been drawn (paused while a modal is open). */
    fun flushFocus() {
        if (modal != null) return
        val (id, left) = pendingFocus ?: return
        if (!Native.isLoaded()) return
        val r = runCatching { Native.command(Json.write(mapOf("op" to "focus", "id" to id))) }.getOrNull()
        pendingFocus = if (r == "ok" || left <= 0) null else id to left - 1
    }
    fun focusInput(fullId: String) {
        Overlay.openOverlay()
        Overlay.exitGameFocus()
        pendingFocus = fullId to 30
    }

    /** Offer a key to the mods' overlay key handlers; true when one consumed it. */
    fun overlayKey(key: Int, mods: Int): Boolean = Registry.mods.values.any { m ->
        m.keyHooks.any { h -> runCatching { h(key, mods) }.onFailure { t -> PanelLibGpui.LOG.error("overlay key handler threw", t) }.getOrDefault(false) }
    }

    class Modal(val id: String, val title: String, val message: String, val confirm: String, val danger: Boolean, val onConfirm: () -> Unit,
                val theme: Theme? = null)

    class MenuItem(val label: String, val visible: () -> Boolean, val enabled: () -> Boolean, val action: () -> Unit, val separator: Boolean = false)

    class ModImpl(override val id: String, override val name: String, val icon: String? = null) : ModHandle {
        @Volatile override var theme: Theme = Theme.DEFAULT
        val panelIds = ArrayList<String>()
        val items = ArrayList<MenuItem>()
        val hooks = ArrayList<Pair<() -> Boolean, () -> Unit>>()
        val keyHooks = ArrayList<(Int, Int) -> Boolean>()
        class Action(val id: String, val label: String, val active: () -> Boolean, val visible: () -> Boolean, val tooltip: String?,
                     val onClick: () -> Unit)
        val actions = ArrayList<Action>()
        override fun toolbarAction(id: String, label: String, active: () -> Boolean, visible: () -> Boolean, tooltip: String?,
                                   onClick: () -> Unit) {
            actions.removeAll { it.id == id }
            actions += Action(id, label, active, visible, tooltip, onClick)
        }
        override fun onOverlayKey(handler: (key: Int, mods: Int) -> Boolean) { keyHooks += handler }

        override fun confirm(title: String, message: String, confirmLabel: String, danger: Boolean, onConfirm: () -> Unit) =
            Registry.confirm(title, message, confirmLabel, danger, theme, onConfirm)

        override fun panel(id: String, title: String, width: Float, height: Float, dock: Dock, listed: Boolean, icon: String?,
                           content: Ui.() -> Unit): PanelHandle {
            val p = PanelImpl(this.id + ":" + id, title, width, height, dock, content, icon, this)
            panels[p.id] = p
            if (listed) panelIds += p.id
            return p
        }
        override fun menuItem(label: String, visible: () -> Boolean, enabled: () -> Boolean, icon: String?, action: () -> Unit) {
            items += MenuItem(if (icon != null) "$icon  $label" else label, visible, enabled, action)
        }
        override fun menuSeparator() { items += MenuItem("", { true }, { true }, {}, separator = true) }
        override fun frameHook(keepsOverlayOpen: () -> Boolean, hook: () -> Unit) { hooks += keepsOverlayOpen to hook }
        override fun keybind(name: String, defaultKey: Int, action: () -> Unit) { Keybinds.register(id, name, defaultKey, action) }
    }

    class PanelImpl(override val id: String, @Volatile override var title: String, val w: Float, val h: Float, val dock: Dock,
                    val content: Ui.() -> Unit, val icon: String? = null, val mod: ModImpl? = null) : PanelHandle {
        val shownTitle get() = if (icon != null) "$icon  $title" else title
        @Volatile override var isOpen = false
            private set
        private val closeCallbacks = ArrayList<() -> Unit>()
        override fun open() {
            if (!Native.isLoaded()) { PanelLibGpui.notifyLoadFailureOnce(); return }
            if (!isOpen) { isOpen = true; openOrder.remove(id); openOrder += id }
        }
        override fun close() {
            if (!isOpen) return
            isOpen = false
            openOrder.remove(id)
            closeCallbacks.forEach { runCatching(it).onFailure { t -> PanelLibGpui.LOG.error("onClose threw", t) } }
        }
        override fun toggle() = if (isOpen) close() else open()
        override fun activate() {
            open()
            if (!isOpen) return
            queueCommand(Json.write(mapOf("op" to "activate", "panel" to id)))
        }
        override fun dock(to: Dock) {
            open()
            queueCommand(Json.write(mapOf("op" to "dock", "panel" to id, "to" to to.wire)))
        }
        override fun onClose(callback: () -> Unit): PanelHandle { closeCallbacks += callback; return this }
        override fun focusInput(widgetId: String) { open(); Registry.focusInput("$id/$widgetId") }
    }

    // ---- PanelLibGpuiApi ----
    override fun registerMod(id: String, name: String, icon: String?): ModHandle = mods.getOrPut(id) { ModImpl(id, name, icon) }
    override fun openOverlay() = Overlay.openOverlay()
    override fun closeOverlay() = Overlay.closeOverlay()
    override fun toggleOverlay() = Overlay.toggle()
    override fun isOverlayOpen() = Overlay.isOpen()
    override fun isOverlayFocused() = Overlay.isFocused()
    override fun anyPanelOpen() = panels.values.any { it.isOpen }
    override fun panel(fullId: String): PanelHandle? = panels[fullId]
    /** Closes the topmost *floating* panel; docked panels are a workspace and stay until closed explicitly. */
    override fun closeTopPanel(): Boolean {
        val top = (if (Native.isLoaded()) Native.topPanel() else openOrder.lastOrNull())?.takeIf { panels[it]?.isOpen == true }
            ?: return false
        panels[top]?.close() ?: return false
        return true
    }
    override fun confirm(title: String, message: String, confirmLabel: String, danger: Boolean, onConfirm: () -> Unit) =
        confirm(title, message, confirmLabel, danger, null, onConfirm)
    fun confirm(title: String, message: String, confirmLabel: String, danger: Boolean, theme: Theme?, onConfirm: () -> Unit) {
        if (!Native.isLoaded()) { PanelLibGpui.notifyLoadFailureOnce(); return }
        modal = Modal("modal-" + (++modalSeq), title, message, confirmLabel, danger, onConfirm, theme)
    }
    fun openPanels(): List<String> = panels.values.filter { it.isOpen }.map { it.id }
    override fun closeAllPanels() { panels.values.toList().forEach { it.close() } }
    override fun applyLayout(layout: Layout) {
        (layout.left + layout.right + layout.bottom).flatten().plus(layout.float).forEach { panels[it]?.open() }
        queueCommand(Json.write(mapOf("op" to "layout", "left" to layout.left, "right" to layout.right, "bottom" to layout.bottom,
            "float" to layout.float, "sizes" to layout.sizes)))
    }
    override fun setAccent(hex: String) { accentHex = hex }
    override fun accent() = accentHex
    override fun setStatus(text: String?) { status = text }
    override fun setToolbarBrand(label: String?) { brand = label }
    override fun blurInput() { pendingFocus = null; queueCommand(Json.write(mapOf("op" to "blur"))) }

    fun cancelModal(): Boolean = (modal != null).also { modal = null }
    fun keepsOpen() = mods.values.any { m -> m.hooks.any { runCatching { it.first() }.getOrDefault(false) } }
    fun runFrameHooks() = mods.values.forEach { m -> m.hooks.forEach { runCatching { it.second() }.onFailure { t -> PanelLibGpui.LOG.error("frame hook threw", t) } } }

    fun buildTree(gameFocus: Boolean): String {
        val next = HashMap<String, (UiEvent) -> Unit>()
        val menus = mods.values.map { m ->
            val items = ArrayList<Map<String, Any?>>()
            for (pid in m.panelIds) {
                val p = panels.getValue(pid)
                items += mapOf("id" to "toggle:$pid", "label" to p.shownTitle, "checked" to p.isOpen)
                next["menu:toggle:$pid"] = { p.toggle() }
            }
            m.items.forEachIndexed { i, it ->
                if (!runCatching(it.visible).getOrDefault(true)) return@forEachIndexed
                if (it.separator) { items += mapOf("separator" to true); return@forEachIndexed }
                val id = "item:" + m.id + ":" + i
                items += mapOf("id" to id, "label" to it.label, "enabled" to runCatching(it.enabled).getOrDefault(true))
                next["menu:$id"] = { _ -> it.action() }
            }
            val actions = m.actions.filter { runCatching(it.visible).getOrDefault(true) }.map { a ->
                val id = "action:" + m.id + ":" + a.id
                next["menu:$id"] = { _ -> a.onClick() }
                mapOf("id" to id, "label" to a.label, "active" to runCatching(a.active).getOrDefault(false), "tooltip" to a.tooltip)
            }
            mapOf("id" to m.id, "title" to (if (m.icon != null) "${m.icon}  ${m.name}" else m.name), "items" to items, "actions" to actions,
                "accent" to (m.theme.accentText ?: m.theme.accent), "theme" to m.theme.takeIf { it != Theme.DEFAULT }?.let(::themeJson))
        }
        val panelNodes = panels.values.filter { it.isOpen }.map { p ->
            val ui = Ui(p.id, ArrayList(), next)
            try { p.content(ui) } catch (t: Throwable) {
                ui.nodes.clear(); ui.text("This panel threw: $t")
                PanelLibGpui.LOG.error("panel {} threw", p.id, t)
            }
            mapOf("id" to p.id, "title" to p.shownTitle, "w" to p.w, "h" to p.h, "dock" to p.dock.wire, "body" to ui.nodes,
                "theme" to p.mod?.theme?.takeIf { it != Theme.DEFAULT }?.let(::themeJson))
        }
        val m = modal
        val tree = mapOf(
            "accent" to accentHex,
            "cursor" to showCursor,
            "game_focus" to gameFocus,
            "brand" to brand,
            "status" to (status ?: if (gameFocus) "Game focus · Esc returns to the UI" else "J toggles overlay · click the game to play · Esc goes back"),
            "menus" to menus,
            "panels" to panelNodes,
            "modal" to m?.let { mapOf("id" to it.id, "title" to it.title, "message" to it.message, "confirm" to it.confirm, "danger" to it.danger,
                "theme" to it.theme?.takeIf { t -> t != Theme.DEFAULT }?.let(::themeJson)) },
        )
        handlers = next
        return Json.write(tree)
    }

    /** -Dpanellib.gpui.cursor=true draws a pointer at the mouse (for recordings driven by synthetic input). */
    private val showCursor = System.getProperty("panellib.gpui.cursor").toBoolean()

    private fun themeJson(t: Theme) = mapOf("accent" to t.accent, "surface" to t.surface, "surface_alt" to t.surfaceAlt,
        "surface_raised" to t.surfaceRaised, "border" to t.border, "text" to t.text, "text_dim" to t.textDim, "radius" to t.radius,
        "opacity" to t.opacity, "font" to t.font, "title_weight" to t.titleWeight, "border_strong" to t.borderStrong,
        "text_faint" to t.textFaint, "accent_fill" to t.accentFill, "accent_fill_hover" to t.accentFillHover, "accent_text" to t.accentText,
        "positive" to t.positive, "negative" to t.negative, "series" to (t.series ?: emptyList()), "flat" to t.flat, "dots" to t.dots,
        "caps_labels" to t.capsLabels)

    /** A JSON value as Kotlin: maps, lists, Double, Boolean, String, null (native views' event data). */
    private fun plain(v: com.google.gson.JsonElement): Any? = when {
        v.isJsonNull -> null
        v.isJsonObject -> v.asJsonObject.entrySet().associate { (k, e) -> k to plain(e) }
        v.isJsonArray -> v.asJsonArray.map(::plain)
        v.asJsonPrimitive.isBoolean -> v.asBoolean
        v.asJsonPrimitive.isNumber -> v.asDouble
        else -> v.asString
    }

    private var kinds: Set<String>? = null
    /** Fixed once the library is loaded (hosts register their kinds before the first frame). */
    override fun nativeViewKinds(): Set<String> = kinds ?: if (!Native.isLoaded()) emptySet() else
        runCatching { JsonParser.parseString(Native.nativeViewKinds() ?: "[]").asJsonArray.map { it.asString }.toSet() }
            .getOrDefault(emptySet()).also { kinds = it }

    override fun putNativeImage(key: String, width: Int, height: Int, bgra: java.nio.ByteBuffer) {
        require(key.isNotEmpty()) { "native image key must not be empty" }
        require(width in 1..4096 && height in 1..4096) { "native image dimensions must be in 1..4096 (got ${width}x${height})" }
        val needed = width.toLong() * height.toLong() * 4L
        require(bgra.remaining().toLong() >= needed) {
            "native image buffer too short: need $needed bytes for ${width}x${height} BGRA8, got ${bgra.remaining()}"
        }
        if (!Native.isLoaded()) return
        val direct = if (bgra.isDirect && bgra.position() == 0) {
            bgra
        } else {
            val copy = java.nio.ByteBuffer.allocateDirect(needed.toInt())
            val slice = bgra.duplicate()
            slice.limit(slice.position() + needed.toInt())
            copy.put(slice)
            copy.flip()
            copy
        }
        Native.putNativeImage(key, width, height, direct)
    }

    override fun removeNativeImage(key: String) {
        if (key.isEmpty() || !Native.isLoaded()) return
        Native.removeNativeImage(key)
    }

    fun dispatch(json: String) {
        val arr = runCatching { JsonParser.parseString(json).asJsonArray }.getOrNull() ?: return
        for (el in arr) {
            val o = el.asJsonObject
            val kind = o.get("kind").asString
            val id = o.get("id").asString
            val v = o.get("value")
            val value: Any? = when {
                v == null || v.isJsonNull -> null
                v.isJsonPrimitive && v.asJsonPrimitive.isBoolean -> v.asBoolean
                v.isJsonPrimitive && v.asJsonPrimitive.isNumber -> v.asDouble
                v.isJsonPrimitive -> v.asString
                else -> plain(v)
            }
            PanelLibGpui.events.addLast(if (value != null) "$kind $id = $value" else "$kind $id")
            while (PanelLibGpui.events.size > 50) PanelLibGpui.events.removeFirst()
            try {
                when (kind) {
                    "close" -> panels[id]?.close()
                    "menu" -> handlers["menu:$id"]?.invoke(UiEvent(kind, id, value))
                    "modal" -> {
                        val m = modal
                        if (m != null && m.id == id) {
                            modal = null
                            if (value == true) m.onConfirm()
                        }
                    }
                    else -> handlers[id]?.invoke(UiEvent(kind, id, value))
                }
            } catch (t: Throwable) {
                PanelLibGpui.LOG.error("handler for {} {} threw", kind, id, t)
            }
        }
    }
}
