package dev.harrison.panellibgpui

import dev.harrison.panellibgpui.bridge.Native
import net.minecraft.client.Minecraft
import org.lwjgl.opengl.GL11
import org.lwjgl.opengl.GL30

/**
 * Overlay lifecycle, ported from panel-lib: visible while open / any panel open / a modal is up / a frame
 * hook keeps it open; suspended while a vanilla Screen is open. Focused = visible and not in game focus.
 */
object Overlay {
    @Volatile private var open = false
    @Volatile @JvmStatic var gameFocus = false
        private set
    private var cursorReleased = false
    private var wasVisible = false
    private var lastCursor = -1
    private var failedLogged = false

    private val mc get() = Minecraft.getInstance()

    @JvmStatic fun isOpen() = open
    @JvmStatic fun toggle() {
        if (!Native.isLoaded()) { PanelLibGpui.notifyLoadFailureOnce(); return }
        open = !open
        if (!open) gameFocus = false
    }
    @JvmStatic fun openOverlay() {
        if (!Native.isLoaded()) { PanelLibGpui.notifyLoadFailureOnce(); return }
        open = true
    }
    @JvmStatic fun closeOverlay() { open = false; gameFocus = false }

    private fun active() = Native.isLoaded() && (open || Registry.anyPanelOpen() || Registry.modal != null || Registry.keepsOpen())
    @JvmStatic fun isVisible() = Compat.screen() == null && active()
    @JvmStatic fun isFocused() = isVisible() && !gameFocus

    /**
     * Escape: leave game focus, else dismiss the modal, else close the top floating panel, else hide the
     * overlay. Docked panels stay up as a HUD, so with docks open the last step goes back to playing.
     */
    @JvmStatic fun onEscape() {
        when {
            gameFocus -> exitGameFocus()
            Registry.cancelModal() -> {}
            Registry.closeTopPanel() -> {}
            else -> { closeOverlay(); if (isVisible()) enterGameFocus() }
        }
    }

    @JvmStatic fun enterGameFocus() {
        if (gameFocus) return
        gameFocus = true
        cursorReleased = false
        if (Native.isLoaded()) Native.blur()
        InputRouter.releaseAll()
        mc.mouseHandler.grabMouse()
    }

    @JvmStatic fun exitGameFocus() {
        if (!gameFocus) return
        gameFocus = false
        mc.mouseHandler.releaseMouse()
        cursorReleased = true
    }

    private fun reconcileCursor() {
        if (Compat.screen() != null) { cursorReleased = false; gameFocus = false; return }
        val shouldRelease = active() && !gameFocus
        if (shouldRelease == cursorReleased) return
        if (shouldRelease) {
            mc.mouseHandler.releaseMouse()
            cursorReleased = true
        } else {
            // grabMouse() is a no-op while the window is inactive: stay "released" so the next frame retries.
            mc.mouseHandler.grabMouse()
            cursorReleased = !mc.mouseHandler.isMouseGrabbed
        }
    }

    /** Called at HEAD of RenderSystem.flipFrame: FBO 0 holds the finished game frame. */
    @JvmStatic fun render() {
        try {
            if (!Native.isLoaded()) {
                DevDriver.poll()
                if (Registry.keepsOpen()) PanelLibGpui.notifyLoadFailureOnce()
                Compat.framebufferSize().let { (fw, fh) -> if (Compat.isOpenGl()) DevDriver.afterFrame(fw, fh) }
                //? if >=26.3 {
                /*if (!Compat.isOpenGl()) OffscreenOverlay.capturePendingShot()
                *///?}
                DevDriver.recordFrame()
                return
            }
            reconcileCursor()
            DevReload.poll()
            DevDriver.poll()
            Native.pollEvents()?.let(Registry::dispatch)
            if (!isVisible()) {
                if (wasVisible) { setCursor(0); wasVisible = false; InputRouter.releaseAll() }
                Viewport.update(false, 1f)
                Compat.framebufferSize().let { (fw, fh) -> if (Compat.isOpenGl()) DevDriver.afterFrame(fw, fh) }
                DevDriver.recordFrame()
                return
            }
            wasVisible = true
            Registry.runFrameHooks()
            Native.setTree(Registry.buildTree(gameFocus))
            Registry.flushCommands()
            Registry.flushFocus()

            val window = mc.window
            val w = window.screenWidth.coerceAtLeast(1)
            val h = window.screenHeight.coerceAtLeast(1)
            val fw = Compat.framebufferSize().first
            val scale = if (fw > 0) fw.toFloat() / w else 1f
            //? if >=26.3 {
            /*if (OffscreenOverlay.active) {
                // No OpenGL frame to draw into: composite instead (docked panels included, see OffscreenOverlay).
                val ok = OffscreenOverlay.frame(w, h, scale)
                DevReload.afterFrame()
                Viewport.update(ok, scale)
                if (!ok && !failedLogged) { failedLogged = true; PanelLibGpui.LOG.error("offscreen overlay failed; see [panel-gpui] lines in the log") }
                setCursor(if (gameFocus) 0 else Native.cursor())
                return
            }
            *///?}

            val prevDraw = GL11.glGetInteger(GL30.GL_DRAW_FRAMEBUFFER_BINDING)
            val prevRead = GL11.glGetInteger(GL30.GL_READ_FRAMEBUFFER_BINDING)
            Viewport.present(scale)
            GL30.glBindFramebuffer(GL30.GL_FRAMEBUFFER, 0)
            val ok = Native.frame(w.toFloat(), h.toFloat(), scale)
            DevDriver.afterFrame(fw, Compat.framebufferSize().second)
            DevDriver.recordFrame()
            DevReload.afterFrame()
            Viewport.update(ok, scale)
            GL30.glBindFramebuffer(GL30.GL_READ_FRAMEBUFFER, prevRead)
            GL30.glBindFramebuffer(GL30.GL_DRAW_FRAMEBUFFER, prevDraw)
            if (!ok && !failedLogged) { failedLogged = true; PanelLibGpui.LOG.error("native overlay failed; see [panel-gpui] lines in the log") }
            setCursor(if (gameFocus) 0 else Native.cursor())
        } catch (t: Throwable) {
            if (!failedLogged) { failedLogged = true; PanelLibGpui.LOG.error("overlay render failed", t) }
        }
    }

    private fun setCursor(kind: Int) {
        if (kind == lastCursor) return
        lastCursor = kind
        Compat.setCursor(kind)
    }

    @JvmStatic fun cursorKind() = lastCursor
}
