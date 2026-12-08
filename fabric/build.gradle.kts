import org.gradle.internal.os.OperatingSystem

// Per-version build script: applied to versions/<mc>/ for every Minecraft version in settings.gradle.kts.
plugins {
    id("fabric-loom")
    id("org.jetbrains.kotlin.jvm")
    `maven-publish`
}

val mcVersion: String = stonecutter.current.version
val is26x: Boolean = mcVersion.substringBefore('.').toInt() >= 26
val javaVer: Int = if (is26x) 25 else 21
group = "dev.harrison"
version = property("mod_version") as String
base { archivesName.set("panel-lib-gpui-mc$mcVersion") }

repositories {
    maven("https://maven.fabricmc.net/") { name = "Fabric" }
    mavenCentral()
}

dependencies {
    // 26.x ships unobfuscated: no mappings and no remapping, so mods are plain implementation dependencies.
    val modImpl = if (is26x) "implementation" else "modImplementation"
    minecraft("com.mojang:minecraft:$mcVersion")
    if (!is26x) add("mappings", loom.officialMojangMappings())
    add(modImpl, "net.fabricmc:fabric-loader:${property("fabric_loader")}")
    add(modImpl, "net.fabricmc.fabric-api:fabric-api:${property("deps.fabric_api")}")
    add(modImpl, "net.fabricmc:fabric-language-kotlin:${property("flk")}")
    // MC-Inspector (MCP host: screenshots + input injection) for in-game verification. Dev runtime only, and only when
    // its jars are present locally in libs/<mc>/ (not committed). Loom does not load jar-in-jar mods from local files
    // in dev, so the jars nested in MC-Inspector sit next to it in the same folder.
    val dev = rootProject.file("libs/$mcVersion")
    if (dev.isDirectory) {
        val mods = fileTree(dev) { include("MC-Inspector-*.jar", "panel-lib-*.jar") }
        val libs = fileTree(dev) { include("imgui-*.jar", "rhino-*.jar") }
        add(if (is26x) "localRuntime" else "modLocalRuntime", mods)
        add("localRuntime", libs)
    }
}

// ---- native host: the cargo build lives in the root project; each version copies its output -------------------
val nativeDir = rootProject.file("../native")
val nativeProfile = (findProperty("native_profile") as String?) ?: "release"
val os = OperatingSystem.current()
val arch = System.getProperty("os.arch").let { if (it == "aarch64" || it == "arm64") "aarch64" else "x86_64" }
val osTag = when { os.isMacOsX -> "macos"; os.isWindows -> "windows"; else -> "linux" }
val libName = when { os.isMacOsX -> "libpanel_host.dylib"; os.isWindows -> "panel_host.dll"; else -> "libpanel_host.so" }
val generatedNatives = layout.buildDirectory.dir("generated/natives")

// -PextraNatives=<dir>: also bundle prebuilt libraries for other platforms, laid out as
// <dir>/natives/<os>-<arch>/<lib> (os: macos | linux | windows, arch: aarch64 | x86_64). The building platform's
// library always comes from this build's cargo output.
val extraNatives = (findProperty("extraNatives") as String?)?.let { file(it) }
val copyNatives by tasks.registering(Copy::class) {
    dependsOn(rootProject.tasks.named("cargoBuild"))
    from(nativeDir.resolve("target/$nativeProfile/$libName")) { into("natives/$osTag-$arch") }
    if (extraNatives != null) {
        from(extraNatives) { include("natives/*/*"); exclude("natives/$osTag-$arch/**") }
    }
    into(generatedNatives)
}

sourceSets.main { resources.srcDir(generatedNatives) }
// The sources jar reads the same resource dirs: order it after copyNatives and leave the binary out.
tasks.withType<Jar>().matching { it.name == "sourcesJar" }.configureEach {
    dependsOn(copyNatives)
    exclude("natives/**")
}
val mcCompat = property("mod.mc_compat") as String
tasks.processResources {
    dependsOn(copyNatives)
    val props = mapOf(
        "version" to project.version,
        "minecraft_compat" to mcCompat,
        "java_version" to javaVer.toString(),
    )
    inputs.properties(props)
    filesMatching("fabric.mod.json") { expand(props) }
    filesMatching("*.mixins.json") { expand("mixin_java" to "JAVA_$javaVer") }
}

loom {
    runs {
        named("client") {
            client()
            configName = "Fabric Client ($mcVersion)"
            ideConfigGenerated(stonecutter.current.isActive)
            // One run folder per version: options.txt and worlds do not survive a downgrade.
            runDir("../../run/$mcVersion")
            // Native hot reload: load the cargo output directly and reload it when it changes (see DevReload).
            vmArg("-Dpanellib.gpui.devNative=" + nativeDir.resolve("target/$nativeProfile/$libName").absolutePath)
            vmArg("-Dpanellib.gpui.demos=true")
            // -PquickPlayWorld=<save name> loads that world straight from launch.
            providers.gradleProperty("quickPlayWorld").orNull?.let { programArgs("--quickPlaySingleplayer", it) }
            // -PgpuiDriver=<file>: dev test driver commands (see DevDriver).
            providers.gradleProperty("gpuiDriver").orNull?.let { vmArg("-Dpanellib.gpui.driver=$it") }
        }
    }
}

java {
    withSourcesJar()
    sourceCompatibility = JavaVersion.toVersion(javaVer)
    targetCompatibility = JavaVersion.toVersion(javaVer)
    toolchain { languageVersion = JavaLanguageVersion.of(javaVer) }
}
kotlin { jvmToolchain(javaVer) }

// `./gradlew publishAllToMavenLocal` -> dev.harrison:panel-lib-gpui-mc<mc>:<version> (the mod jar with the native
// library for the building platform). Dependent mods: modImplementation (implementation on 26.x) + include.
publishing {
    publications {
        create<MavenPublication>("mod") {
            artifactId = "panel-lib-gpui-mc$mcVersion"
            from(components["java"])
        }
    }
    // -PdistRepo=<dir>: publishAllToDist writes a Maven repository there (for hand-built multi-platform releases).
    (findProperty("distRepo") as String?)?.let { dir -> repositories { maven { name = "dist"; url = uri(file(dir)) } } }
}
