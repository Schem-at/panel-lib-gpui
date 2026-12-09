package dev.harrison.panellibgpui.bridge;

import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;

/**
 * JNI surface of the Rust panel_host library. Every method must be called on Minecraft's render thread
 * (the thread that owns the GL context). The host initialises lazily inside the first {@link #frame}.
 */
public final class Native {
    private static volatile boolean loaded;
    private static volatile boolean devNativeLoaded;
    private static volatile String loadError;

    private Native() {}

    private static int generation;

    /** Dev builds: the cargo output this JVM loads (and hot-reloads) when no extended host or natives mod is present. */
    public static final String DEV_NATIVE = System.getProperty("panellib.gpui.devNative");

    /**
     * The JNI and tree protocol version this jar speaks (native_view::HOST_ABI).
     *
     * Contract: bump this constant (and HOST_ABI in native/crates/panel_host/src/native_view.rs)
     * whenever JNI method signatures, the UI tree / command / event JSON protocol, or native-view
     * semantics change incompatibly. Every candidate native library (extended hosts, stock natives
     * mods, and dev builds) is checked against this value on load and refused if it differs.
     */
    public static final int HOST_ABI = 2;
    private static volatile String hostOwner;
    private static volatile String extendedError;
    private static volatile int extendedAbi = -1;
    private static volatile String stockError;
    private static volatile int stockAbi = -1;

    public static boolean isLoaded() { return loaded; }
    /** True when the library was loaded from {@link #DEV_NATIVE} (eligible for hot reload). */
    public static boolean isDevNative() { return devNativeLoaded; }
    /** The mod whose extended host is loaded, or null for panel-lib's own. */
    public static String hostOwner() { return hostOwner; }
    /** Why a mod's extended host was refused, or null. */
    public static String extendedError() { return extendedError; }
    /** The ABI reported by a refused extended host, or -1 if refusal was not an ABI mismatch. */
    public static int extendedAbi() { return extendedAbi; }
    /** Why the stock natives mod (or dev native) failed or was refused, or null. */
    public static String stockError() { return stockError; }
    /** The ABI reported by a refused stock natives mod (or dev native), or -1 if not an ABI mismatch. */
    public static int stockAbi() { return stockAbi; }

    /** "macos-aarch64", "windows-x86_64", "linux-x86_64"...: the natives/ directory for this machine. */
    public static String platformDir() {
        String os = System.getProperty("os.name").toLowerCase();
        String arch = System.getProperty("os.arch");
        arch = (arch.equals("aarch64") || arch.equals("arm64")) ? "aarch64" : "x86_64";
        return (os.contains("mac") ? "macos" : os.contains("win") ? "windows" : "linux") + "-" + arch;
    }

    /** Player-facing platform name, e.g. "Windows x64", "macOS Apple Silicon", "Linux x64". */
    public static String platformLabel() {
        String p = platformDir();
        return switch (p) {
            case "windows-x86_64" -> "Windows x64";
            case "windows-aarch64" -> "Windows ARM64";
            case "linux-x86_64" -> "Linux x64";
            case "linux-aarch64" -> "Linux ARM64";
            case "macos-aarch64" -> "macOS Apple Silicon";
            case "macos-x86_64" -> "macOS Intel";
            default -> p;
        };
    }

    /** Fabric mod id of the stock natives mod for this machine, e.g. "panellib_gpui_natives_linux_x86_64". */
    public static String nativesModId() {
        return "panellib_gpui_natives_" + platformDir().replace('-', '_');
    }

    /** Maven coordinates (without version) of the stock natives artifact for this machine. */
    public static String nativesArtifact() {
        return "dev.harrison:panel-lib-gpui-natives-" + platformDir();
    }

    /** The platform's file name for a native library: "panel_host" -> libpanel_host.dylib, panel_host.dll, libpanel_host.so. */
    public static String libFile(String base) {
        String os = System.getProperty("os.name").toLowerCase();
        return os.contains("mac") ? "lib" + base + ".dylib" : os.contains("win") ? base + ".dll" : "lib" + base + ".so";
    }

    /**
     * Loads a mod's extended host (panel_host plus the mod's native views) in place of panel-lib's own. False when it
     * fails or speaks another {@link #HOST_ABI}; {@link #load(Path)} then loads panel-lib's stock host, whose
     * JNI_OnLoad binds the methods below again.
     */
    public static synchronized boolean loadExtended(Path src, String owner) {
        if (loaded) return false;
        extendedError = null;
        extendedAbi = -1;
        try {
            loadCopy(src);
            int abi = hostAbi();
            if (abi != HOST_ABI) {
                extendedAbi = abi;
                extendedError = "built for panel-lib ABI " + abi + ", this panel-lib is ABI " + HOST_ABI;
                return false;
            }
            loaded = true;
            hostOwner = owner;
            return true;
        } catch (Throwable t) {
            extendedError = t.toString();
            return false;
        }
    }
    public static String loadError() { return loadError; }

    public static synchronized void load() {
        load(null);
    }

