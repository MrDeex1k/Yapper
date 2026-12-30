plugins {
    kotlin("multiplatform")
    kotlin("plugin.serialization")
    id("com.android.kotlin.multiplatform.library")
}

/** Native code cannot read files of the repository, so a shared JSON file becomes a constant. */
fun jsonConstant(task: String, file: String, constant: String) = tasks.register(task) {
    val source = layout.projectDirectory.file("../../../packages/api/$file")
    val target = layout.buildDirectory.dir("generated/$task")
    inputs.file(source)
    outputs.dir(target)
    doLast {
        val json = source.asFile.readText().replace("$", "\${'$'}")
        target.get().file("$constant.kt").asFile
            .writeText("package yapper\n\ninternal const val $constant = \"\"\"$json\"\"\"\n")
    }
}

val eventExamples = jsonConstant("generateEventExamples", "event-examples.json", "EVENT_EXAMPLES")
val reactionChoices = jsonConstant("generateReactionChoices", "reactions.json", "REACTION_CHOICES")

// The Android host-test lint model reads generated commonTest sources as well.
tasks.matching { it.name.contains("AndroidHostTest") && it.name.contains("lint", ignoreCase = true) }.configureEach {
    dependsOn(eventExamples)
}

kotlin {
    android {
        namespace = "pl.yapper.mobile.shared"
        compileSdk {
            version = release(37) { minorApiLevel = 1 }
        }
        minSdk = 26
        withHostTest {}
    }
    listOf(iosArm64(), iosSimulatorArm64()).forEach { target ->
        target.binaries.framework {
            baseName = "YapperShared"
            isStatic = true
        }
    }

    sourceSets {
        commonMain {
            kotlin.srcDir(reactionChoices)
            dependencies {
                implementation("io.ktor:ktor-client-core:3.6.3")
                implementation("io.ktor:ktor-client-websockets:3.6.3")
                implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.11.0")
                implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.13.0")
            }
        }
        androidMain.dependencies { implementation("io.ktor:ktor-client-okhttp:3.6.3") }
        iosMain.dependencies { implementation("io.ktor:ktor-client-darwin:3.6.3") }
        commonTest {
            kotlin.srcDir(eventExamples)
            dependencies {
                implementation(kotlin("test"))
                implementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.11.0")
            }
        }
    }
}
