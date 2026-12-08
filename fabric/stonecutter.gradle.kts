import org.gradle.internal.os.OperatingSystem

plugins {
    id("dev.kikugie.stonecutter")
    // Loom 1.16 handles the 26.x unobfuscated scheme; Kotlin >= 2.3 reads Java 25 class files.
    id("fabric-loom") version "1.16-SNAPSHOT" apply false
    id("org.jetbrains.kotlin.jvm") version "2.4.0" apply false
}

// The version the working tree is switched to. Change with: ./gradlew "Set active project to <version>"
stonecutter active "1.21.11"

val buildableVersions = listOf("1.21.8", "1.21.9", "1.21.10", "1.21.11", "26.1", "26.2", "26.3")

tasks.register("buildAllVersions") {
    group = "build"
    description = "Builds the mod jar for every supported Minecraft version."
    buildableVersions.forEach { dependsOn(":$it:build") }
}

tasks.register("publishAllToMavenLocal") {
    group = "publishing"
    description = "Publishes dev.harrison:panel-lib-gpui-mc<version> for every supported Minecraft version."
    buildableVersions.forEach { dependsOn(":$it:publishToMavenLocal") }
}

tasks.register("publishAllToDist") {
    group = "publishing"
    description = "Publishes every supported Minecraft version to the Maven repository at -PdistRepo=<dir>."
    buildableVersions.forEach { dependsOn(":$it:publishModPublicationToDistRepository") }
}

// `./gradlew runClient` runs only the active version (a bare name would match every version's runClient).
val activeVersion: String = (stonecutter.current ?: stonecutter.vcsVersion).project
tasks.register("runClient") {
    group = "fabric"
    description = "Runs the active Minecraft version's client ($activeVersion)."
    dependsOn(":$activeVersion:runClient")
}

// ---- native host (Rust cdylib): built once, shared by every version -------------------------------------------
val nativeDir = rootProject.file("../native")
val nativeProfile = (findProperty("native_profile") as String?) ?: "release"
val libName = OperatingSystem.current().let {
    when { it.isMacOsX -> "libpanel_host.dylib"; it.isWindows -> "panel_host.dll"; else -> "libpanel_host.so" }
}
tasks.register<Exec>("cargoBuild") {
    group = "build"
    description = "Builds the panel_host native library with cargo."
    workingDir = nativeDir
    commandLine(listOfNotNull("cargo", "build", "-p", "panel_host", "--lib", if (nativeProfile == "release") "--release" else null))
    // Everything cargo builds from (the vendored gpui-component too), so Gradle reruns cargo when any of it changes.
    inputs.dir(nativeDir.resolve("crates"))
    inputs.dir(nativeDir.resolve("vendor"))
    inputs.files(nativeDir.resolve("Cargo.toml"), nativeDir.resolve("Cargo.lock"))
    outputs.file(nativeDir.resolve("target/$nativeProfile/$libName"))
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
