package dev.harrison.panellibgpui

import net.minecraft.ChatFormatting
import net.minecraft.client.Minecraft
import net.minecraft.network.chat.Component
//? if >=26.3 {
/*import com.mojang.blaze3d.systems.RenderSystem
import org.lwjgl.sdl.SDLMouse
import org.lwjgl.sdl.SDLVideo
*///?} else {
import org.lwjgl.glfw.GLFW
//?}

/**
 * What differs between the window systems of the supported Minecraft versions: GLFW up to 26.2, SDL3 from 26.3.
 * Input reaches InputRouter and the native host in GLFW numbering on every version, so neither knows which one
 * is underneath.
 */
object Compat {
    // GLFW numbering, used by InputRouter and the native host on every version.
    const val RELEASE = 0
    const val PRESS = 1
    const val REPEAT = 2
    const val KEY_ESCAPE = 256
    const val KEY_J = 74

    private val mc get() = Minecraft.getInstance()

    /** The native window: a GLFWwindow* up to 26.2, an SDL_Window* from 26.3. */
    @JvmStatic fun windowHandle(): Long =
        //? if >=1.21.9 {
        mc.window.handle()
        //?} else {
        /*mc.window.window
        *///?}

    /** The window's framebuffer size in pixels (Window.width/height may hold the game panel's override). */
    @JvmStatic fun framebufferSize(): Pair<Int, Int> {
        val w = IntArray(1)
        val h = IntArray(1)
        //? if >=26.3 {
        /*org.lwjgl.system.MemoryStack.stackPush().use { stack ->
            val bw = stack.mallocInt(1)
            val bh = stack.mallocInt(1)
            SDLVideo.SDL_GetWindowSizeInPixels(windowHandle(), bw, bh)
            w[0] = bw.get(0)
            h[0] = bh.get(0)
        }
        *///?} else {
        GLFW.glfwGetFramebufferSize(windowHandle(), w, h)
        //?}
        return w[0] to h[0]
    }

    /** The open vanilla screen, if any (moved to Gui in 26.2). */
    @JvmStatic fun screen(): net.minecraft.client.gui.screens.Screen? =
        //? if >=26.2 {
        /*mc.gui.screen()
        *///?} else {
        mc.screen
        //?}

    /** The main colour target the world and HUD render into (moved to GameRenderer in 26.2). */
    /** Minecraft's renderer: "OpenGL", or on 26.3+ whichever backend it chose ("Vulkan"). */
    @JvmStatic fun rendererName(): String {
        //? if >=26.3 {
        /*return com.mojang.blaze3d.systems.RenderSystem.getDevice().deviceInfo.backendName()
        *///?} else {
        return "OpenGL"
        //?}
    }

    @JvmStatic fun mainTarget(): com.mojang.blaze3d.pipeline.RenderTarget =
        //? if >=26.2 {
        /*mc.gameRenderer.mainRenderTarget()
        *///?} else {
        mc.mainRenderTarget
        //?}

    /** Re-layout after Window.width/height changed (resizeDisplay became resizeGui in 26.1). */
    @JvmStatic fun resizeDisplay() {
        //? if >=26.1 {
        /*mc.resizeGui()
        *///?} else {
        mc.resizeDisplay()
        //?}
    }

    /** The path of a registry key's id (ResourceKey.location() became identifier() in 1.21.11). */
    @JvmStatic fun keyPath(key: net.minecraft.resources.ResourceKey<*>): String =
        //? if >=1.21.11 {
        key.identifier().path
        //?} else {
        /*key.location().path
        *///?}

    /** Vanilla HUD hidden (F1). */
    @JvmStatic var hudHidden: Boolean
        //? if >=26.2 {
        /*get() = mc.gui.hud.isHidden
        set(v) { if (v != mc.gui.hud.isHidden) mc.gui.hud.toggle() }
        *///?} else {
        get() = mc.options.hideGui
        set(v) { mc.options.hideGui = v }
        //?}

