import org.jetbrains.kotlin.gradle.dsl.JvmTarget
import java.io.StringReader
import java.util.Properties
import javax.inject.Inject

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.play.publisher)
}

val keystoreProperties = Properties().apply {
    providers.fileContents(rootProject.layout.projectDirectory.file("keystore.properties")).asText.orNull
        ?.let { load(StringReader(it)) }
}

fun signingSetting(name: String): String? =
    keystoreProperties.getProperty(name) ?: providers.gradleProperty("scenic.$name").orNull

val minSdkVersion = 34
val ndkVersionPinned: String = providers.gradleProperty("scenic.ndkVersion").get()

android {
    namespace = "cc.hafa.scenic"
    compileSdk {
        version = release(37) {
            minorApiLevel = 2
        }
    }
    ndkVersion = ndkVersionPinned

    defaultConfig {
        applicationId = "cc.hafa.scenic"
        minSdk = minSdkVersion
        targetSdk {
            version = release(37)
        }
        versionCode = 1
        versionName = "0.1.0"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        // the two 64-bit ABIs: every phone at this floor, and the emulator on either kind of Mac
        ndk {
            abiFilters += listOf("arm64-v8a", "x86_64")
        }
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    // storeFile, storePassword, keyAlias and keyPassword come from android/keystore.properties
    // (git-ignored), or from -Pscenic.<name> in CI. Without them release is debug-signed, which
    // installs locally but Play won't accept.
    val uploadStoreFile = signingSetting("storeFile")
    signingConfigs {
        if (uploadStoreFile != null) {
            create("upload") {
                storeFile = rootProject.file(uploadStoreFile)
                storePassword = signingSetting("storePassword")
                keyAlias = signingSetting("keyAlias")
                keyPassword = signingSetting("keyPassword")
            }
        }
    }

    buildTypes {
        debug {
            buildConfigField("boolean", "LAUNCH_OPTIONS", "true")
        }
        release {
            buildConfigField("boolean", "LAUNCH_OPTIONS", "false")
            // Left off: JNA and the generated bindings reach their classes by reflection, which R8
            // would strip without keep rules for both.
            isMinifyEnabled = false
            signingConfig = signingConfigs.getByName(if (uploadStoreFile != null) "upload" else "debug")
        }
        // A release build signed with the debug key that reads the launch options, so timings
        // and screenshots can be taken of optimized code; never published.
        create("bench") {
            initWith(getByName("release"))
            signingConfig = signingConfigs.getByName("debug")
            matchingFallbacks += "release"
            buildConfigField("boolean", "LAUNCH_OPTIONS", "true")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    lint {
        warningsAsErrors = true
        // MapLibre brings Timber's lint checks along with Timber; this app logs with android.util.Log.
        disable += "LogNotTimber"
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(JvmTarget.JVM_17)
    }
}

// publishReleaseBundle uploads to Play; credentials come from ANDROID_PUBLISHER_CREDENTIALS (.github/workflows/android-publish.yml).
play {
    track.set("internal")
    defaultToAppBundles.set(true)
}

// the repository, the cargo workspace's root
val repositoryDir: File = rootProject.file("..")
val androidSdk: File = run {
    val local = Properties()
    providers.fileContents(rootProject.layout.projectDirectory.file("local.properties")).asText.orNull
        ?.let { local.load(StringReader(it)) }
    listOfNotNull(
        local.getProperty("sdk.dir"),
        providers.environmentVariable("ANDROID_HOME").orNull,
        providers.environmentVariable("ANDROID_SDK_ROOT").orNull,
    ).map(::File).firstOrNull { it.isDirectory } ?: error("no Android SDK: set sdk.dir in local.properties or ANDROID_HOME")
}
val ndkDir: File = androidSdk.resolve("ndk/$ndkVersionPinned")

/** Cross-compiles the Rust core for each ABI with cargo-ndk, laid out as jniLibs. */
abstract class CargoNdk @Inject constructor(private val exec: ExecOperations) : DefaultTask() {
    @get:Internal
    abstract val workspace: DirectoryProperty

    @get:InputFiles
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val sources: ConfigurableFileCollection

    @get:Input
    abstract val abis: ListProperty<String>

    // a cargo profile: dev for debug builds (the workspace optimizes scenic-core in it), release
    // for release builds
    @get:Input
    abstract val profile: Property<String>

    @get:Input
    abstract val platform: Property<Int>

    @get:Input
    abstract val ndkPath: Property<String>

    @get:OutputDirectory
    abstract val jniLibs: DirectoryProperty

    @TaskAction
    fun build() {
        val out = jniLibs.get().asFile
        out.deleteRecursively()
        val ndk = File(ndkPath.get())
        check(ndk.isDirectory) { "NDK ${ndk.name} is not installed at $ndk" }
        exec.exec {
            workingDir = workspace.get().asFile
            environment("ANDROID_NDK_HOME", ndk.absolutePath)
            commandLine(
                listOf("cargo", "ndk", "--platform", platform.get().toString()) +
                    abis.get().flatMap { listOf("--target", it) } +
                    listOf(
                        "--output-dir", out.absolutePath,
                        "build", "--locked", "-p", "scenic-ffi", "--lib", "--profile", profile.get(),
                    ),
            )
        }
        // cargo-ndk copies every crate type it built; Android loads only the shared library
        out.walk().filter { it.isFile && it.extension != "so" }.forEach { it.delete() }
    }
}

val cargoSources = files(
    fileTree(repositoryDir.resolve("crates/core/src")),
    fileTree(repositoryDir.resolve("crates/ffi/src")),
    repositoryDir.resolve("crates/core/Cargo.toml"),
    repositoryDir.resolve("crates/ffi/Cargo.toml"),
    repositoryDir.resolve("Cargo.toml"),
    repositoryDir.resolve("Cargo.lock"),
)

/**
 * Copies the map style, its glyphs, the region list, the lenses and their key, and the tree data
 * manifest from shared/ into the assets.
 */
abstract class SharedAssets @Inject constructor(private val fileSystem: FileSystemOperations) : DefaultTask() {
    @get:InputDirectory
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val basemap: DirectoryProperty

    @get:InputFile
    @get:PathSensitive(PathSensitivity.NAME_ONLY)
    abstract val cities: RegularFileProperty

    @get:InputFile
    @get:PathSensitive(PathSensitivity.NAME_ONLY)
    abstract val manifest: RegularFileProperty

    @get:InputFiles
    @get:PathSensitive(PathSensitivity.NAME_ONLY)
    abstract val fixtures: ConfigurableFileCollection

    @get:OutputDirectory
    abstract val assets: DirectoryProperty

    @TaskAction
    fun copy() {
        fileSystem.sync {
            from(basemap) { into("basemap") }
            from(cities)
            from(manifest)
            from(fixtures)
            into(assets)
        }
    }
}

val sharedAssets = tasks.register<SharedAssets>("sharedAssets") {
    description = "Copies the map style, glyphs, regions, lenses and their key, credits, and tree manifest from shared/ into the assets."
    basemap.set(repositoryDir.resolve("shared/basemap"))
    cities.set(repositoryDir.resolve("shared/fixtures/cities.json"))
    manifest.set(repositoryDir.resolve("shared/tree-cover-manifest.json"))
    fixtures.from(listOf("overlays", "lenses", "factors", "credits").map { repositoryDir.resolve("shared/fixtures/$it.json") })
    assets.set(layout.buildDirectory.dir("generated/sharedAssets"))
}

androidComponents {
    onVariants { variant ->
        variant.sources.assets?.addGeneratedSourceDirectory(sharedAssets, SharedAssets::assets)
        val name = variant.name.replaceFirstChar(Char::uppercase)
        val cargoNdk = tasks.register<CargoNdk>("cargoNdk$name") {
            description = "Cross-compiles the Rust core for each Android ABI with cargo-ndk."
            workspace.set(repositoryDir)
            sources.from(cargoSources)
            abis.set(android.defaultConfig.ndk.abiFilters.sorted())
            profile.set(if (variant.buildType == "debug") "dev" else "release")
            platform.set(minSdkVersion)
            ndkPath.set(ndkDir.absolutePath)
            jniLibs.set(layout.buildDirectory.dir("cargoNdk/${variant.name}"))
        }
        variant.sources.jniLibs?.addGeneratedSourceDirectory(cargoNdk, CargoNdk::jniLibs)
    }
}

dependencies {
    implementation(project(":core"))
    implementation(libs.maplibre)
    // the bindings load the core through JNA; its aar carries JNA's own library for each ABI
    implementation(variantOf(libs.jna) { artifactType("aar") })

    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.tooling.preview)
    debugImplementation(libs.androidx.compose.ui.tooling)
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.work.runtime.ktx)
    // Only to sense walking, for walks remembered with the app closed; fixes come from LocationManager.
    implementation(libs.play.services.location)

    androidTestImplementation(platform(libs.androidx.compose.bom))
    androidTestImplementation(libs.androidx.compose.ui.test.junit4)
    androidTestImplementation(libs.androidx.test.runner)
    androidTestImplementation(libs.androidx.test.rules)
    androidTestImplementation(libs.androidx.test.ext.junit)
    debugImplementation(libs.androidx.compose.ui.test.manifest)
}
