import javax.inject.Inject
import org.gradle.api.services.BuildService
import org.gradle.api.services.BuildServiceParameters
import org.gradle.process.ExecOperations

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
}

/** The NDK whose linker builds Kapelle's Rust for the phone (`crates/android`). */
val ndkRelease = "29.0.14206865"

/** Whether the bench build is to run on an emulator too. */
val benchOnX86 = providers.gradleProperty("kapelleBenchX86").isPresent

/** Builds `crates/android` for each of `targets` (Android's name for a kind of processor, to Rust's) into `out`, a folder of native libraries as an APK has them. */
abstract class CargoLibrary @Inject constructor(private val exec: ExecOperations) : DefaultTask() {
    @get:Input abstract val targets: MapProperty<String, String>
    @get:Internal abstract val root: DirectoryProperty
    @get:Internal abstract val ndk: DirectoryProperty
    @get:Input abstract val minSdk: Property<Int>
    /** With the tests' host in it: never for a release. */
    @get:Input abstract val testing: Property<Boolean>
    @get:OutputDirectory abstract val out: DirectoryProperty

    init {
        // Cargo knows itself what is out of date.
        outputs.upToDateWhen { false }
    }

    @TaskAction
    fun build() {
        val bin = ndk.get().asFile.resolve("toolchains/llvm/prebuilt/linux-x86_64/bin")
        if (!bin.isDirectory) throw GradleException("No NDK at ${ndk.get()}. Install it: sdkmanager --install \"ndk;${ndk.get().asFile.name}\"")
        val built = System.getenv("CARGO_TARGET_DIR")?.let(::File) ?: root.get().asFile.resolve("target")
        for ((abi, target) in targets.get()) {
            val done = exec.exec {
                workingDir = root.get().asFile
                environment("CARGO_TARGET_${target.uppercase().replace('-', '_')}_LINKER", bin.resolve("$target${minSdk.get()}-clang").path)
                commandLine(listOf("cargo", "build", "--quiet", "--release", "-p", "kapelle-android", "--target", target) + if (testing.get()) listOf("--features", "testing") else emptyList())
                isIgnoreExitValue = true
            }
            if (done.exitValue != 0) throw GradleException("Kapelle's Rust didn't build for $target (above). If the target is missing: rustup target add $target")
            val library = out.get().asFile.resolve("$abi/libkapelle_android.so")
            library.parentFile.mkdirs()
            // Both kinds are built in one place: this is the one that was asked for.
            val built = built.resolve("$target/release/libkapelle_android.so")
            val has = String(built.readBytes(), Charsets.ISO_8859_1).contains("TestWire_listen")
            if (has != testing.get()) throw GradleException("Another build put its own library in the way: build again.")
            built.copyTo(library, overwrite = true)
        }
    }
}