    /** Ticks into the current overworld day (0..23999). */
    @JvmStatic fun timeOfDay(level: net.minecraft.world.level.Level): Int =
        //? if >=26.1 {
        /*(level.overworldClockTime % 24000).toInt()
        *///?} else {
        (level.dayTime % 24000).toInt()
        //?}

    /** The graphics API Minecraft is rendering with. Only 26.3 can run on something other than OpenGL. */
    @JvmStatic fun graphicsBackend(): String =
        //? if >=26.3 {
        /*RenderSystem.tryGetDevice()?.deviceInfo?.backendName() ?: "unknown"
        *///?} else {
        "OpenGL"
        //?}

    @JvmStatic fun isOpenGl(): Boolean = graphicsBackend().contains("OpenGL", ignoreCase = true)

    /** Show a plain-text system message to the player in chat; returns true if a player was in-world to receive it. */
    @JvmStatic fun showPlayerMessage(message: String): Boolean {
        val player = mc.player ?: return false
        val text = Component.literal(message).withStyle(ChatFormatting.RED)
        //? if >=26.1 {
        /*player.sendSystemMessage(text)
        *///?} else {
        player.displayClientMessage(text, false)
        //?}
        return true
    }

    private val cursors = HashMap<Int, Long>()

    /** Cursor kinds from the native host: 0 default, 1 text, 2 pointer, 3 left-right, 4 up-down, 5 crosshair. */
    @JvmStatic fun setCursor(kind: Int) {
        //? if >=26.3 {
        /*val shape = when (kind) {
            1 -> SDLMouse.SDL_SYSTEM_CURSOR_TEXT
            2 -> SDLMouse.SDL_SYSTEM_CURSOR_POINTER
            3 -> SDLMouse.SDL_SYSTEM_CURSOR_EW_RESIZE
            4 -> SDLMouse.SDL_SYSTEM_CURSOR_NS_RESIZE
            5 -> SDLMouse.SDL_SYSTEM_CURSOR_CROSSHAIR
            else -> SDLMouse.SDL_SYSTEM_CURSOR_DEFAULT
        }
        SDLMouse.SDL_SetCursor(cursors.getOrPut(shape) { SDLMouse.SDL_CreateSystemCursor(shape) })
        *///?} else {
        val shape = when (kind) {
            1 -> GLFW.GLFW_IBEAM_CURSOR
            2 -> GLFW.GLFW_HAND_CURSOR
            3 -> GLFW.GLFW_HRESIZE_CURSOR
            4 -> GLFW.GLFW_VRESIZE_CURSOR
            5 -> GLFW.GLFW_CROSSHAIR_CURSOR
            else -> 0
        }
        val cursor = if (shape == 0) 0L else cursors.getOrPut(shape) { GLFW.glfwCreateStandardCursor(shape) }
        GLFW.glfwSetCursor(windowHandle(), cursor)
        //?}
    }

    //? if >=26.3 {
    /*// SDL3 reports keys as USB HID scancodes, mouse buttons from 1 (1 left, 2 middle, 3 right), key repeat as -1 and
    // modifiers as SDL_Keymod bits.
    @JvmStatic fun key(k: Int): Int = SdlKeys.toGlfw(k)
    @JvmStatic fun action(a: Int): Int = if (a < 0) REPEAT else a
    @JvmStatic fun button(b: Int): Int = when (b) { 1 -> 0; 2 -> 2; 3 -> 1; else -> b - 1 }
    @JvmStatic fun mods(m: Int): Int = SdlKeys.modsToGlfw(m)
    /** A GLFW key code as this version's InputConstants key code (for key binding defaults). */
    @JvmStatic fun nativeKey(glfwKey: Int): Int = SdlKeys.fromGlfw(glfwKey)
    /** GLFW modifier bits as this version's KeyEvent modifiers (the dev driver's chords). */
    @JvmStatic fun nativeMods(glfwMods: Int): Int = SdlKeys.modsFromGlfw(glfwMods)
    *///?} else {
    @JvmStatic fun key(k: Int): Int = k
    @JvmStatic fun action(a: Int): Int = a
    @JvmStatic fun button(b: Int): Int = b
    @JvmStatic fun mods(m: Int): Int = m
    /** A GLFW key code as this version's InputConstants key code (for key binding defaults). */
    @JvmStatic fun nativeKey(glfwKey: Int): Int = glfwKey
    /** GLFW modifier bits as this version's KeyEvent modifiers (the dev driver's chords). */
    @JvmStatic fun nativeMods(glfwMods: Int): Int = glfwMods
    //?}
}

