#!/usr/bin/env bash
set -euo pipefail

kind=$1
variant=$2
case "$variant" in
  before) area=structure ;;
  after) area=diagram ;;
  *) exit 2 ;;
esac
out="$RUNNER_TEMP/diagram-evidence"
mkdir -p "$out"
sql='sqlite exec "CREATE TABLE customers(id INTEGER PRIMARY KEY, name TEXT); CREATE TABLE orders(id INTEGER PRIMARY KEY, customer_id INTEGER REFERENCES customers(id), total REAL); CREATE TABLE items(id INTEGER PRIMARY KEY, order_id INTEGER REFERENCES orders(id), name TEXT);"'
shot() {
  python3 "$RUNNER_TEMP/diagram-control.py" 7878 'sqlite memory' "$sql" "sqlite area $area" "shot $1" | jq -er .png
}

if [[ "$kind" == apple ]]; then
  tools/ios/build.sh sim -- --locked
  for platform in iPhone iPad; do
    udid=$(xcrun simctl list devices available -j | jq -er --arg p "$platform" '[.devices[][] | select(.name | startswith($p))][0].udid')
    xcrun simctl boot "$udid" 2>/dev/null || true
    xcrun simctl bootstatus "$udid" -b
    xcrun simctl uninstall "$udid" so.stencil.tern 2>/dev/null || true
    xcrun simctl install "$udid" target/ios/sim/Tern.app
    xcrun simctl ui "$udid" appearance light
    data=$(xcrun simctl get_app_container "$udid" so.stencil.tern data)
    xcrun simctl launch "$udid" so.stencil.tern --control 7878 --out "$data/Documents/diagram-shots"
    path=$(shot "$platform-$variant")
    cp "$path" "$out/$platform-$variant.png"
    xcrun simctl terminate "$udid" so.stencil.tern
    xcrun simctl shutdown "$udid"
  done
else
  tools/android/build.sh --target x86_64-linux-android --debuggable -- --locked
  adb uninstall so.stencil.tern >/dev/null 2>&1 || true
  adb install -t target/android/Tern.apk
  adb shell setprop debug.tern.args '--control 7878 --out /data/data/so.stencil.tern/files/diagram-shots'
  adb forward tcp:7878 tcp:7878
  adb shell am start -S -W -n so.stencil.tern/so.stencil.platform.StencilActivity
  path=$(shot "android-$variant")
  adb exec-out run-as so.stencil.tern cat "$path" > "$out/android-$variant.png"
fi
