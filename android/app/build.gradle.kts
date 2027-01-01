plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
}

/** Which Firebase project rings this app. Without the file, the app is built all the same, and only
 * messages that come while it is closed go unnoticed. */
val firebase: Map<String, String> = file("google-services.json").takeIf { it.exists() }?.let { file ->
    val all = groovy.json.JsonSlurper().parse(file) as Map<*, *>
    val project = all["project_info"] as Map<*, *>
    val app = (all["client"] as List<*>).map { it as Map<*, *> }.firstOrNull { client ->
        ((client["client_info"] as Map<*, *>)["android_client_info"] as Map<*, *>)["package_name"] == "com.quantumbox.neutrino"
    } ?: error("google-services.json is not for com.quantumbox.neutrino")
    mapOf(
        "google_app_id" to (app["client_info"] as Map<*, *>)["mobilesdk_app_id"] as String,
        "google_api_key" to ((app["api_key"] as List<*>).first() as Map<*, *>)["current_key"] as String,
        "gcm_defaultSenderId" to project["project_number"] as String,
        "project_id" to project["project_id"] as String,
    )
} ?: emptyMap()

val server = providers.gradleProperty("server").getOrElse("http://10.0.2.2:8787")

android {
    namespace = "dev.musubi.app"
    compileSdk { version = release(37) { minorApiLevel = 2 } }
    ndkVersion = "29.0.14206865"
    defaultConfig {
        applicationId = "com.quantumbox.neutrino"
        minSdk = 28
        targetSdk = 37
        versionCode = 1
        versionName = "0.1.0"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        ndk { abiFilters += "arm64-v8a" }
        // The emulator reaches this Mac at 10.0.2.2. For a real phone: ./gradlew installDebug -Pserver=http://...
        firebase.forEach { (name, value) -> resValue("string", name, value) }
        buildConfigField("String", "SERVER", "\"$server\"")
        // Whose links open the app.
        manifestPlaceholders["linkHost"] = uri(server).host
    }
    buildFeatures { compose = true; buildConfig = true; resValues = true }
    compileOptions { sourceCompatibility = JavaVersion.VERSION_17; targetCompatibility = JavaVersion.VERSION_17 }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")
    implementation("androidx.activity:activity-compose:1.13.1")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.1")
    implementation("androidx.core:core-ktx:1.20.0")
    implementation("androidx.camera:camera-camera2:1.7.0")
    implementation("androidx.camera:camera-lifecycle:1.7.0")
    implementation("androidx.camera:camera-view:1.7.0")
    // Reads and draws QR codes on the phone itself.
    implementation("com.google.zxing:core:3.6.0")
    implementation("com.squareup.okhttp3:okhttp:5.5.1")
    // Calls from one phone to the other.
    implementation("io.github.webrtc-sdk:android:150.7871.10")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.13.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    implementation("com.google.firebase:firebase-messaging:26.0.3")
    // Sign in with Google.
    implementation("androidx.credentials:credentials:1.6.0")
    implementation("androidx.credentials:credentials-play-services-auth:1.6.0")
    implementation("com.google.android.libraries.identity.googleid:googleid:1.2.1")
    // Shows the pages on which members of Tachyon sign in.
    implementation("androidx.browser:browser:1.10.0")
    // It brings one along that is too old to ask for permissions.
    constraints { implementation("androidx.fragment:fragment:1.9.2") }
    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test:runner:1.7.0")
}
