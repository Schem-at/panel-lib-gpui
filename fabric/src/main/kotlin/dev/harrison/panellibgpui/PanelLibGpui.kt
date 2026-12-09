package dev.harrison.panellibgpui

import dev.harrison.panellibgpui.api.PanelLibGpuiApi
import dev.harrison.panellibgpui.api.PanelLibGpuiEntrypoint
import dev.harrison.panellibgpui.bridge.Native
import net.fabricmc.api.ClientModInitializer
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientLifecycleEvents
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents
import net.fabricmc.loader.api.FabricLoader
import org.slf4j.LoggerFactory

object PanelLibGpui : ClientModInitializer {
    val LOG = LoggerFactory.getLogger("panel-lib-gpui")!!
    /** Recent native events (newest last), for diagnostics and agent-driven verification. */
    val events = ArrayDeque<String>()

    @JvmStatic fun api(): PanelLibGpuiApi = Registry

    override fun onInitializeClient() {
        loadExtendedHost()
        Native.load()
        if (Native.isLoaded()) LOG.info("panel_host native library loaded{}", Native.hostOwner()?.let { " (extended host of $it)" } ?: "")
        else LOG.error("panel_host failed to load: {}", Native.loadError())
        Keybinds.registerBuiltins()
        for (c in FabricLoader.getInstance().getEntrypointContainers("panellib_gpui", PanelLibGpuiEntrypoint::class.java)) {
            try { c.entrypoint.init(Registry) } catch (t: Throwable) { LOG.error("{} failed to initialise", c.provider.metadata.id, t) }
        }
        ClientTickEvents.END_CLIENT_TICK.register { Keybinds.tick() }
        ClientLifecycleEvents.CLIENT_STOPPING.register { if (Native.isLoaded()) runCatching { Native.shutdown() } }
    }

    /** fabric.mod.json custom value naming a mod's extended host: the base name of a library in its natives/<os-arch>/. */
    const val NATIVE_HOST_KEY = "panel-lib-gpui:native-host"

    /**
     * A mod may ship an extended host: panel_host linked with its own native views (see native_view.rs). It loads in
     * place of panel-lib's host. Only one per game: with several, none loads and panel-lib's own host is used.
     */
    private fun loadExtendedHost() {
        // Dev and tests: an extended host file to load, through the same ABI handshake.
        System.getProperty("panellib.gpui.nativeHost")?.let { p ->
            if (Native.loadExtended(java.nio.file.Path.of(p), "dev")) LOG.info("using native host {}", p)
            else LOG.error("native host {} refused ({}); using panel-lib's own", p, Native.extendedError())
            return
        }
        val hosts = FabricLoader.getInstance().allMods.mapNotNull { m ->
            val v = m.metadata.getCustomValue(NATIVE_HOST_KEY) ?: return@mapNotNull null
            if (v.type != net.fabricmc.loader.api.metadata.CustomValue.CvType.STRING) null else m to v.asString
        }
        if (hosts.isEmpty()) return
        if (hosts.size > 1) {
            LOG.error("Several mods ship a native host for panel-lib-gpui ({}); only one can load, so panel-lib's own is used",
                hosts.joinToString { it.first.metadata.id })
            return
        }
        val (mod, base) = hosts[0]
        val id = mod.metadata.id
        val rel = "natives/" + Native.platformDir() + "/" + Native.libFile(base)
        val path = mod.findPath(rel).orElse(null)
        when {
            path == null -> LOG.error("{} names native host {} but has no {}; using panel-lib's own", id, base, rel)
            Native.loadExtended(path, id) -> LOG.info("using {}'s native host {}", id, rel)
            else -> LOG.error("{}'s native host refused ({}); using panel-lib's own", id, Native.extendedError())
        }
    }

    /** One-line JSON snapshot of overlay + native state (exec_script friendly). */
    @JvmStatic fun debugState(): String {
        val native = if (Native.isLoaded()) Native.debug() ?: "null" else Json.write("not loaded: " + Native.loadError())
        val panels = Registry.panels.values.joinToString(",") { Json.write(it.id) + ":" + it.isOpen }
        val ev = events.joinToString(",") { Json.write(it) }
        return "{\"open\":" + Overlay.isOpen() + ",\"visible\":" + Overlay.isVisible() + ",\"focused\":" + Overlay.isFocused() +
            ",\"gameFocus\":" + Overlay.gameFocus + ",\"modal\":" + (Registry.modal != null) + ",\"cursorKind\":" + Overlay.cursorKind() +
            ",\"reloads\":" + DevReload.reloads + ",\"viewport\":" + Viewport.debug() + ",\"panels\":{" + panels + "},\"events\":[" + ev + "],\"native\":" + native + "}"
    }
}
