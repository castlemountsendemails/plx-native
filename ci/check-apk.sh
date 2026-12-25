#!/usr/bin/env bash
# Fails unless an APK has the settings its device needs: native libraries for that ABI and no other, its
# minSdk, targetSdk and launcher entry, extractNativeLibs and allowBackup as the manifest sets them,
# the expected package, version and debuggable flag, and exactly one signer with CERT_SHA256.
# Every check runs and reports, so one failure does not hide the next.
#
#   ANDROID_HOME=<sdk> ci/check-apk.sh APK PACKAGE VERSION_CODE VERSION_NAME CERT_SHA256 true|false firetv|samsung
set -euo pipefail

: "${ANDROID_HOME:?set ANDROID_HOME to the Android SDK}"
[ $# -eq 7 ] || { echo "usage: $0 APK PACKAGE VERSION_CODE VERSION_NAME CERT_SHA256 DEBUGGABLE DEVICE" >&2; exit 2; }
apk=$1 package=$2 code=$3 name=$4 debuggable=$6
cert=$(tr -d : <<<"$5" | tr A-F a-f)
case $7 in
  firetv) abi=armeabi-v7a min_sdk=25 target_sdk=28 launcher=leanback-launchable-activity ;;
  samsung) abi=arm64-v8a min_sdk=30 target_sdk=35 launcher=launchable-activity ;;
  *) echo "unknown device: $7" >&2; exit 2 ;;
esac

tools=$(ls -d "$ANDROID_HOME"/build-tools/* | sort -V | tail -n 1)
badging=$("$tools/aapt2" dump badging "$apk")
manifest=$("$tools/aapt2" dump xmltree --file AndroidManifest.xml "$apk")
signers=$("$tools/apksigner" verify --print-certs "$apk")
files=$(unzip -Z1 "$apk")

failed=0
check() {
  if "${@:2}"; then echo "ok      $1"; else echo "::error::APK check failed: $1"; failed=1; fi
}
has() { grep -qE -- "$2" <<<"$1"; }
lacks() { ! has "$@"; }
# apksigner prints one digest line per signer and scheme ("Signer #1", "V2 Signer", ...).
one_signer() {
  [ "$(grep -oE 'certificate SHA-256 digest: [0-9a-f]+$' <<<"$signers" | sort -u)" = \
    "certificate SHA-256 digest: $cert" ]
}
only_abi() { [ "$(grep -oE '^lib/[^/]+' <<<"$files" | sort -u)" = "lib/$abi" ]; }

check "package $package, versionCode $code, versionName $name" \
  has "$badging" "^package: name='$package' versionCode='$code' versionName='$name' "
check "libraries for $abi only" only_abi
check "$abi libmain.so" has "$files" "^lib/$abi/libmain\\.so\$"
# The three the engine requires; libswscale is optional in ff.rs.
for lib in avutil avcodec avformat; do
  check "$abi lib$lib-plx.so" has "$files" "^lib/$abi/lib$lib-plx\\.so\$"
done
check "$abi libcurl-plx.so" has "$files" "^lib/$abi/libcurl-plx\\.so\$"
check "$abi libass-plx.so" has "$files" "^lib/$abi/libass-plx\\.so\$"
# What PlxActivity copies to the files folder, where `net` reads the CA files and `text` the fonts.
for asset in cacert.pem le-roots.pem appfont.ttf appfont-bold.ttf appfont-emoji.ttf appfont-cjk.ttf; do
  check "assets/$asset" has "$files" "^assets/${asset//./[.]}\$"
done
# The subtitle faces PlxActivity copies to the files folder: libass finds a script's face by family name.
check "assets/fonts/subs/manifest.json" has "$files" '^assets/fonts/subs/manifest[.]json$'
check "assets/fonts/subs has Noto faces" has "$files" '^assets/fonts/subs/NotoSans[A-Za-z]+-Bold[.]ttf$'
# The notice and the licence texts it names, which the CI step copies into the assets.
for asset in THIRD-PARTY-NOTICES-FIRETV.md licenses/LGPL-2.1.txt licenses/Zlib.txt licenses/FreeType.txt licenses/OFL.txt \
  licenses/Apache-2.0.txt licenses/curl.txt licenses/MPL-2.0.txt licenses/libass-ISC.txt \
  licenses/HarfBuzz-Old-MIT.txt licenses/libunibreak-Zlib.txt; do
  check "assets/$asset" has "$files" "^assets/${asset//./[.]}\$"
done
check "minSdk $min_sdk" has "$badging" "^(min)?[sS]dkVersion:'$min_sdk'$"
check "targetSdk $target_sdk" has "$badging" "^targetSdkVersion:'$target_sdk'$"
# aapt2 prints a boolean attribute as true/false, older builds as its raw (type 0x12) value.
check "extractNativeLibs=true" has "$manifest" 'extractNativeLibs\(0x[0-9a-f]+\)=(true|\(type 0x12\)0xffffffff)( |$)'
check "allowBackup=false" has "$manifest" 'allowBackup\(0x[0-9a-f]+\)=(false|\(type 0x12\)0x0)( |$)'
check "$launcher entry" has "$badging" "^$launcher:"
if [ "$debuggable" = true ]; then
  check "debuggable" has "$badging" '^application-debuggable$'
else
  check "not debuggable" lacks "$badging" '^application-debuggable$'
fi
check "signed by $cert only" one_signer

if [ "$failed" != 0 ]; then
  echo "--- aapt2 badging"; echo "$badging"
  echo "--- manifest"; echo "$manifest"
  echo "--- signers"; echo "$signers"
  exit 1
fi
