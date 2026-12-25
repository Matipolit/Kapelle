plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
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

    // The Noise, framing and connection tests run on the JVM and, on a
    // device, against Android's own crypto.
    sourceSets {
        getByName("test").kotlin.srcDir("src/sharedTest/java")
        getByName("androidTest").kotlin.srcDir("src/sharedTest/java")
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
        }
    }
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
