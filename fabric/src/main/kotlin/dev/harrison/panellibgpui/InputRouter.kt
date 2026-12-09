package dev.harrison.panellibgpui

import dev.harrison.panellibgpui.bridge.Native
import net.minecraft.client.Minecraft

/**
 * Input routing, same contract as panel-lib's mixins:
 *  - a press goes to the UI only when the overlay is focused and an occluding UI surface is under the cursor;
 *    a press on the game area enters game focus (and is consumed);
 *  - a release is consumed only if its press was captured;
 *  - scroll passes to the game unless the cursor is over UI;
 *  - keys pass to the game unless a text input is focused; Escape is intercepted while the overlay is visible.
 */
object InputRouter {
    private val capturedButtons = BooleanArray(8)
    private val capturedKeys = HashSet<Int>()
    /** Keys whose press a mod's overlay key handler consumed: their release is swallowed too. */
    private val hookKeys = HashSet<Int>()
    private val mc get() = Minecraft.getInstance()

    private fun ready() = Native.isLoaded()
    private fun anyButtonCaptured(): Boolean = capturedButtons.any { it }

    @JvmStatic fun onMove(x: Double, y: Double) {
        if (ready() && Overlay.isVisible() && !Overlay.gameFocus) Native.mouseMove(x.toFloat(), y.toFloat())
    }

    /** @return true to cancel Minecraft's handling. */
    @JvmStatic fun onButton(button: Int, action: Int, mods: Int): Boolean {
        if (!ready() || button !in capturedButtons.indices) return false
        if (action == Compat.RELEASE) {
            if (!capturedButtons[button]) return false
            capturedButtons[button] = false
            Native.mouseMove(mc.mouseHandler.xpos().toFloat(), mc.mouseHandler.ypos().toFloat())
            Native.mouseButton(button, false, mods)
            return true
        }
        if (!Overlay.isFocused()) return false
        val x = mc.mouseHandler.xpos().toFloat()
        val y = mc.mouseHandler.ypos().toFloat()
        Native.mouseMove(x, y)
        if (!anyButtonCaptured() && !Native.wantsMouse(x, y)) {
            if (action == Compat.PRESS) Overlay.enterGameFocus()
            return true
        }
        capturedButtons[button] = true
        Native.mouseButton(button, true, mods)
        return true
    }

    @JvmStatic fun onScroll(dx: Double, dy: Double): Boolean {
        if (!ready() || !Overlay.isFocused()) return false
        val x = mc.mouseHandler.xpos().toFloat()
        val y = mc.mouseHandler.ypos().toFloat()
        if (!anyButtonCaptured() && !Native.wantsMouse(x, y)) return false
        Native.mouseMove(x, y)
        Native.scroll(dx.toFloat(), dy.toFloat())
        return true
    }

    /** @param key GLFW key code; -1 for a key GLFW has no code for (left to Minecraft). */
    @JvmStatic fun onKey(key: Int, action: Int, mods: Int): Boolean {
        if (!ready() || key < 0) return false
        if (action == Compat.RELEASE && hookKeys.remove(key)) return true
        // A library modal wins over everything underneath (including a focused native view).
        if (Registry.modal != null) {
            if (key == Compat.KEY_ESCAPE && action != Compat.RELEASE && Overlay.isVisible()) {
                Overlay.onEscape()
                return true
            }
            if (action == Compat.RELEASE) {
                if (!capturedKeys.remove(key)) return false
                if (!Native.nativeFocused()) Native.key(key, 0, mods)
                return true
            }
            if (!Overlay.isFocused()) return false
            capturedKeys += key
            // Only forward once focus has left any native view (guards the window before the next setTree).
            if (!Native.nativeFocused()) Native.key(key, action, mods)
            return true
        }
        // A focused native view (Ui.nativeView) sees each key first; panel-lib's and mods' keys get what it leaves.
        val toView = action != Compat.RELEASE && Overlay.isFocused() && Native.nativeFocused()
        if (toView && Native.key(key, action, mods)) {
            capturedKeys += key
            return true
        }
        // Mods' overlay key handlers: keys no text input takes (and Escape, which never types).
        if (action != Compat.RELEASE && Overlay.isFocused() && (key == Compat.KEY_ESCAPE || !Native.wantsKeyboard()) &&
            Registry.overlayKey(key, mods)) {
            hookKeys += key
            return true
        }
        if (key == Compat.KEY_ESCAPE && action != Compat.RELEASE && Overlay.isVisible()) {
            Overlay.onEscape()
            return true
        }
        if (action == Compat.RELEASE) {
            if (!capturedKeys.remove(key)) return false
            Native.key(key, 0, mods)
            return true
        }
        if (!Overlay.isFocused() || !Native.wantsKeyboard()) return false
        capturedKeys += key
        if (!toView) Native.key(key, action, mods)
        return true
    }

    @JvmStatic fun onChar(codepoint: Int): Boolean {
        if (!ready() || !Overlay.isFocused()) return false
        if (Registry.modal != null) {
            if (!Native.nativeFocused() && Native.wantsKeyboard()) Native.text(String(Character.toChars(codepoint)))
            return true
        }
        if (!Native.wantsKeyboard()) return false
        Native.text(String(Character.toChars(codepoint)))
        return true
    }

    fun releaseAll() {
        for (b in capturedButtons.indices) if (capturedButtons[b]) { capturedButtons[b] = false; if (ready()) Native.mouseButton(b, false, 0) }
        capturedKeys.clear()
        hookKeys.clear()
    }
}
