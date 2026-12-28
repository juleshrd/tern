#!/usr/bin/env bash
# apple.sh DEVICE VARIANT APP: one simulator, one capture.
set -euxo pipefail
platform=$1 variant=$2 app=$3
area=structure; [[ $variant == after ]] && area=diagram
out="$RUNNER_TEMP/diagram-evidence"; mkdir -p "$out"
exec > >(tee "$out/$platform-$variant.log") 2>&1
# Whatever stops the capture, keep what the screen and the app showed.
udid=
finish() {
	set +e
	xcrun simctl io "$udid" screenshot "$out/$platform-$variant-last.png"
	xcrun simctl spawn "$udid" log show --last 5m --style compact --predicate 'process == "Tern"' | tail -300 > "$out/$platform-$variant-app.log"
	xcrun simctl shutdown "$udid"
}
trap finish EXIT
sql='sqlite exec "CREATE TABLE customers(id INTEGER PRIMARY KEY, name TEXT); CREATE TABLE orders(id INTEGER PRIMARY KEY, customer_id INTEGER REFERENCES customers(id), total REAL); CREATE TABLE items(id INTEGER PRIMARY KEY, order_id INTEGER REFERENCES orders(id), name TEXT);"'
udid=$(xcrun simctl list devices available -j | jq -er --arg p "$platform" '[.devices[][] | select(.name | startswith($p))][0].udid')
xcrun simctl boot "$udid" || true
xcrun simctl bootstatus "$udid" -b
xcrun simctl ui "$udid" appearance light
xcrun simctl install "$udid" "$app"
data=$(xcrun simctl get_app_container "$udid" so.stencil.tern data)
xcrun simctl launch "$udid" so.stencil.tern --control 7878 --out "$data/Documents/shots"
sleep 25
commands=('?remote loopback demo@devbox' '?remote wait' 'sqlite memory' "$sql" "sqlite area $area")
[[ $platform == iPad ]] && commands+=(zoom)
python3 .github/diagram-evidence/control.py 7878 "${commands[@]}"
sleep 12
xcrun simctl io "$udid" screenshot "$out/$platform-$variant-screen.png"
path=$(python3 .github/diagram-evidence/control.py 7878 "shot $platform-$variant" | jq -er .png)
cp "$path" "$out/$platform-$variant.png"
