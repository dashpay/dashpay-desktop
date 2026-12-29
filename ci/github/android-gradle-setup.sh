# shellcheck shell=bash disable=SC2154
# Sourced by android-release-build.sh (the release APK) and android-compile-check.sh (pull requests), with `gen` (the
# Gradle project, rust/crates/dw-app/gen/android) and `root` (the checkout) set: checks the Gradle pins, writes them into
# this checkout, points Gradle at its own home and fetches buildSrc's dependencies. It sets an EXIT trap, which also
# removes the caller's `once_dir`, and leaves a Gradle home the caller supplied as it was (one build at a
# time: a second in the same home would keep the first one's settings).
wrapper_jar_sha256=497c8c2a7e5031f6aa847f88104aa80a93532ec32ee17bdb8d1d2f67a194a9c7 # gradle-9.6.1-wrapper.jar
dist_url='https\://services.gradle.org/distributions/gradle-9.9.2-bin.zip'
dist_sha256=971fcd7150ca4ba04852c0b2ca0d2d0ab9468e14b03473eab19528809914c76b

got=$(sha256sum <"$gen/gradle/wrapper/gradle-wrapper.jar")
[[ "${got%% *}" == "$wrapper_jar_sha256" ]] ||
  { echo "::error::android-gradle-setup: gradle-wrapper.jar is not the pinned Gradle wrapper (${got%% *})" >&2; exit 1; }
props=$gen/gradle/wrapper/gradle-wrapper.properties
[[ "$(sed -n 's/^distributionUrl=//p' "$props")" == "$dist_url" ]] ||
  { echo "::error::android-gradle-setup: gradle-wrapper.properties names another Gradle than $dist_url: update the pins here" >&2; exit 1; }
if grep -q '^distributionSha256Sum=' "$props"; then
  [[ "$(sed -n 's/^distributionSha256Sum=//p' "$props")" == "$dist_sha256" ]] ||
    { echo "::error::android-gradle-setup: gradle-wrapper.properties pins another distribution SHA-256" >&2; exit 1; }
else
  echo "distributionSha256Sum=$dist_sha256" >>"$props"
fi
if [[ -e "$gen/gradle/verification-metadata.xml" ]]; then
  cmp -s "$gen/gradle/verification-metadata.xml" "$root/ci/android/verification-metadata.xml" ||
    { echo "::error::android-gradle-setup: gen/android/gradle/verification-metadata.xml differs from ci/android's" >&2; exit 1; }
else
  cp "$root/ci/android/verification-metadata.xml" "$gen/gradle/verification-metadata.xml"
fi

# Maven Central answers runners with 429 Too Many Requests at times: Gradle retries with backoff, worker count and
# JVM heap are capped so Gradle neither floods Maven Central nor crowds the Rust link out of runner memory (#2422),
# and buildSrc's dependencies (the first Gradle resolves) are fetched, verified against the same metadata, before
# the long Rust build, so a refusal costs seconds and is retried here. That copy of buildSrc builds nothing.
# Use a disposable Gradle home when the caller did not supply one so local runs never persist CI worker/heap limits
# into $HOME/.gradle/gradle.properties.
gradle_home_tmp=""
gradle_home_was=""
gradle_home_kept=""
once_dir=""
cleanup() {
  [[ -z "$once_dir" ]] || rm -rf "$once_dir"
  if [[ -n "$gradle_home_kept" ]]; then
    local f
    for f in gradle.properties init.d/central-mirror.gradle; do
      if [[ -e "$gradle_home_was/$f" ]]; then cp "$gradle_home_was/$f" "$gradle_home/$f"; else rm -f "$gradle_home/$f"; fi
    done
  fi
  [[ -z "$gradle_home_was" ]] || rm -rf "$gradle_home_was"
  if [[ -n "$gradle_home_tmp" ]]; then
    "$gen/gradlew" --stop >/dev/null 2>&1 || true
    rm -rf "$gradle_home_tmp"
  fi
}
trap cleanup EXIT
if [[ -z "${GRADLE_USER_HOME:-}" ]]; then
  gradle_home_tmp=$(mktemp -d)
  export GRADLE_USER_HOME="$gradle_home_tmp"
fi
gradle_home=$GRADLE_USER_HOME
mkdir -p "$gradle_home/init.d"
if [[ -z "$gradle_home_tmp" ]]; then
  # Kept for cleanup: these two would change every other Gradle build that uses this home.
  gradle_home_was=$(mktemp -d)
  mkdir "$gradle_home_was/init.d"
  for f in gradle.properties init.d/central-mirror.gradle; do
    [[ ! -e "$gradle_home/$f" ]] || cp "$gradle_home/$f" "$gradle_home_was/$f"
  done
  gradle_home_kept=1
fi
# Kotlin compiles inside the Gradle daemon, so no separate Kotlin daemon stays resident for the rest of the build.
cat >>"$gradle_home/gradle.properties" <<'PROPS'
systemProp.org.gradle.internal.repository.max.retries=8
systemProp.org.gradle.internal.repository.initial.backoff=10000
org.gradle.workers.max=2
org.gradle.jvmargs=-Xmx1536m -XX:MaxMetaspaceSize=512m -Dfile.encoding=UTF-8
org.gradle.vfs.watch=false
kotlin.compiler.execution.strategy=in-process
PROPS
# Google's copy of Maven Central is asked first: Central refused every attempt of v1.0.0-rc.61's build with 429, and
# Gradle does not go on to another repository after a refusal. What a mirror serves is checked against the same
# SHA-256 metadata, and what it lacks still comes from Central or the plugin portal.
cat >"$gradle_home/init.d/central-mirror.gradle" <<'GRADLE'
def mirror = { it.maven { url = 'https://maven-central.storage-download.googleapis.com/maven2/' } }
beforeSettings { settings ->
  mirror(settings.pluginManagement.repositories)
  settings.pluginManagement.repositories.gradlePluginPortal()
}
allprojects {
  mirror(buildscript.repositories)
  mirror(repositories)
}
GRADLE
warm=$(mktemp -d)
mkdir -p "$warm/gradle"
cp -R "$gen/buildSrc/build.gradle.kts" "$gen/buildSrc/src" "$warm/"
: >"$warm/settings.gradle.kts"
cp "$root/ci/android/verification-metadata.xml" "$warm/gradle/"
for attempt in 1 2 3 4 5 6; do
  if "$gen/gradlew" --project-dir "$warm" --no-configuration-cache --max-workers=2 -q dependencies >/dev/null; then break; fi
  ((attempt < 6)) || { echo "::error::android-gradle-setup: buildSrc's dependencies did not resolve" >&2; exit 1; }
  echo "android-gradle-setup: buildSrc's dependencies did not resolve (attempt $attempt); again in $((attempt * 60)) s" >&2
  sleep $((attempt * 60))
done
"$gen/gradlew" --project-dir "$warm" --stop >/dev/null 2>&1 || true
rm -rf "$warm"
