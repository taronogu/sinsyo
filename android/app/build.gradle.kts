import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

// The upload key is the builder's own and stays outside the tree: SC_UPLOAD_KEYS
// names a properties file with storeFile, storePassword, keyAlias, keyPassword.
// アップロード鍵はビルドする人のもので、ツリーの外に置く。SC_UPLOAD_KEYS が指す
// ファイルに storeFile、storePassword、keyAlias、keyPassword を書く。
val uploadKeys = System.getenv("SC_UPLOAD_KEYS")?.let { path ->
    Properties().apply { file(path).inputStream().use { load(it) } }
}

// The hooks for automated tests (intent extras, codes in the log,
// screenshots allowed) are compiled in only when asked for:
// tools/build-android.sh asks, unless SC_RELEASE=1.
// 自動試験用の仕掛け（インテントの追加項目、ログへの QR の出力、画面の撮影の許可）は、
// 指定したときだけ入れる。tools/build-android.sh が指定する（SC_RELEASE=1 のときは除く）。
val testHooks = project.findProperty("scTestHooks") == "true"
val coreLibrary = "src/main/jniLibs/arm64-v8a/libsc_ffi.so"
// The crate that writes the core's diagnostics to the device log.
// 共通部品の診断を端末のログに書く部品の名前。
val diagnosticsMark = "android_logger"

android {
    namespace = "app.sc.term"
    compileSdk = 36

    defaultConfig {
        applicationId = "com.taronoguchi.sc"
        // Android 12: BLE scanning without the location permission.
        // Android 12 以上: 位置情報の権限なしで BLE を走査できる。
        minSdk = 31
        targetSdk = 36
        versionCode = 122
        versionName = "0.1"
        buildConfigField("boolean", "TEST_HOOKS", testHooks.toString())
        ndk { abiFilters += "arm64-v8a" }
    }

    signingConfigs {
        if (uploadKeys != null) {
            create("upload") {
                storeFile = file(uploadKeys.getProperty("storeFile"))
                storePassword = uploadKeys.getProperty("storePassword")
                keyAlias = uploadKeys.getProperty("keyAlias")
                keyPassword = uploadKeys.getProperty("keyPassword")
            }
        }
    }
    // Without the key a release is built unsigned. 鍵がなければ、署名なしで作る。
    buildTypes { getByName("release") { signingConfig = signingConfigs.findByName("upload") } }

    buildFeatures {
        compose = true
        buildConfig = true
    }
    composeOptions { kotlinCompilerExtensionVersion = "1.5.15" }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
    // The bridge helper is a program, not a library: it must be unpacked to
    // the native library folder to be run.
    // ブリッジ用の補助はライブラリではなくプログラム。実行するには、ネイティブライブラリの
    // フォルダーに展開されている必要がある。
    packaging { jniLibs { useLegacyPackaging = true } }

    // The English wording, one table for both apps: read as a class-path file.
    // 英語の文言。両方のアプリで同じ表。クラスパスのファイルとして読む。
    sourceSets { getByName("main") { resources.srcDir("../../l10n") } }
    // One whole APK from a store too: the app hands its own APK on (spec 20),
    // and a split one would arrive without its libraries.
    // ストアからの導入でも APK を 1 つにする。アプリは自分の APK を手渡すので、分割されると
    // ライブラリーのない APK が渡る。
    bundle {
        abi { enableSplit = false }
        density { enableSplit = false }
        language { enableSplit = false }
    }
    // Stored as it is: the app reads its length to see whether its copy is current.
    // そのまま格納する。アプリは、手元の写しが最新かを、長さで確かめる。
    androidResources { noCompress += "dict" }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2024.09.03"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.activity:activity-compose:1.9.2")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.8.1")
    implementation("net.java.dev.jna:jna:5.19.1@aar")
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")
    testImplementation("junit:junit:4.13.2")
}

// A release carries neither the test hooks nor the core's diagnostics.
// 配布用のビルドには、試験用の仕掛けも、共通部品の診断も入れない。
tasks.matching { it.name == "preReleaseBuild" }.configureEach {
    doFirst {
        check(!testHooks) { "a release must not carry the test hooks: drop -PscTestHooks" }
        val core = file(coreLibrary)
        check(core.isFile) { "$core is missing: run tools/build-android.sh" }
        val built = core.readBytes().toString(Charsets.ISO_8859_1)
        check(diagnosticsMark !in built) { "$core carries the diagnostics: build it with SC_RELEASE=1" }
    }
}
