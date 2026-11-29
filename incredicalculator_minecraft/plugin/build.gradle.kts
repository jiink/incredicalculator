plugins {
    java
}

group = "incredicalculator"
version = "0.1.0"

val chicoryVersion = "1.7.5"

repositories {
    mavenCentral()
    maven("https://repo.papermc.io/repository/maven-public/")
}

dependencies {
    compileOnly("io.papermc.paper:paper-api:26.3.build.265-stable")
    // Not bundled: Paper downloads these from Maven Central at startup, as
    // listed under `libraries` in plugin.yml.
    compileOnly("com.dylibso.chicory:runtime:$chicoryVersion")
    compileOnly("com.dylibso.chicory:compiler:$chicoryVersion")
}

java {
    toolchain.languageVersion = JavaLanguageVersion.of(25)
}

// The calculator itself, built by `cargo build --release --target
// wasm32-unknown-unknown` (see ../build-and-run.sh).
val wasmFile = rootProject.file(
    "../../target/wasm32-unknown-unknown/release/incredicalculator_minecraft.wasm"
)

tasks.processResources {
    inputs.file(wasmFile)
    from(wasmFile)
    val props = mapOf("version" to version, "chicoryVersion" to chicoryVersion)
    inputs.properties(props)
    filesMatching("plugin.yml") { expand(props) }
}

tasks.withType<JavaCompile>().configureEach {
    options.compilerArgs.addAll(listOf("-Xlint:deprecation", "-Xlint:unchecked"))
}
