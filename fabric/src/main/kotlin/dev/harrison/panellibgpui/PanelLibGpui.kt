package dev.harrison.panellibgpui

import dev.harrison.panellibgpui.api.PanelLibGpuiApi
import dev.harrison.panellibgpui.api.PanelLibGpuiEntrypoint
import dev.harrison.panellibgpui.bridge.Native
import net.fabricmc.api.ClientModInitializer
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientLifecycleEvents
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents
import net.fabricmc.loader.api.FabricLoader
import net.fabricmc.loader.api.ModContainer
import org.slf4j.LoggerFactory

object PanelLibGpui : ClientModInitializer {
    val LOG = LoggerFactory.getLogger("panel-lib-gpui")!!
    /** Recent native events (newest last), for diagnostics and agent-driven verification. */
    val events = ArrayDeque<String>()

    private var refusedExtendedName: String? = null
    private var conflictingHostNames: List<String> = emptyList()
    private var playerFailureMessage: String? = null
    private var failureNotified = false
    private var pendingJoinNotify = false

    @JvmStatic fun isFailureNotified(): Boolean = failureNotified

    @JvmStatic fun api(): PanelLibGpuiApi = Registry

    override fun onInitializeClient() {
        loadExtendedHost()
        if (!Native.isLoaded()) Native.load(findStockNative())
        if (Native.isLoaded()) {
            LOG.info("panel_host native library loaded{}", Native.hostOwner()?.let { " (extended host of $it)" } ?: "")
        } else {
            playerFailureMessage = buildPlayerFailureMessage()
            LOG.error("panel_host failed to load: {}", Native.loadError())
            LOG.error("{}", playerFailureMessage)
        }
        Keybinds.registerBuiltins()
        for (c in FabricLoader.getInstance().getEntrypointContainers("panellib_gpui", PanelLibGpuiEntrypoint::class.java)) {
            try { c.entrypoint.init(Registry) } catch (t: Throwable) { LOG.error("{} failed to initialise", c.provider.metadata.id, t) }
        }
        ClientPlayConnectionEvents.JOIN.register { _, _, client ->
            if (!Native.isLoaded() && !failureNotified && hasPanelConsumer()) {
                pendingJoinNotify = true
                client.execute {
                    notifyLoadFailureOnce()
                    if (failureNotified) pendingJoinNotify = false
                }
            }
        }
        ClientTickEvents.END_CLIENT_TICK.register {
            if (pendingJoinNotify) {
                notifyLoadFailureOnce()
                if (failureNotified) pendingJoinNotify = false
            }
            Keybinds.tick()
        }
        ClientLifecycleEvents.CLIENT_STOPPING.register { if (Native.isLoaded()) runCatching { Native.shutdown() } }
    }

    /** True if any mod registered panels or supplies a panellib_gpui entrypoint (so we don't nag when unused). */
    private fun hasPanelConsumer(): Boolean =
        Registry.panels.isNotEmpty() ||
            FabricLoader.getInstance()
                .getEntrypointContainers("panellib_gpui", PanelLibGpuiEntrypoint::class.java)
                .any { it.provider.metadata.id != "panellib_gpui" }

    /** Show the plain-language native load failure to the player in-game, once per session. */
    @JvmStatic fun notifyLoadFailureOnce() {
        if (Native.isLoaded() || failureNotified) return
        val msg = playerFailureMessage ?: buildPlayerFailureMessage().also { playerFailureMessage = it }
        if (Compat.showPlayerMessage(msg)) failureNotified = true
    }

    /** fabric.mod.json custom value naming a mod's extended host: the base name of a library in its natives/<os-arch>/. */
    const val NATIVE_HOST_KEY = "panel-lib-gpui:native-host"

    private fun modDisplayName(mod: ModContainer): String =
        mod.metadata.name.takeIf { it.isNotBlank() } ?: mod.metadata.id

    /**
     * A mod may ship an extended host: panel_host linked with its own native views (see native_view.rs). It loads in
     * place of panel-lib's host. Only one per game: with several, none loads and panel-lib's stock host is used.
     */
    private fun loadExtendedHost() {
        // Dev and tests: an extended host file to load, through the same ABI handshake.
        System.getProperty("panellib.gpui.nativeHost")?.let { p ->
            if (Native.loadExtended(java.nio.file.Path.of(p), "dev")) {
                LOG.info("using native host {}", p)
            } else {
                refusedExtendedName = "dev native host"
                if (Native.extendedAbi() >= 0) {
                    LOG.error("native host {} was built for panel-lib ABI {}, this panel-lib is ABI {}; falling back to stock host",
                        p, Native.extendedAbi(), Native.HOST_ABI)
                } else {
                    LOG.error("native host {} refused ({}); falling back to stock host", p, Native.extendedError())
                }
            }
            return
        }
        val hosts = FabricLoader.getInstance().allMods.mapNotNull { m ->
            val v = m.metadata.getCustomValue(NATIVE_HOST_KEY) ?: return@mapNotNull null
            if (v.type != net.fabricmc.loader.api.metadata.CustomValue.CvType.STRING) null else m to v.asString
        }
        if (hosts.isEmpty()) return
        if (hosts.size > 1) {
            conflictingHostNames = hosts.map { modDisplayName(it.first) }
            LOG.error("Several mods ship a native host for panel-lib-gpui ({}); only one can load, falling back to stock host",
                conflictingHostNames.joinToString())
            return
        }
        val (mod, base) = hosts[0]
        val name = modDisplayName(mod)
        val rel = "natives/" + Native.platformDir() + "/" + Native.libFile(base)
        val path = mod.findPath(rel).orElse(null)
        when {
            path == null -> LOG.info("{} names native host {} but has no {}; using stock host", name, base, rel)
            Native.loadExtended(path, mod.metadata.id) -> LOG.info("using {}'s native host {}", name, rel)
            else -> {
                refusedExtendedName = name
                if (Native.extendedAbi() >= 0) {
                    LOG.error("{}'s native host was built for panel-lib ABI {}, this panel-lib is ABI {}; update {}",
                        name, Native.extendedAbi(), Native.HOST_ABI, name)
                } else {
                    LOG.error("{}'s native host failed to load ({}); falling back to stock host", name, Native.extendedError())
                }
            }
        }
    }

