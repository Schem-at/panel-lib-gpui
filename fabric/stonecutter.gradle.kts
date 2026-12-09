import org.gradle.api.publish.maven.MavenPublication
import org.gradle.internal.os.OperatingSystem
import org.gradle.jvm.tasks.Jar

plugins {
    id("dev.kikugie.stonecutter")
    // Loom 1.16 handles the 26.x unobfuscated scheme; Kotlin >= 2.3 reads Java 25 class files.
    id("fabric-loom") version "1.16-SNAPSHOT" apply false
    id("org.jetbrains.kotlin.jvm") version "2.4.0" apply false
    `maven-publish`
}

group = "dev.harrison"
version = property("mod_version") as String

// The version the working tree is switched to. Change with: ./gradlew "Set active project to <version>"
stonecutter active "1.21.11"

val buildableVersions = listOf("1.21.8", "1.21.9", "1.21.10", "1.21.11", "26.1", "26.2", "26.3")

// ---- native host (Rust cdylib): built once, packaged as separate Minecraft-independent Fabric mods -----------
val nativeDir = rootProject.file("../native")
val nativeProfile = (findProperty("native_profile") as String?) ?: "release"
val cargoFeatures = (findProperty("cargo_features") as String?)?.trim()?.takeIf { it.isNotEmpty() }
val currentOs = OperatingSystem.current()
val currentArch = System.getProperty("os.arch").let { if (it == "aarch64" || it == "arm64") "aarch64" else "x86_64" }
val currentOsTag = when { currentOs.isMacOsX -> "macos"; currentOs.isWindows -> "windows"; else -> "linux" }
val currentPlatform = "$currentOsTag-$currentArch"
val libName = when { currentOs.isMacOsX -> "libpanel_host.dylib"; currentOs.isWindows -> "panel_host.dll"; else -> "libpanel_host.so" }

val checkHostAbi = tasks.register("checkHostAbi") {
    group = "verification"
    description = "Checks that Native.HOST_ABI (Java) and native_view::HOST_ABI (Rust) match."
    val javaFile = rootProject.file("src/main/java/dev/harrison/panellibgpui/bridge/Native.java")
    val rustFile = nativeDir.resolve("crates/panel_host/src/native_view.rs")
    inputs.files(javaFile, rustFile)
    doLast {
        val javaAbi = Regex("""public\s+static\s+final\s+int\s+HOST_ABI\s*=\s*(\d+)\s*;""")
            .find(javaFile.readText())?.groupValues?.get(1)?.toInt()
            ?: error("Could not find HOST_ABI in ${javaFile.path}")
        val rustAbi = Regex("""pub\s+const\s+HOST_ABI:\s*i32\s*=\s*(\d+)\s*;""")
            .find(rustFile.readText())?.groupValues?.get(1)?.toInt()
            ?: error("Could not find HOST_ABI in ${rustFile.path}")
        if (javaAbi != rustAbi) {
            error("HOST_ABI mismatch: Native.java has $javaAbi, native_view.rs has $rustAbi")
        }
    }
}

val cargoBuild = tasks.register<Exec>("cargoBuild") {
    group = "build"
    description = "Builds the panel_host native library with cargo."
    dependsOn(checkHostAbi)
    workingDir = nativeDir
    val cmd = mutableListOf("cargo", "build", "-p", "panel_host", "--lib")
    if (nativeProfile == "release") cmd += "--release"
    if (cargoFeatures != null) cmd += listOf("--features", cargoFeatures)
    commandLine(cmd)
    inputs.property("nativeProfile", nativeProfile)
    inputs.property("cargoFeatures", cargoFeatures ?: "")
    // Everything cargo builds from (the vendored gpui-component too), so Gradle reruns cargo when any of it changes.
    inputs.dir(nativeDir.resolve("crates"))
    inputs.dir(nativeDir.resolve("vendor"))
    inputs.files(nativeDir.resolve("Cargo.toml"), nativeDir.resolve("Cargo.lock"))
    outputs.file(nativeDir.resolve("target/$nativeProfile/$libName"))
}

// -PextraNatives=<dir>: also package prebuilt libraries for other platforms, laid out as
// <dir>/natives/<os>-<arch>/<lib>. The building platform always comes from this build's cargo output.
val extraNatives = (findProperty("extraNatives") as String?)?.let { rootProject.file(it) }
val nativePlatforms = listOf(
    "linux-x86_64" to "libpanel_host.so",
    "macos-aarch64" to "libpanel_host.dylib",
    "macos-x86_64" to "libpanel_host.dylib",
    "windows-x86_64" to "panel_host.dll",
)

val nativeJarTasks = mutableListOf<TaskProvider<Jar>>()
val nativePubNames = mutableListOf<String>()

