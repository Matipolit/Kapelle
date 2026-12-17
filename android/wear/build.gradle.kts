// The watch app: what the phone app shows of its computer, on the watch, through the phone.
plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "org.kapelle.wear"
    compileSdk {
        version = release(37) { minorApiLevel = 2 }
    }

    defaultConfig {
        // The phone app's: the Wearable Data Layer joins only apps of one name and one key.
        applicationId = "org.kapelle.android"
        minSdk = 30
        targetSdk = 36
        versionCode = providers.gradleProperty("kapelleVersionCode").map(String::toInt).getOrElse(1)
        versionName = providers.gradleProperty("kapelleVersionName").getOrElse("0.1.0")
    }

    // Signed as the phone app is (tools/build-apk.py), else the two can't talk.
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
    }
}

dependencies {
    val composeBom = platform("androidx.compose:compose-bom:2026.12.00")
    implementation(composeBom)
    implementation(project(":wearlink"))
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.1")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.material:material-icons-core")
    implementation("androidx.wear.compose:compose-material3:1.7.2")
    implementation("androidx.wear.compose:compose-foundation:1.7.2")
    implementation("androidx.wear.compose:compose-navigation:1.7.2")
    implementation("androidx.wear:wear-input:1.2.0")
    implementation("com.google.android.gms:play-services-wearable:20.0.1")
    // Google Play services brings an old Fragment, which the activity result APIs refuse.
    implementation("androidx.fragment:fragment:1.9.2")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-play-services:1.11.0")
}
