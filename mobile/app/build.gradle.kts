plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.android)
    alias(libs.plugins.kotlin.compose)
}

// Package only the shared offline lessons. The data folder also contains large media.
val lessonAssets = layout.buildDirectory.dir("generated/greekSchool")
val bundleGreekSchool by tasks.registering(Sync::class) {
    from(rootProject.file("../data")) {
        include("greek_school.json", "greek_cards.json", "greek_cards.LICENSE.md", "greek_daily.json", "greek_passages.json", "greek_toolkit.json")
    }
    into(lessonAssets)
}
tasks.named("preBuild") { dependsOn(bundleGreekSchool) }

android {
    sourceSets.getByName("main").assets.srcDir(lessonAssets)
    namespace = "com.bytecats.metanoia"
    compileSdk = 35

    // Pinned debug keystore (mobile/debug.keystore, checked into git — not
    // sensitive, this is Android's own "debug" convention: fixed alias
    // "androiddebugkey", password "android"). Without this, AGP falls back
    // to ~/.android/debug.keystore, which is stable on one dev machine but
    // does NOT exist on GitHub Actions runners (fresh/ephemeral every run),
    // so every CI-built APK got signed with a different random key. Since
    // Android refuses to install an update whose signature doesn't match
    // the already-installed app (and uninstalling first wipes app-private
    // storage — the local bible.db cache, notes, highlights, favorites —
    // rendering the "rolling nightly release" pointless), every nightly
    // build must share this exact signing identity to actually update in
    // place instead of silently requiring a wipe-and-reinstall.
    signingConfigs {
        getByName("debug") {
            storeFile = file("../debug.keystore")
            storePassword = "android"
            keyAlias = "androiddebugkey"
            keyPassword = "android"
        }
    }

    defaultConfig {
        applicationId = "com.bytecats.metanoia"
        minSdk = 28
        targetSdk = 35
        // Was hardcoded to 1/"1.0" forever, so every nightly build looked
        // identical to Android and to a user checking Settings > App Info —
        // no way to tell which build is actually installed short of BuildConfig.
        // versionCode = release date + build number (yyyyMMddNN), e.g. 2026.11.30 -> 2026113001.
        // Must exceed every earlier install: the commit-count scheme went backwards on the
        // Rust-core branch (264 < 373 on the founder's phone, INSTALL_FAILED_VERSION_DOWNGRADE).
        // The release version comes from rust/Cargo.toml's workspace version.
        val releaseVersion = rootProject.file("../rust/Cargo.toml").readLines()
            .firstOrNull { it.startsWith("version = ") }
            ?.substringAfter('"')?.substringBefore('"') ?: "2026.11.30"
        val (y, m, d) = releaseVersion.split('.').map { it.toInt() }
        // Reset the sequence on each new desktop release date.
        // Numeric revisions are visible to installed clients. A filename suffix alone
        // cannot trigger an update because clients compare the GitHub release tag.
        val androidRevision = if (releaseVersion == "2026.12.31") 5 else 1
        val updateTag = if (androidRevision == 1) releaseVersion else "$releaseVersion.$androidRevision"
        versionCode = (y * 10000 + m * 100 + d) * 100 + androidRevision
        versionName = "$updateTag-g${gitCommitSha().take(7)}"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        buildConfigField("String", "GIT_COMMIT_SHA", "\"${gitCommitSha()}\"")
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_11
        targetCompatibility = JavaVersion.VERSION_11
    }
    kotlinOptions {
        jvmTarget = "11"
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }

    packaging {
        jniLibs {
            useLegacyPackaging = true
            excludes += setOf("META-INF/DEPENDENCIES", "META-INF/LICENSE", "META-INF/NOTICE")
        }
        resources {
            excludes += setOf("META-INF/DEPENDENCIES", "META-INF/LICENSE", "META-INF/NOTICE")
        }
    }

    testOptions {
        unitTests {
            isIncludeAndroidResources = true
            // Some code paths under test (e.g. GatewayClient's catch-and-log
            // swallow) call android.util.Log, which is a stub that throws by
            // default under plain JUnit (no Robolectric). This makes Log.*
            // calls return default values instead of throwing, matching the
            // documented AGP recommendation for JVM unit tests.
            isReturnDefaultValues = true
        }
    }
}

fun gitCommitSha(): String = try {
    val process = ProcessBuilder("git", "rev-parse", "HEAD")
        .directory(rootDir)
        .redirectErrorStream(true)
        .start()
    val output = process.inputStream.bufferedReader().readText().trim()
    process.waitFor()
    if (output.matches(Regex("^[0-9a-f]{40}$"))) output else "unknown"
} catch (e: Exception) { "unknown" }

fun gitCommitCount(): Int = try {
    val process = ProcessBuilder("git", "rev-list", "--count", "HEAD")
        .directory(rootDir)
        .redirectErrorStream(true)
        .start()
    val output = process.inputStream.bufferedReader().readText().trim()
    process.waitFor()
    output.toIntOrNull() ?: 1
} catch (e: Exception) { 1 }

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.lifecycle.runtime.ktx)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.activity.compose)
    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.ui.tooling.preview)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.compose.material.icons.extended)
    implementation(libs.androidx.navigation.compose)
    implementation(libs.androidx.core.splashscreen)

    // --- CORE ENGINES ---

    // --- UTILS ---
    implementation(libs.okhttp)

    implementation(libs.androidx.compose.ui.text.google.fonts)

    testImplementation(libs.junit)
    testImplementation(libs.mockito.core)
    testImplementation(libs.mockito.kotlin)
    testImplementation(libs.org.json)
    androidTestImplementation(libs.androidx.test.ext.junit)
    androidTestImplementation(libs.androidx.test.espresso.core)
    androidTestImplementation(platform(libs.androidx.compose.bom))
    androidTestImplementation(libs.androidx.compose.ui.test.junit4)
    debugImplementation(libs.androidx.compose.ui.tooling)
    debugImplementation(libs.androidx.compose.ui.test.manifest)
}
dependencies {
    testImplementation("org.robolectric:robolectric:4.14.1")
    testImplementation(libs.androidx.compose.ui.test.junit4)
    testImplementation(libs.androidx.compose.ui.test.manifest)
}

// Use Maven Central directly for Robolectric's versioned Android images.
tasks.withType<Test>().configureEach {
    systemProperty("robolectric.dependency.repo.url", "https://repo.maven.apache.org/maven2")
}

// Opt-in host integration test. Always reopen the actual databases when requested.
tasks.withType<Test>().configureEach {
    providers.environmentVariable("METANOIA_TEST_CONTENT").orNull?.let {
        systemProperty("metanoia.fixture", it)
        systemProperty("java.library.path", rootProject.file("../rust/target/debug").absolutePath)
        outputs.upToDateWhen { false }
    }
}
