#!/usr/bin/env bash
# Build DevCat Mobile and update it on the connected Android phone (USB or Wi-Fi debugging),
# keeping its pairings. Usage: android-install.sh [--no-build]
#
# Android updates an app only with an APK signed with the same key, so every build is signed with
# one key (~/.android/devcat-mobile.jks, made the first time). It never uninstalls: that would
# delete the app's key and its paired computers.
set -euo pipefail
cd "$(dirname "$0")/.."
key="$HOME/.android/devcat-mobile.jks"
pass="$HOME/.android/devcat-mobile.pass"
fail() { echo "$*" >&2; exit 1; }

export ANDROID_HOME="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
[ -d "$ANDROID_HOME" ] || fail "No Android SDK in $ANDROID_HOME: set ANDROID_HOME."
newest() { find "$ANDROID_HOME/$1" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -1; }
export NDK_HOME="${NDK_HOME:-$(newest ndk)}"
tools=$(newest build-tools)
if [ -z "${JAVA_HOME:-}" ]; then
  for j in /opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home "/Applications/Android Studio.app/Contents/jbr/Contents/Home"; do
    if [ -d "$j" ]; then export JAVA_HOME="$j"; break; fi
  done
fi
[ -n "${JAVA_HOME:-}" ] || fail "No Java 17: set JAVA_HOME."
adb=$(command -v adb || echo "$ANDROID_HOME/platform-tools/adb")

out=src-tauri/gen/android/app/build/outputs/apk/universal/release
apk="$out/DevCat-Mobile.apk"
if [ "${1:-}" != "--no-build" ]; then
  if [ ! -e "$key" ] || [ ! -e "$pass" ]; then
    # one without the other: don't replace a key that installed apps depend on
    [ ! -e "$key" ] && [ ! -e "$pass" ] || fail "Only one of $key and its .pass is there. Restore the other one."
    # both files or none: they're put in place once the key is made
    (umask 077; mkdir -p "$HOME/.android"; rm -f "$key.new" "$pass.new"
      # (chained: `set -e` doesn't stop a group that `||` follows)
      openssl rand -hex 24 | tr -d '\n' > "$pass.new" &&
      "$JAVA_HOME/bin/keytool" -genkeypair -keystore "$key.new" -storetype PKCS12 -storepass:file "$pass.new" -alias devcat -keyalg RSA -keysize 3072 -validity 10950 -dname "CN=DevCat Mobile" &&
      mv "$key.new" "$key" && mv "$pass.new" "$pass") || fail "Couldn't make the signing key."
    echo "Made the signing key $key. Keep it, with its .pass: updates need it."
  fi
  if [ ! -d src-tauri/gen/android ]; then
    pnpm tauri android init --ci
    scripts/android-setup.sh
  fi
  pnpm tauri android build --apk --target aarch64
  "$tools/zipalign" -f -P 16 4 "$out/app-universal-release-unsigned.apk" "$out/aligned.apk"
  "$tools/apksigner" sign --ks "$key" --ks-pass "file:$pass" --ks-key-alias devcat --out "$apk" "$out/aligned.apk"
  rm "$out/aligned.apk"
fi
[ -f "$apk" ] || fail "No APK yet: run it without --no-build."

phones=$("$adb" devices | awk '$2 == "device" { print $1 }')
[ -n "$phones" ] || fail "Built $apk. No phone is connected: see 'adb devices'."
[ "$(echo "$phones" | wc -l)" -eq 1 ] || [ -n "${ANDROID_SERIAL:-}" ] || fail "Several phones are connected: set ANDROID_SERIAL to one of them."
export ANDROID_SERIAL="${ANDROID_SERIAL:-$phones}"
if ! said=$("$adb" install -r "$apk" 2>&1); then
  case "$said" in
    *UPDATE_INCOMPATIBLE*) fail "The app on the phone was signed with another key, so it can't be updated. Uninstalling it deletes its pairings; do that yourself if you want this one." ;;
    *) fail "$said" ;;
  esac
fi
"$adb" shell dumpsys package dev.devcat.mobile | grep -m1 versionName
echo "Updated. Its pairings are kept."