    /**
     * Loads the stock panel_host library: first from {@code stockNative} (found inside the platform's natives mod),
     * else from {@link #DEV_NATIVE} (dev builds). Every candidate passes the {@link #HOST_ABI} handshake. If none
     * is usable, records a descriptive {@link #loadError()}.
     */
    public static synchronized void load(Path stockNative) {
        if (loaded || loadError != null) return;
        stockError = null;
        stockAbi = -1;
        try {
            if (stockNative != null) {
                loadCopy(stockNative);
                int abi = hostAbi();
                if (abi != HOST_ABI) {
                    stockAbi = abi;
                    stockError = "built for panel-lib ABI " + abi + ", this panel-lib is ABI " + HOST_ABI;
                    loadError = "stock natives mod " + nativesModId() + " (" + nativesArtifact() + ") refused: " + stockError;
                    return;
                }
                loaded = true;
                return;
            }
            if (DEV_NATIVE != null && Files.isRegularFile(Path.of(DEV_NATIVE))) {
                loadCopy(Path.of(DEV_NATIVE));
                int abi = hostAbi();
                if (abi != HOST_ABI) {
                    stockAbi = abi;
                    stockError = "built for panel-lib ABI " + abi + ", this panel-lib is ABI " + HOST_ABI;
                    loadError = "dev native host " + DEV_NATIVE + " refused: " + stockError;
                    return;
                }
                loaded = true;
                devNativeLoaded = true;
                return;
            }
            String platform = platformDir();
            loadError = "no native host for " + platform + ": include " + nativesArtifact()
                    + " (mod " + nativesModId() + ") or ship an extended host for " + platform;
        } catch (Throwable t) {
            stockError = t.toString();
            loadError = t.toString();
        }
    }

    /**
     * Loads a private copy of a native library. Each copy gets a unique path so the OS maps a fresh image;
     * its JNI_OnLoad re-binds every native method below to the new code. The old image stays mapped (never
     * unloaded) because gpui may still hold pointers into it; its host must be shut down first.
     */
    public static synchronized void loadCopy(Path src) throws java.io.IOException {
        String name = src.getFileName().toString();
        int dot = name.lastIndexOf('.');
        String stem = dot >= 0 ? name.substring(0, dot) : name;
        String ext = dot >= 0 ? name.substring(dot) : "";
        Path dir = Files.createTempDirectory("panellib-gpui");
        Path file = dir.resolve(stem + "-" + (++generation) + ext);
        Files.copy(src, file, StandardCopyOption.REPLACE_EXISTING);
        file.toFile().deleteOnExit();
        dir.toFile().deleteOnExit();
        System.load(file.toAbsolutePath().toString());
    }

    /** Pump gpui and draw the overlay into the currently bound framebuffer. False if the host failed. */
    public static native boolean frame(float logicalWidth, float logicalHeight, float scale);
    /**
     * Like {@link #frame} but into the native side's own framebuffer of pw x ph device pixels, read back into
     * {@code out} (direct, at least pw * ph * 4 bytes): RGBA8, premultiplied alpha, bottom row first. For renderers
     * without an OpenGL default framebuffer; an OpenGL context of the caller's must be current.
     */
    public static native int frameOffscreen(float w, float h, float scale, int pw, int ph, java.nio.ByteBuffer out, boolean force);
    /** GetProcAddress of the caller's GL context (e.g. SDL_GL_GetProcAddress); call before the first frame. */
    public static native void setGlProcAddress(long getProcAddress);
    public static native void setTree(String json);
    public static native String pollEvents();
    public static native void mouseMove(float x, float y);
    public static native boolean mouseButton(int button, boolean pressed, int mods);
    public static native boolean scroll(float dx, float dy);
    /** action: 0 release, 1 press, 2 repeat (GLFW). */
    public static native boolean key(int key, int action, int mods);
    public static native boolean text(String text);
    public static native boolean wantsMouse(float x, float y);
    public static native boolean wantsKeyboard();
    public static native int cursor();
    public static native void blur();
    public static native String topPanel();
    public static native String debug();
    public static native void shutdown();
    /** Layout operation (see protocol.rs Command); returns JSON for queries such as export, else null. */
    public static native String command(String json);
    /** "x,y,w,h" of the game panel in logical px while panels are docked, else null. */
    public static native String gameViewport();
    /** {@link #HOST_ABI} of the loaded library. */
    public static native int hostAbi();
    /** JSON array of the native view kinds the loaded host registers. */
    public static native String nativeViewKinds();
    /** True while keyboard focus is inside a native view. */
    public static native boolean nativeFocused();
    /**
     * Register or replace a binary image accessible to native views via {@code panel_host::native_view::image(key)}.
     * {@code bgra} must be a direct {@link java.nio.ByteBuffer} holding at least {@code width * height * 4} bytes of
     * straight (non-premultiplied) BGRA8 pixels, row-major top-down, starting at byte 0.
     */
    public static native boolean putNativeImage(String key, int width, int height, java.nio.ByteBuffer bgra);
    /** Remove a native image registered under {@code key} and schedule its GPU atlas slot to be freed. */
    public static native boolean removeNativeImage(String key);
}