/** SDL3 scancode and modifier translation to GLFW numbering (used on 26.3+; plain data, compiled everywhere). */
internal object SdlKeys {
    private val toGlfw = IntArray(232).also { t ->
        for (i in 0 until 26) t[4 + i] = 65 + i                    // A..Z
        for (i in 0 until 9) t[30 + i] = 49 + i                    // 1..9
        t[39] = 48                                                 // 0
        val pairs = intArrayOf(
            40, 257, 41, 256, 42, 259, 43, 258, 44, 32,            // Enter, Escape, Backspace, Tab, Space
            45, 45, 46, 61, 47, 91, 48, 93, 49, 92,                // - = [ ] \
            51, 59, 52, 39, 53, 96, 54, 44, 55, 46, 56, 47,        // ; ' ` , . /
            57, 280, 70, 283, 71, 281, 72, 284,                    // Caps lock, Print screen, Scroll lock, Pause
            73, 260, 74, 268, 75, 266, 76, 261, 77, 269, 78, 267,  // Insert, Home, Page up, Delete, End, Page down
            79, 262, 80, 263, 81, 264, 82, 265,                    // Right, Left, Down, Up
            83, 282, 84, 331, 85, 332, 86, 333, 87, 334, 88, 335,  // Num lock, keypad / * - + Enter
            98, 320, 99, 330, 103, 336, 101, 348, 100, 162,        // Keypad 0 . =, Menu, non-US backslash
            224, 341, 225, 340, 226, 342, 227, 343,                // Left Ctrl, Shift, Alt, Super
            228, 345, 229, 344, 230, 346, 231, 347,                // Right Ctrl, Shift, Alt, Super
        )
        for (i in pairs.indices step 2) t[pairs[i]] = pairs[i + 1]
        for (i in 0 until 12) t[58 + i] = 290 + i                  // F1..F12
        for (i in 0 until 12) t[104 + i] = 302 + i                 // F13..F24
        for (i in 0 until 9) t[89 + i] = 321 + i                   // Keypad 1..9
    }

    /** GLFW key for an SDL scancode, or -1 when GLFW has no equivalent. */
    fun toGlfw(scancode: Int): Int = toGlfw.getOrNull(scancode)?.takeIf { it != 0 } ?: -1

    /** SDL scancode for a GLFW key, or -1. */
    fun fromGlfw(glfwKey: Int): Int = toGlfw.indexOf(glfwKey).takeIf { it > 0 } ?: -1

    fun modsToGlfw(m: Int): Int {
        var r = 0
        if (m and 0x0003 != 0) r = r or 0x01   // Shift
        if (m and 0x00c0 != 0) r = r or 0x02   // Ctrl
        if (m and 0x0300 != 0) r = r or 0x04   // Alt
        if (m and 0x0c00 != 0) r = r or 0x08   // Super (Cmd)
        if (m and 0x2000 != 0) r = r or 0x10   // Caps lock
        if (m and 0x1000 != 0) r = r or 0x20   // Num lock
        return r
    }

    /** The left-hand SDL_Keymod bit for each GLFW modifier bit. */
    fun modsFromGlfw(m: Int): Int {
        var r = 0
        if (m and 0x01 != 0) r = r or 0x0001
        if (m and 0x02 != 0) r = r or 0x0040
        if (m and 0x04 != 0) r = r or 0x0100
        if (m and 0x08 != 0) r = r or 0x0400
        if (m and 0x10 != 0) r = r or 0x2000
        if (m and 0x20 != 0) r = r or 0x1000
        return r
    }
}
