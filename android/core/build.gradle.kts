import org.jetbrains.kotlin.gradle.dsl.JvmTarget
import javax.inject.Inject

// Everything below the UI, platform-neutral. The Rust core's Kotlin bindings are generated here
// from a host build of crates/ffi (UniFFI's library mode) and load the library through JNA: the
// tests run against the host library, and :app ships the Android libraries cargo-ndk builds.
plugins {
    alias(libs.plugins.kotlin.jvm)
}

java {
    sourceCompatibility = JavaVersion.VERSION_17
    targetCompatibility = JavaVersion.VERSION_17
}

kotlin {
    compilerOptions {
        jvmTarget.set(JvmTarget.JVM_17)
    }
}

// the repository, the cargo workspace's root, whose shared/ and web/public/ the tests read
val repositoryDir: File = rootProject.file("..")
val cargoSources = files(
    fileTree(repositoryDir.resolve("crates/core/src")),
    fileTree(repositoryDir.resolve("crates/ffi/src")),
    repositoryDir.resolve("crates/core/Cargo.toml"),
    repositoryDir.resolve("crates/ffi/Cargo.toml"),
    repositoryDir.resolve("crates/ffi/uniffi.toml"),
    repositoryDir.resolve("Cargo.lock"),
)
// CARGO_TARGET_DIR when set, as when a worktree shares the main checkout's
val cargoTargetDir: File = providers.environmentVariable("CARGO_TARGET_DIR").orNull?.let(::File)
    ?: repositoryDir.resolve("target")
val hostLibrary: File = cargoTargetDir.resolve("debug/" + System.mapLibraryName("scenic_ffi"))
val bindgen: File = cargoTargetDir.resolve("debug/uniffi-bindgen")

// JNA's name for this machine (com.sun.jna.Platform.RESOURCE_PREFIX), for the desktops Rust
// builds on
val hostResourcePrefix: String = run {
    val os = when (val osName = System.getProperty("os.name")) {
        "Mac OS X" -> "darwin"
        else -> osName.lowercase()
    }
    val arch = when (val osArch = System.getProperty("os.arch")) {
        "amd64", "x86_64" -> "x86-64"
        else -> osArch
    }
    "$os-$arch"
}

// The dev profile, which builds in about a minute: the workspace optimizes scenic-core in it.
val cargoBuild = tasks.register<Exec>("cargoBuild") {
    description = "Builds the host library of the UniFFI bindings and their generator with cargo."
    workingDir = repositoryDir
    commandLine("cargo", "build", "--locked", "-p", "scenic-ffi", "--features", "bindgen")
    inputs.files(cargoSources).withPathSensitivity(PathSensitivity.RELATIVE)
    outputs.files(hostLibrary, bindgen)
}

/** Generates the Kotlin bindings from the host library, in UniFFI's library mode. */
abstract class GenerateBindings @Inject constructor(
    private val exec: ExecOperations,
    private val fileSystem: FileSystemOperations,
) : DefaultTask() {
    @get:InputFile
    @get:PathSensitive(PathSensitivity.NAME_ONLY)
    abstract val library: RegularFileProperty

    @get:InputFile
    @get:PathSensitive(PathSensitivity.NAME_ONLY)
    abstract val generator: RegularFileProperty

    // read by uniffi-bindgen from beside the crate; an input so a change regenerates
    @get:InputFile
    @get:PathSensitive(PathSensitivity.NAME_ONLY)
    abstract val crateConfig: RegularFileProperty

    @get:OutputDirectory
    abstract val outputDir: DirectoryProperty

    @TaskAction
    fun generate() {
        fileSystem.delete { delete(outputDir) }
        exec.exec {
            commandLine(
                generator.get().asFile.absolutePath, "generate",
                "--library", library.get().asFile.absolutePath,
                "--language", "kotlin",
                "--out-dir", outputDir.get().asFile.absolutePath,
                "--no-format",
            )
        }
    }
}

val generateBindings = tasks.register<GenerateBindings>("generateBindings") {
    description = "Generates the Kotlin bindings of the Rust core from its host library."
    dependsOn(cargoBuild)
    library.set(hostLibrary)
    generator.set(bindgen)
    crateConfig.set(repositoryDir.resolve("crates/ffi/uniffi.toml"))
    outputDir.set(layout.buildDirectory.dir("generated/uniffi"))
}

// the host library where JNA looks for it on the tests' classpath
val packHostLibrary = tasks.register<Sync>("packHostLibrary") {
    description = "Lays out the host library under JNA's resource prefix for this machine."
    from(cargoBuild.map { hostLibrary }) {
        into(hostResourcePrefix)
    }
    into(layout.buildDirectory.dir("generated/jvmNatives"))
}

sourceSets {
    main {
        kotlin.srcDir(generateBindings)
    }
    test {
        resources.srcDir(packHostLibrary)
    }
}

dependencies {
    // JNA's jar here; :app takes its aar, which carries JNA's own native library for each ABI
    compileOnly(libs.jna)
    api(libs.okhttp)
    api(libs.kotlinx.serialization.json)

    testImplementation(libs.jna)
    testImplementation(libs.kotlinx.serialization.json)
    testImplementation(libs.kotlin.test.junit5)
    testImplementation(platform(libs.junit.bom))
    testImplementation(libs.junit.jupiter)
    testRuntimeOnly(libs.junit.platform.launcher)
}

tasks.test {
    useJUnitPlatform()
    // the golden routes, and the local city files they were made from (absent in CI)
    systemProperty("scenic.repository", repositoryDir.absolutePath)
    inputs.dir(repositoryDir.resolve("shared/fixtures")).withPropertyName("sharedFixtures")
}
