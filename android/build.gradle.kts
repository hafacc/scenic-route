plugins {
    alias(libs.plugins.android.application) apply false
    alias(libs.plugins.kotlin.jvm) apply false
    alias(libs.plugins.kotlin.compose) apply false
    alias(libs.plugins.play.publisher) apply false
    alias(libs.plugins.detekt)
}

// The full default rule set (buildUponDefaultConfig), over every module's own sources; the
// UniFFI bindings are generated under build/ and never linted.
detekt {
    source.setFrom(
        "core/src/main/kotlin",
        "core/src/test/kotlin",
        "app/src/main/kotlin",
    )
    config.setFrom("config/detekt/detekt.yml")
    buildUponDefaultConfig = true
}