for ((platform, platLib) in nativePlatforms) {
    val isCurrent = platform == currentPlatform
    val stagedLib = extraNatives?.resolve("natives/$platform/$platLib")?.takeIf { it.isFile }
    if (!isCurrent && stagedLib == null) continue

    val suffix = platform.split("-", "_").joinToString("") { it.replaceFirstChar(Char::uppercase) }
    val modId = "panellib_gpui_natives_${platform.replace('-', '_')}"
    val modJsonOut = layout.buildDirectory.file("generated/natives-mod/$platform/fabric.mod.json")
    val modVer = project.version.toString()

    val writeModJson = tasks.register("writeNativesModJson$suffix") {
        inputs.property("modId", modId)
        inputs.property("version", modVer)
        inputs.property("platform", platform)
        outputs.file(modJsonOut)
        doLast {
            val f = modJsonOut.get().asFile
            f.parentFile.mkdirs()
            f.writeText(
                """
                {
                  "schemaVersion": 1,
                  "id": "$modId",
                  "version": "$modVer",
                  "name": "panel-lib (GPUI) Natives ($platform)",
                  "description": "Native host library for panel-lib-gpui on $platform.",
                  "authors": ["Harrison"],
                  "license": "MIT",
                  "environment": "client",
                  "depends": {
                    "fabricloader": ">=0.16.0"
                  },
                  "custom": {
                    "modmenu": {
                      "parent": "panellib_gpui",
                      "badges": ["library"]
                    }
                  }
                }
                """.trimIndent() + "\n"
            )
        }
    }

    val jarTask = tasks.register<Jar>("nativesJar$suffix") {
        group = "build"
        description = "Builds the stock natives Fabric mod jar for $platform."
        dependsOn(writeModJson)
        if (isCurrent) dependsOn(cargoBuild)
        archiveBaseName.set("panel-lib-gpui-natives-$platform")
        archiveVersion.set(modVer)
        destinationDirectory.set(layout.buildDirectory.dir("libs"))
        from(modJsonOut)
        val libSource = if (isCurrent) nativeDir.resolve("target/$nativeProfile/$platLib") else stagedLib!!
        from(libSource) { into("natives/$platform") }
        from(rootProject.file("../LICENSE"), rootProject.file("../THIRD_PARTY_NOTICES.md"))
    }
    nativeJarTasks += jarTask

    val pubName = "natives$suffix"
    nativePubNames += pubName
    publishing {
        publications {
            create<MavenPublication>(pubName) {
                groupId = "dev.harrison"
                artifactId = "panel-lib-gpui-natives-$platform"
                version = modVer
                artifact(jarTask)
            }
        }
    }
}

publishing {
    (findProperty("distRepo") as String?)?.let { dir ->
        repositories { maven { name = "dist"; url = uri(rootProject.file(dir)) } }
    }
}

val buildNatives = tasks.register("buildNatives") {
    group = "build"
    description = "Builds the stock natives mod jar(s) for available platforms."
    nativeJarTasks.forEach { dependsOn(it) }
}

tasks.register("buildAllVersions") {
    group = "build"
    description = "Builds the mod jar for every supported Minecraft version and the stock natives mod jar(s)."
    dependsOn(buildNatives)
    buildableVersions.forEach { dependsOn(":$it:build") }
}

tasks.register("publishAllToMavenLocal") {
    group = "publishing"
    description = "Publishes core jars (panel-lib-gpui-mc<version>) and available natives jars to Maven local."
    buildableVersions.forEach { dependsOn(":$it:publishToMavenLocal") }
    nativePubNames.forEach { dependsOn("publish${it.replaceFirstChar(Char::uppercase)}PublicationToMavenLocal") }
}

tasks.register("publishAllToDist") {
    group = "publishing"
    description = "Publishes core jars and available natives jars to the Maven repository at -PdistRepo=<dir>."
    buildableVersions.forEach { dependsOn(":$it:publishModPublicationToDistRepository") }
    nativePubNames.forEach { dependsOn("publish${it.replaceFirstChar(Char::uppercase)}PublicationToDistRepository") }
}

// `./gradlew runClient` runs only the active version (a bare name would match every version's runClient).
val activeVersion: String = (stonecutter.current ?: stonecutter.vcsVersion).project
tasks.register("runClient") {
    group = "fabric"
    description = "Runs the active Minecraft version's client ($activeVersion)."
    dependsOn(":$activeVersion:runClient")
}

stonecutter parameters {
    replacements {
        // Mojang mappings renamed ResourceLocation -> Identifier in 1.21.11.
        string(current.parsed >= "1.21.11") {
            replace("ResourceLocation", "Identifier")
        }
        // 26.3 moved the render backend out of blaze3d into com.mojang.renderpearl and swapped GLFW for SDL3.
        string(current.parsed >= "26.3") {
            replace("com.mojang.blaze3d.opengl.GlTexture", "com.mojang.renderpearl.backend.opengl.GlTexture")
            replace("com.mojang.blaze3d.opengl.GlSurface", "com.mojang.renderpearl.backend.opengl.GlSurface")
            replace("InputConstants.Type.KEYSYM", "InputConstants.Type.KEYBOARD")
        }
    }
}
