plugins {
    kotlin("multiplatform")
    kotlin("plugin.serialization")
    id("com.android.kotlin.multiplatform.library")
}

/** Native tests cannot read files of the repository, so the shared examples become a constant. */
val eventExamples = tasks.register("generateEventExamples") {
    val source = layout.projectDirectory.file("../../../packages/api/event-examples.json")
    val target = layout.buildDirectory.dir("generated/eventExamples")
    inputs.file(source)
    outputs.dir(target)
    doLast {
        val json = source.asFile.readText().replace("$", "\${'$'}")
        target.get().file("EventExamples.kt").asFile
            .writeText("package yapper\n\ninternal const val EVENT_EXAMPLES = \"\"\"$json\"\"\"\n")
    }
}

kotlin {
    android {
        namespace = "pl.yapper.mobile.shared"
        compileSdk {
            version = release(37) { minorApiLevel = 1 }
        }
        minSdk = 26
    }
    listOf(iosArm64(), iosSimulatorArm64()).forEach { target ->
        target.binaries.framework {
            baseName = "YapperShared"
            isStatic = true
        }
    }

    sourceSets {
        commonMain.dependencies {
            implementation("io.ktor:ktor-client-core:3.6.3")
            implementation("io.ktor:ktor-client-websockets:3.6.3")
            implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.11.0")
            implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.13.0")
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
