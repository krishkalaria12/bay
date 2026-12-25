// Bay's design system for Android (plan D8, D12): tokens generated from packages/design, Inter, and the
// Foundation-only components every screen is built from. No Material.

plugins {
    alias(libs.plugins.bay.android.library)
    alias(libs.plugins.bay.android.compose)
}

android {
    namespace = "bay.design"
}

dependencies {
    // A sheet closes with the system's back gesture.
    implementation(libs.activity.compose)
    testImplementation(libs.junit)
}