    /** Stock natives mod for this platform (e.g. panellib_gpui_natives_linux_x86_64), if installed. */
    private fun findStockNative(): java.nio.file.Path? {
        val modId = Native.nativesModId()
        val mod = FabricLoader.getInstance().getModContainer(modId).orElse(null) ?: return null
        val rel = "natives/" + Native.platformDir() + "/" + Native.libFile("panel_host")
        val path = mod.findPath(rel).orElse(null)
        if (path == null) LOG.error("natives mod {} is installed but has no {}", modId, rel)
        return path
    }

    /** Mods whose jar bundles panellib_gpui (via FabricLoader's getContainingMod / getContainedMods). */
    private fun bundlingModNames(): List<String> {
        val loader = FabricLoader.getInstance()
        val found = LinkedHashMap<String, String>()
        var cur = loader.getModContainer("panellib_gpui").orElse(null)
        while (cur != null) {
            val parent = cur.containingMod.orElse(null) ?: break
            if (parent.metadata.id != "panellib_gpui" && parent.containingMod.isEmpty) {
                found[parent.metadata.id] = modDisplayName(parent)
            }
            cur = parent
        }
        for (m in loader.allMods) {
            if (m.metadata.id != "panellib_gpui" && m.containedMods.any { it.metadata.id == "panellib_gpui" }) {
                found.putIfAbsent(m.metadata.id, modDisplayName(m))
            }
        }
        if (found.isEmpty()) {
            for (c in loader.getEntrypointContainers("panellib_gpui", PanelLibGpuiEntrypoint::class.java)) {
                val m = c.provider
                if (m.metadata.id != "panellib_gpui") found.putIfAbsent(m.metadata.id, modDisplayName(m))
            }
        }
        return found.values.toList()
    }

    private fun joinNames(names: List<String>): String = when (names.size) {
        0 -> ""
        1 -> names[0]
        2 -> "${names[0]} and ${names[1]}"
        else -> names.dropLast(1).joinToString(", ") + ", and " + names.last()
    }

    private fun buildPlayerFailureMessage(): String {
        val platform = Native.platformLabel()
        val bundlers = bundlingModNames()
        val subject = if (bundlers.isNotEmpty()) "Panels from ${joinNames(bundlers)} can't open" else "Panels can't open"
        val updateAdvice = if (bundlers.isNotEmpty()) {
            val names = joinNames(bundlers)
            val author = if (bundlers.size == 1) "its author" else "their authors"
            "Update $names, or report it to $author."
        } else {
            "Update panel-lib-gpui, or report it to the mod author."
        }

        val stockAbi = Native.stockAbi()
        val extAbi = Native.extendedAbi()
        val extName = refusedExtendedName

        return when {
            stockAbi >= 0 && extName != null && extAbi >= 0 ->
                "$subject: the installed panel-lib graphics library (ABI $stockAbi) and $extName's native host (ABI $extAbi) " +
                    "don't match this panel-lib (ABI ${Native.HOST_ABI}). $updateAdvice"
            stockAbi >= 0 ->
                "$subject: the installed panel-lib graphics library for $platform was built for ABI $stockAbi, " +
                    "but this panel-lib needs ABI ${Native.HOST_ABI}. $updateAdvice"
            Native.stockError() != null ->
                "$subject: the panel-lib graphics library for $platform couldn't be loaded. $updateAdvice"
            extName != null && extAbi >= 0 ->
                "$subject: $extName's native host was built for panel-lib ABI $extAbi, " +
                    "but this panel-lib needs ABI ${Native.HOST_ABI}. Update $extName."
            extName != null ->
                "$subject: $extName's graphics library for $platform couldn't be loaded. Update $extName, or report it to its author."
            conflictingHostNames.isNotEmpty() ->
                "$subject: ${joinNames(conflictingHostNames)} each ship a panel-lib native host (only one can load) " +
                    "and there is no stock graphics library for $platform."
            else ->
                "$subject: this copy of panel-lib has no graphics library for $platform. $updateAdvice"
        }
    }

    /** One-line JSON snapshot of overlay + native state (exec_script friendly). */
    @JvmStatic fun debugState(): String {
        val native = if (Native.isLoaded()) Native.debug() ?: "null" else Json.write("not loaded: " + Native.loadError())
        val panels = Registry.panels.values.joinToString(",") { Json.write(it.id) + ":" + it.isOpen }
        val ev = events.joinToString(",") { Json.write(it) }
        return "{\"open\":" + Overlay.isOpen() + ",\"visible\":" + Overlay.isVisible() + ",\"focused\":" + Overlay.isFocused() +
            ",\"gameFocus\":" + Overlay.gameFocus + ",\"modal\":" + (Registry.modal != null) + ",\"cursorKind\":" + Overlay.cursorKind() +
            ",\"nativeLoaded\":" + Native.isLoaded() + ",\"failureNotified\":" + failureNotified +
            ",\"reloads\":" + DevReload.reloads + ",\"viewport\":" + Viewport.debug() + ",\"panels\":{" + panels + "},\"events\":[" + ev + "],\"native\":" + native + "}"
    }
}