android {
    namespace = "org.kapelle.android"
    compileSdk {
        version = release(37) { minorApiLevel = 2 }
    }

    defaultConfig {
        applicationId = "org.kapelle.android"
        minSdk = 33
        targetSdk = 36
        // tools/build-apk.py gives a release its version: Kapelle's, with the build's time and commit.
        versionCode = providers.gradleProperty("kapelleVersionCode").map(String::toInt).getOrElse(1)
        versionName = providers.gradleProperty("kapelleVersionName").getOrElse("0.1.0")
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    // The connection's tests run on the JVM and on a device. The host they talk to is Rust with the
    // feature `testing` (`CargoLibrary.testing`), as is the one the bench build measures by.
    sourceSets {
        for (name in listOf("test", "androidTest")) getByName(name).kotlin.srcDirs("src/sharedTest/java", "src/testing/java")
    }

    // The release key, from tools/build-apk.py (which keeps it outside the repository); without
    // it, a release build is unsigned.
    val releaseStore = providers.gradleProperty("kapelleStoreFile").orNull
    signingConfigs {
        if (releaseStore != null) {
            create("release") {
                storeFile = file(releaseStore)
                storePassword = providers.gradleProperty("kapelleStorePassword").get()
                keyAlias = providers.gradleProperty("kapelleKeyAlias").get()
                keyPassword = providers.gradleProperty("kapelleStorePassword").get()
            }
        }
    }

    buildTypes {
        release {
            // R8 drops what isn't used (most of Compose's icons) and optimizes the rest.
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            if (releaseStore != null) {
                signingConfig = signingConfigs.getByName("release")
            }
            ndk { abiFilters += "arm64-v8a" }
        }
        debug {
            // An emulator's too.
            ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
        }
        // To measure on a phone (tools/perf/phone.py): the release build under a name of its own, beside
        // the user's Kapelle, with what src/bench adds.
        create("bench") {
            initWith(getByName("release"))
            applicationIdSuffix = ".bench"
            signingConfig = signingConfigs.getByName("debug")
            matchingFallbacks += "release"
            if (benchOnX86) ndk { abiFilters += "x86_64" }
            isProfileable = true
        }
    }
    sourceSets.getByName("bench").kotlin.srcDir("src/testing/java")
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
    testOptions {
        unitTests.isReturnDefaultValues = true
    }
}

/** One at a time: what cargo built is copied before the next build of it takes its place. */
abstract class OneCargo : BuildService<BuildServiceParameters.None>
val oneCargo = gradle.sharedServices.registerIfAbsent("oneCargo", OneCargo::class) { maxParallelUsages = 1 }

androidComponents {
    onVariants { variant ->
        val name = variant.name.replaceFirstChar { it.uppercase() }
        val library = tasks.register<CargoLibrary>("cargo$name") {
            targets.put("arm64-v8a", "aarch64-linux-android")
            if (variant.buildType == "debug" || variant.buildType == "bench" && benchOnX86) targets.put("x86_64", "x86_64-linux-android")
            root = rootProject.layout.projectDirectory.dir("..")
            ndk = sdkComponents.sdkDirectory.map { it.dir("ndk/$ndkRelease") }
            minSdk = 33
            testing = variant.buildType != "release"
            usesService(oneCargo)
        }
        variant.sources.jniLibs?.addGeneratedSourceDirectory(library, CargoLibrary::out)
    }
}

// The JVM tests load the same library, built for this computer.
val cargoHost = tasks.register<Exec>("cargoHost") {
    workingDir = rootDir.resolve("..")
    commandLine("cargo", "build", "--quiet", "-p", "kapelle-android", "--features", "testing")
}
tasks.withType<Test>().configureEach {
    dependsOn(cargoHost)
    systemProperty("java.library.path", (System.getenv("CARGO_TARGET_DIR")?.let(::File) ?: rootDir.resolve("../target")).resolve("debug").path)
    jvmArgs("--enable-native-access=ALL-UNNAMED")
}

// The live test against a real host takes its pairing link from -PkapelleLink.
tasks.withType<Test>().configureEach {
    systemProperty("kapelle.link", providers.gradleProperty("kapelleLink").getOrElse(""))
    systemProperty("kapelle.say", providers.gradleProperty("kapelleSay").getOrElse(""))
    systemProperty("kapelle.demo", providers.gradleProperty("kapelleDemo").getOrElse(""))
    systemProperty("kapelle.demoNames", providers.gradleProperty("kapelleDemoNames").getOrElse(""))
    systemProperty("kapelle.demoAddress", providers.gradleProperty("kapelleDemoAddress").getOrElse(""))
    testLogging { showStandardStreams = providers.gradleProperty("kapelleLink").isPresent || providers.gradleProperty("kapelleDemo").isPresent }
}

dependencies {
    val composeBom = platform("androidx.compose:compose-bom:2026.12.00")
    implementation(composeBom)
    implementation("androidx.core:core-ktx:1.19.1")
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.1")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.11.1")
    implementation("androidx.lifecycle:lifecycle-process:2.11.1")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-tooling-preview")
    debugImplementation("androidx.compose.ui:ui-tooling")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.13.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    // The watch app: what the two say to each other, over the Wearable Data Layer.
    implementation(project(":wearlink"))
    implementation("com.google.android.gms:play-services-wearable:20.0.1")
    // Google Play services brings an old Fragment, which the activity result APIs refuse.
    implementation("androidx.fragment:fragment:1.9.2")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-play-services:1.11.0")

    testImplementation("junit:junit:4.13.2")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.11.0")
    androidTestImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
}
