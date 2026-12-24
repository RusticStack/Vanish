#!/usr/bin/env bash
# Compiles app/android/java into the jar nsh.json packages. Run it before an Android package.
# Needs ANDROID_HOME and a JDK of 17 or newer on JAVA_HOME.
set -euo pipefail
app=$(cd "$(dirname "$0")/.." && pwd)
classes=$(mktemp -d)
trap 'rm -rf "$classes"' EXIT
jdk="${JAVA_HOME:+$JAVA_HOME/bin/}"
platform=$(ls -d "${ANDROID_HOME:?}"/platforms/android-* | sort -V | tail -1)
"${jdk}javac" --release 11 -Xlint:all -Werror -classpath "$platform/android.jar" -d "$classes" \
    $(find "$app/android/java" -name '*.java')
"${jdk}jar" cf "$app/android/vanish-keepalive.jar" -C "$classes" .
