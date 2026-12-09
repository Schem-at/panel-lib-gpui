# panel-lib-gpui

In-game UI panels for Minecraft (Fabric) mods, drawn by [gpui](https://crates.io/crates/gpui), the GPU UI framework
from the Zed editor. A mod describes its panels with a small Kotlin builder. A native host renders them inside
Minecraft's frame: floating, docked beside the world, or tabbed. Each mod can bring its own theme, and panels from
several mods mix on one screen.

Minecraft 1.21.8 – 1.21.11 and 26.1 – 26.3, with both the OpenGL and Vulkan backends of 26.3, on macOS, Linux and
Windows. Status: prototype. The API may still change.

![Four mods open at once, each in its own theme: waypoints docked left, a console docked at the bottom, a materials checklist, a quest journal and a radar floating](docs/media/hero.png)

## Mix and match

Every mod registers itself with its own toolbar menu, panels and theme. Here four separate example mods are open
together. Each one's panels keep their look whether they float, dock, or sit next to another mod's panels.

![Opening panels from four mods through the toolbar, then applying a layout that docks two of them](docs/media/mix-and-match.gif)

## Themes per mod

A theme is a handful of colours plus a corner radius and an opacity. The rest is derived, including hover and active
states, inputs, sliders, switches, selects, tables and charts. Changing `mod.theme` takes effect on the next frame.
Below, a Theme Studio panel restyles itself while the quest journal next to it keeps its own theme.

![Theme Studio switching between presets, accents and corner radii while another mod's panel stays unchanged](docs/media/theme-studio.gif)

![The same panel in the six built-in presets: Default, Daylight, Parchment, Terminal, Frost and Neon](docs/media/themes.png)

```kotlin
class Wayfinder : PanelLibGpuiEntrypoint {
    override fun init(api: PanelLibGpuiApi) {
        val mod = api.registerMod("wayfinder", "Wayfinder", Icons.COMPASS)
        mod.theme = Theme.FROST
        // or your own: Theme(accent = "#4cc2ff", surface = "#1b2433", text = "#e8f1ff", radius = 14f, opacity = 0.82f)
        mod.panel("list", "Waypoints", 300f, 560f, icon = Icons.LOCATION) {
            text("Hello")
            button("add", "Add here", "primary") { /* ... */ }
        }
    }
}
```

`Theme` fields: `accent`, `surface`, `surfaceAlt`, `surfaceRaised`, `border`, `text`, `textDim`, `radius`, `opacity`,
and for fuller looks `font` ("Inter" or the bundled "OpenMono"), `titleWeight`, `borderStrong`, `textFaint`, `accentFill`,
`accentFillHover`, `accentText`, `positive`, `negative`, `series` (chart colours) and three style switches: `flat`
(no panel shadow, outlined buttons whose outline darkens on hover, dashed dividers), `dots` (dot-grid backgrounds,
dot-matrix chart fills, dotted sparklines) and `capsLabels` (tracked small-capital section labels led by an accent dot).
Unset fields fall back to the default dark theme. Unset surfaces are derived from `surface` (lighter steps on a dark
surface, darker on a light one). A mod's toolbar menu, its docked tab groups (while one of its panels is the active
tab) and dialogs it opens with `mod.confirm` use its theme; the shared toolbar keeps the default look.

`Theme.OPENSCHEMATIC` and `Theme.OPENSCHEMATIC_DARK` are a flat, documentation-like look in OpenMono with a single red
accent, built from these switches.

![OpenSchematic light: panels, dock, menu and dialog, before and after](docs/media/openschematic/compare-light.png)

## Example apps

These are artificial mods written for this README (`fabric/src/main/kotlin/.../demo/Examples.kt`). They only load in
this project's dev runs. Each one works on live game data.

**Wayfinder** (Frost): waypoints with live distance and bearing, and a radar that turns with the player.

![Turning the camera updates bearings and the radar; adding a waypoint at the player's position](docs/media/wayfinder.gif)

**Builder's Ledger** (Parchment): a material checklist counted from the real inventory. Here the items come in through
another mod's console.

![Giving items from the console fills the checklist; hiding finished rows; switching project](docs/media/ledger.gif)

**Tickwatch** (Terminal): a console that runs commands and logs chat, plus tick timings.

![Switching to night and a thunderstorm from the console buttons, with live MSPT chart](docs/media/tickwatch.gif)

**Chronicle** (Neon): a quest journal with checkboxes, objectives that complete themselves from game state, and notes.

![Ticking objectives, a quest completing when items arrive, then the notes tab](docs/media/chronicle.gif)

## Docking

Drag a panel's title to the left, right or bottom edge to dock it, drag tabs between docks, or pop a docked panel back
out. While anything is docked, the game renders into the remaining space instead of being covered.
`api.applyLayout(Layout(...))` sets a whole arrangement from code, and `panel.activate()` opens a panel and brings it
to the front (selecting its tab and expanding its dock if docked, or raising it if floating) without disturbing
user-resized dock sizes.

![Docking three panels to the left, bottom and right, then floating one again](docs/media/docking.gif)

## Widgets

`text`, `heading`, `tag`, `badge`, key/value, `progress`, `stat` tiles with sparklines; `row`, `column`, `columns`,
`grid`, `card`, `collapsible`, `tabs`, `scroll`; `button`, `checkbox`, `switch`, text fields (multiline, masked),
`slider`, `radio`, `select`, `swatches`; sortable `table`, `tree`, `log`; line, bar, gauge, donut and heatmap charts;
`image` (any GL texture, e.g. a live game view or a schematic preview) and `interactiveImage`; `clickable` cards,
tooltips and confirm dialogs. Font Awesome icons (`Icons.*`) work inside any label. The UI font is Inter.

![The built-in widget gallery: images, inputs, charts and data tabs](docs/media/widget-gallery.png)

![The Dashboards demo: player, minimap, console, performance and entity panels docked around the game](docs/media/dashboards.png)

![A confirm dialog over the game](docs/media/confirm-modal.png)

## Using it from another mod

```sh
cd fabric && ./gradlew publishAllToMavenLocal
```

The core mod (`dev.harrison:panel-lib-gpui-mc<minecraft version>:<version>`) carries no native libraries. Stock
natives ship as separate, Minecraft-independent Fabric mods, one per platform:
`dev.harrison:panel-lib-gpui-natives-<platform>:<version>` (`linux-x86_64`, `macos-aarch64`, `macos-x86_64`,
`windows-x86_64`). A normal mod depends on the core and includes all four natives mods (adding a `panellib_gpui`
entrypoint implementing `PanelLibGpuiEntrypoint`):

```kotlin
val modImpl = if (is26x) "implementation" else "modImplementation"
val modRun = if (is26x) "runtimeOnly" else "modRuntimeOnly"
add(modImpl, "dev.harrison:panel-lib-gpui-mc$mcVersion:$panelLibVersion")
include("dev.harrison:panel-lib-gpui-mc$mcVersion:$panelLibVersion")
for (p in listOf("linux-x86_64", "macos-aarch64", "macos-x86_64", "windows-x86_64")) {
    val dep = "dev.harrison:panel-lib-gpui-natives-$p:$panelLibVersion"
    add(modRun, dep)
    include(dep)
}
```

A mod that ships its own extended host includes only the platforms it does not build itself; see
[docs/native-views.md](docs/native-views.md).

A local build produces the core jars and the natives mod for the building machine. For a multi-platform release, build
`panel_host` on each platform, lay the libraries out as `<dir>/natives/<os>-<arch>/<lib>` (`macos-aarch64`,
`macos-x86_64`, `linux-x86_64`, `windows-x86_64`) and pass `-PextraNatives=<dir>`;
`./gradlew publishAllToDist -PdistRepo=<dir>` writes the core jars and all four natives mods to a Maven repository.

## Building and running

* Game: `cd fabric && ./gradlew :<version>:runClient`. Press **J** to toggle the overlay.
  `-PquickPlayWorld=<save>` loads a world at launch.
* All versions: `./gradlew buildAllVersions`. Sources are kept in 1.21.11 form with
  [Stonecutter](https://stonecutter.kikugie.dev/), and `Compat.kt` holds the per-version calls.
* Windows: Rust with the MSVC build tools (Visual Studio Build Tools, "Desktop development with C++"); text goes
  through DirectWrite.
* Native host only: `cd native && cargo build --release -p panel_host --lib`. A dev client picks up a rebuilt library
  within about a second (hot reload keeps the dock layout).
* Vulkan (26.3): gpui renders with OpenGL in a hidden context of its own. Its frame is read back and blended onto
  Minecraft's frame, only when gpui painted something new. `--graphicsBackend vulkan` forces the backend.

See [docs/architecture.md](docs/architecture.md) for the design.

## Testing

* `-PgpuiDriver=<file>` (or `-Dpanellib.gpui.driver=<file>`) makes a dev client run commands appended to that file:
  input (`key`, `text`, `click`, `tap`, `glide`, `drag`, `type`), panels (`open`, `close`, `dock`, `place`),
  `run <command>`, `wait`, `state`, `shot`, and `record <file> [fps]` for raw frames. `-Dpanellib.gpui.cursor=true`
  draws a pointer for recordings. See `DevDriver.kt`.
* `scripts/smoke.py` starts one client per Minecraft version in parallel (MC-Inspector's `fleet.py`), drives the demo
  panel on each and checks the reported state; 26.3 runs once with OpenGL and once with Vulkan.
  `scripts/remote-smoke.sh <ssh host>` runs it on a Linux machine and copies the screenshots back;
  `scripts/remote-smoke-windows.sh [-J jump] <ssh host>` does the same on Windows (OpenSSH), starting the clients in
  the signed-in user's desktop session.
* `cd native && cargo run -p panel_host --bin overlay_test -- /tmp` renders the host headless.

## Diagnostics

Three seconds after the first panel is docked, the native host logs a single summary of redrawn docked overlay frame
time and random memory latency to `latest.log` (and if slowness sets in later, logs one follow-up `over 10 s` line the
first time a sliding 10 s window of per-second docked medians has at least 6 slow seconds ≥ 6 ms):

```text
[panel-lib] docked frame 2.1 ms median over 3 s (normal); memory latency 112 ns min / 120 ns median
```

Memory latency is the minimum of three disjoint 16 MiB random pointer-chasing passes (filtering out transient spikes).
When the 3 s docked frame median is at least 6 ms:

* **Memory min ≥ 170 ns** logs `SLOW MEMORY MODE` — an environment slowdown (most commonly a virtual machine backing
  guest RAM with 4 KB host pages, where nested page walks make docked panels render ~5× slower than on bare metal).
* **Memory min < 170 ns** logs `SLOW FRAMES, memory normal` — a genuine panel-lib performance issue worth reporting.

To test a machine outside Minecraft/JVM, build and run the standalone headless benchmark
(`cd native && cargo build --release -p panel_host --bin dock_bench`, then run `dock_bench`), which prints a
`BENCH ... frame_p50=... chase_min_ns=... chase_med_ns=... verdict=normal|SLOW_MEMORY|SLOW_FRAMES` line and the same
plain summary.

## Licence

MIT, see [LICENSE](LICENSE). Bundled third-party code and fonts keep their own licences, listed in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
