package dev.harrison.panellibgpui

//? if >=26.3 {
/*import com.mojang.blaze3d.systems.RenderSystem
import com.mojang.renderpearl.api.GpuFormat
import com.mojang.renderpearl.api.pipeline.BlendFunction
import com.mojang.renderpearl.api.pipeline.ColorTargetState
import com.mojang.renderpearl.api.pipeline.PrimitiveTopology
import com.mojang.renderpearl.api.pipeline.RenderPipeline
import com.mojang.renderpearl.api.textures.FilterMode
import com.mojang.renderpearl.api.textures.GpuTexture
import com.mojang.renderpearl.api.textures.GpuTextureView
import dev.harrison.panellibgpui.bridge.Native
import net.minecraft.client.Minecraft
import com.mojang.blaze3d.platform.NativeImage
import net.minecraft.client.renderer.BindGroupLayouts
import net.minecraft.client.renderer.RenderPipelines
import net.minecraft.resources.Identifier
import org.lwjgl.sdl.SDLError
import org.lwjgl.sdl.SDLVideo
import org.lwjgl.system.MemoryUtil
import java.io.File
import java.nio.ByteBuffer
import java.util.Optional
import kotlin.math.roundToInt

// The overlay when Minecraft does not render with OpenGL (26.3's Vulkan backend). gpui keeps its OpenGL renderer: it
// draws into a framebuffer of a hidden OpenGL context of our own (an SDL window), the pixels are read back, uploaded
// to a texture through Minecraft's renderer API and blended onto the main render target right before Minecraft blits
// that to the window (FrameMixin). Costs one read-back and one upload per frame while the overlay is visible.
internal object OffscreenOverlay {
    @JvmStatic val active: Boolean by lazy { backend() != "OpenGL" }

    private fun backend() = RenderSystem.getDevice().deviceInfo.backendName()

    private var window = 0L

    // SDL delivers our hidden window's events (e.g. its size) through the same queue as Minecraft's, and
    // Minecraft's Window does not check which window an event is for (WindowEventMixin drops ours).
    @JvmStatic fun isOwnWindow(handle: Long) = handle != 0L && handle == window
    private var context = 0L
    private var broken = false
    private var pixels: ByteBuffer? = null
    private var texture: GpuTexture? = null
    private var view: GpuTextureView? = null

    // A full-screen triangle sampling our texture, blended with premultiplied alpha (what gpui's renderer writes).
    private val pipeline: RenderPipeline by lazy {
        RenderPipeline.builder(RenderPipelines.GLOBALS_SNIPPET)
            .withLocation(Identifier.fromNamespaceAndPath("panellib_gpui", "pipeline/overlay_composite"))
            .withVertexShader("core/screenquad")
            .withFragmentShader("core/blit_screen")
            .withBindGroupLayout(BindGroupLayouts.IN_SAMPLER)
            .withColorTargetState(ColorTargetState(Optional.of(BlendFunction.TRANSLUCENT_PREMULTIPLIED_ALPHA), GpuFormat.RGBA8_UNORM, 15))
            .withPrimitiveTopology(PrimitiveTopology.TRIANGLES)
            .build()
    }

    private fun makeCurrent(): Boolean {
        if (context != 0L) return SDLVideo.SDL_GL_MakeCurrent(window, context)
        if (broken) return false
        SDLVideo.SDL_GL_SetAttribute(SDLVideo.SDL_GL_CONTEXT_MAJOR_VERSION, 3)
        SDLVideo.SDL_GL_SetAttribute(SDLVideo.SDL_GL_CONTEXT_MINOR_VERSION, 3)
        SDLVideo.SDL_GL_SetAttribute(SDLVideo.SDL_GL_CONTEXT_PROFILE_MASK, SDLVideo.SDL_GL_CONTEXT_PROFILE_CORE)
        SDLVideo.SDL_GL_SetAttribute(SDLVideo.SDL_GL_CONTEXT_FLAGS, SDLVideo.SDL_GL_CONTEXT_FORWARD_COMPATIBLE_FLAG)
        window = SDLVideo.SDL_CreateWindow("panel-lib-gpui", 16, 16, SDLVideo.SDL_WINDOW_OPENGL or SDLVideo.SDL_WINDOW_HIDDEN)
        if (window != 0L) context = SDLVideo.SDL_GL_CreateContext(window)
        if (context == 0L || !SDLVideo.SDL_GL_MakeCurrent(window, context)) {
            broken = true
            PanelLibGpui.LOG.error("no OpenGL context for the overlay (Minecraft renders with {}): {}", backend(), SDLError.SDL_GetError())
            return false
        }
        PanelLibGpui.LOG.info("overlay renders offscreen and is composited (Minecraft renders with {})", backend())
        return true
    }

    // Docked panels: a window-size texture holding the background, the game frame at the game panel's place and the
    // overlay; Minecraft blits it to the window instead of its main render target (FrameMixin, swapchainView).
    private var composite: GpuTexture? = null
    private var compositeView: GpuTextureView? = null
    private var useComposite = false
    private val dockBackground = org.joml.Vector4f(0.05f, 0.06f, 0.08f, 1f)

    /** What Minecraft should blit to the window this frame: [original] unless panels are docked. */
    @JvmStatic fun swapchainView(original: GpuTextureView): GpuTextureView =
        if (useComposite) compositeView ?: original else original

    /** Start of every frame's swapchain blit, before the overlay draws (or not). */
    @JvmStatic fun beginFrame() { useComposite = false }

    // Draws the overlay right before Minecraft blits its frame to the window: onto the main render target, or with
    // docked panels into the composite texture next to the game frame.
    @JvmStatic fun frame(logicalWidth: Int, logicalHeight: Int, scale: Float): Boolean {
        val target = Minecraft.getInstance().gameRenderer.mainRenderTarget()
        val targetView = target.colorTextureView ?: return false
        val targetTex = target.colorTexture ?: return false
        val (pw, ph) = Compat.framebufferSize()
        if (pw <= 0 || ph <= 0 || !makeCurrent()) return false
        // Every frame: a hot-reloaded native library starts without it.
        Native.setGlProcAddress(SDLVideo.Functions.GL_GetProcAddress)
        val need = pw * ph * 4
        val buf = pixels?.takeIf { it.capacity() >= need } ?: run {
            pixels?.let(MemoryUtil::memFree)
            MemoryUtil.memAlloc(need).also { pixels = it }
        }
        buf.clear()
        val device = RenderSystem.getDevice()
        var tex = texture
        val fresh = tex == null || tex.getWidth(0) != pw || tex.getHeight(0) != ph
        // 2: gpui only re-presented its last scene, which the texture already holds: no read-back, no upload.
        val drawn = Native.frameOffscreen(logicalWidth.toFloat(), logicalHeight.toFloat(), scale, pw, ph, buf, fresh)
        if (drawn == 0) return false
        if (fresh) {
            view?.close()
            tex?.close()
            tex = device.createTexture("panel-lib-gpui overlay", GpuTexture.USAGE_COPY_DST or GpuTexture.USAGE_TEXTURE_BINDING, GpuFormat.RGBA8_UNORM, pw, ph, 1, 1)
            texture = tex
            view = device.createTextureView(tex)
        }
        val encoder = device.createCommandEncoder()
        if (drawn == 1) {
            buf.limit(need)
            encoder.writeToTexture(tex!!, buf, 0, 0, 0, 0, pw, ph)
        }

        val rect = Viewport.gameRect()
        val dest: GpuTextureView
        val shotTex: GpuTexture
        if (rect != null) {
            var comp = composite
            if (comp == null || comp.getWidth(0) != pw || comp.getHeight(0) != ph || comp.format != targetTex.format) {
                compositeView?.close()
                comp?.close()
                comp = device.createTexture("panel-lib-gpui docked frame", GpuTexture.USAGE_COPY_DST or GpuTexture.USAGE_COPY_SRC or
                    GpuTexture.USAGE_TEXTURE_BINDING or GpuTexture.USAGE_RENDER_ATTACHMENT, targetTex.format, pw, ph, 1, 1)
                composite = comp
                compositeView = device.createTextureView(comp)
            }
            encoder.clearColorTexture(comp, dockBackground)
            // The game renders at exactly the game panel's size (Viewport), so it is copied 1:1. Rows start at the
            // bottom, as in OpenGL.
            val x0 = (rect[0] * scale).roundToInt()
            val y0 = ph - ((rect[1] + rect[3]) * scale).roundToInt()
            val w = minOf(target.width, pw - x0)
            val h = minOf(target.height, ph - y0)
            if (x0 >= 0 && y0 >= 0 && w > 0 && h > 0) encoder.copyTextureToTexture(targetTex, comp, 0, x0, y0, 0, 0, w, h)
            dest = compositeView!!
            shotTex = comp
            useComposite = true
        } else {
            dest = targetView
            shotTex = targetTex
        }
        encoder.createRenderPass({ "panel-lib-gpui overlay" }, dest, Optional.empty()).use { pass ->
            pass.setPipeline(RenderSystem.getCompiledPipeline(pipeline))
            RenderSystem.bindDefaultUniforms(pass)
            pass.setUniform("InSampler", view!!, RenderSystem.getSamplerCache().getClampToEdge(FilterMode.NEAREST))
            pass.draw(3, 1, 0, 0)
        }
        DevDriver.takePendingShot()?.let { path -> saveTexture(shotTex, path) }
        return true
    }

    /** Captures a requested dev-driver screenshot from the main target when the native host did not load. */
    fun capturePendingShot() {
        val path = DevDriver.takePendingShot() ?: return
        val tex = Compat.mainTarget().colorTexture ?: return
        saveTexture(tex, path)
    }

    /** Saves a texture as a PNG once the GPU has copied it out (rows start at the bottom). */
    private fun saveTexture(tex: GpuTexture, path: String) {
        val device = RenderSystem.getDevice()
        val w = tex.getWidth(0)
        val h = tex.getHeight(0)
        val bytes = tex.format.blockSize()
        val buffer = device.createBuffer({ "panel-lib-gpui shot" }, 9, w.toLong() * h * bytes)
        device.createCommandEncoder().copyTextureToBuffer(tex, buffer, 0L, {
            buffer.map(true, false).use { read ->
                NativeImage(w, h, false).use { img ->
                    for (y in 0 until h) for (x in 0 until w)
                        img.setPixelABGR(x, h - y - 1, read.data().getInt((x + y * w) * bytes) or (0xFF shl 24))
                    img.writeToFile(File(path))
                }
            }
            buffer.close()
            PanelLibGpui.LOG.info("[driver] shot {} ({}x{})", path, w, h)
        }, 0)
    }
}
*///?}
