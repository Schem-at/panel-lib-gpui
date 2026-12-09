package dev.harrison.panellibgpui

import com.mojang.blaze3d.opengl.GlTexture
import dev.harrison.panellibgpui.bridge.Native
import net.minecraft.client.Minecraft
import org.lwjgl.opengl.GL11
import org.lwjgl.opengl.GL30
import kotlin.math.roundToInt

/**
 * The game as a dock panel: while panels are docked, Minecraft renders at the size of the dock's centre
 * (the game panel) and the frame is blitted into exactly that rectangle, so docks sit beside the world
 * instead of covering it. Works by shrinking the window's logical framebuffer size (what resizeDisplay,
 * the render targets and the GUI scale read); a real window resize resets it and the next frame re-applies.
 * Vanilla screens (inventory, pause) suspend the overlay, so they get the whole window back.
 */
object Viewport {
    private val mc get() = Minecraft.getInstance()
    /** Override in framebuffer px; 0 = off. */
    private var ow = 0
    private var oh = 0
    /** Game panel rect in logical px (x, y, w, h). */
    private var rect: FloatArray? = null
    private var fbo = 0
    private val colorMaskBuf = java.nio.ByteBuffer.allocateDirect(16)
    private val clearColorBuf = FloatArray(4)

    @JvmStatic fun active() = ow > 0

    /** The game panel's rect in logical px while the game is shrunk into it, else null. */
    @JvmStatic fun gameRect(): FloatArray? = if (ow > 0) rect else null

    private fun realSize(): Pair<Int, Int> = Compat.framebufferSize()

    /** After the overlay drew: adopt the game panel's current rect for the next frame. */
    fun update(enabled: Boolean, scale: Float) {
        val r = if (enabled && Native.isLoaded()) Native.gameViewport()?.split(',')?.mapNotNull { it.toFloatOrNull() }?.takeIf { it.size == 4 } else null
        rect = r?.toFloatArray()
        val nw = r?.let { (it[2] * scale).roundToInt() } ?: 0
        val nh = r?.let { (it[3] * scale).roundToInt() } ?: 0
        val win = mc.window
        if (nw > 0) {
            if (nw != ow || nh != oh || win.width != nw || win.height != nh) {
                ow = nw; oh = nh
                win.width = nw; win.height = nh
                Compat.resizeDisplay()
            }
        } else if (ow > 0) {
            ow = 0; oh = 0
            val (fw, fh) = realSize()
            win.width = fw; win.height = fh
            Compat.resizeDisplay()
        }
    }

    /** At flipFrame HEAD, before the overlay draws: put the game frame into the game panel's rectangle. */
    fun present(scale: Float) {
        val r = rect ?: return
        if (ow == 0) return
        val tex = Compat.mainTarget().colorTexture as? GlTexture ?: return
        val (_, fbH) = realSize()
        val tw = Compat.mainTarget().width; val th = Compat.mainTarget().height
        val x0 = (r[0] * scale).roundToInt(); val x1 = x0 + (r[2] * scale).roundToInt()
        val y1 = fbH - (r[1] * scale).roundToInt(); val y0 = y1 - (r[3] * scale).roundToInt()

        val scissor = GL11.glIsEnabled(GL11.GL_SCISSOR_TEST)
        colorMaskBuf.clear()
        GL11.glGetBooleanv(GL11.GL_COLOR_WRITEMASK, colorMaskBuf)
        GL11.glGetFloatv(GL11.GL_COLOR_CLEAR_VALUE, clearColorBuf)
        GL11.glDisable(GL11.GL_SCISSOR_TEST)
        GL11.glColorMask(true, true, true, true)
        GL30.glBindFramebuffer(GL30.GL_DRAW_FRAMEBUFFER, 0)
        // Vanilla already presented the (smaller) frame at the bottom-left; clear it away.
        GL11.glClearColor(0.05f, 0.06f, 0.08f, 1f)
        GL11.glClear(GL11.GL_COLOR_BUFFER_BIT)
        if (fbo == 0) fbo = GL30.glGenFramebuffers()
        GL30.glBindFramebuffer(GL30.GL_READ_FRAMEBUFFER, fbo)
        GL30.glFramebufferTexture2D(GL30.GL_READ_FRAMEBUFFER, GL30.GL_COLOR_ATTACHMENT0, GL11.GL_TEXTURE_2D, tex.glId(), 0)
        val filter = if (tw == x1 - x0 && th == y1 - y0) GL11.GL_NEAREST else GL11.GL_LINEAR
        GL30.glBlitFramebuffer(0, 0, tw, th, x0, y0, x1, y1, GL11.GL_COLOR_BUFFER_BIT, filter)
        GL30.glFramebufferTexture2D(GL30.GL_READ_FRAMEBUFFER, GL30.GL_COLOR_ATTACHMENT0, GL11.GL_TEXTURE_2D, 0, 0)
        GL11.glClearColor(clearColorBuf[0], clearColorBuf[1], clearColorBuf[2], clearColorBuf[3])
        GL11.glColorMask(colorMaskBuf.get(0) != 0.toByte(), colorMaskBuf.get(1) != 0.toByte(), colorMaskBuf.get(2) != 0.toByte(), colorMaskBuf.get(3) != 0.toByte())
        if (scissor) GL11.glEnable(GL11.GL_SCISSOR_TEST)
    }

    fun debug() = "{\"active\":" + active() + ",\"size\":[" + ow + "," + oh + "],\"rect\":" + (rect?.joinToString(",", "[", "]") ?: "null") + "}"
}
