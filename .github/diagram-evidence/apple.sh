#!/usr/bin/env bash
set -euo pipefail
variant=$1
area=structure; [[ $variant == after ]] && area=diagram
out="$RUNNER_TEMP/diagram-evidence"; mkdir -p "$out"
sql='sqlite exec "CREATE TABLE customers(id INTEGER PRIMARY KEY, name TEXT); CREATE TABLE orders(id INTEGER PRIMARY KEY, customer_id INTEGER REFERENCES customers(id), total REAL); CREATE TABLE items(id INTEGER PRIMARY KEY, order_id INTEGER REFERENCES orders(id), name TEXT);"'
tools/ios/build.sh sim -- --locked
tar -czf "$RUNNER_TEMP/Tern-$variant.app.tgz" -C target/ios/sim Tern.app
failed=0
for platform in iPhone iPad; do
  udid=$(xcrun simctl list devices available -j | jq -er --arg p "$platform" '[.devices[][] | select(.name | startswith($p))][0].udid')
  xcrun simctl bootstatus "$udid" -b
  xcrun simctl ui "$udid" appearance light
  xcrun simctl uninstall "$udid" so.stencil.tern 2>/dev/null || true
  xcrun simctl install "$udid" target/ios/sim/Tern.app
  data=$(xcrun simctl get_app_container "$udid" so.stencil.tern data)
  xcrun simctl launch "$udid" so.stencil.tern --control 7878 --out "$data/Documents/shots"
  sleep 15
  commands=('?remote loopback demo@devbox' '?remote wait' 'sqlite memory' "$sql" "sqlite area $area")
  [[ $platform == iPad ]] && commands+=(zoom)
  python3 "$RUNNER_TEMP/diagram-control.py" 7878 "${commands[@]}" || failed=1
  sleep 10
  xcrun simctl io "$udid" screenshot "$out/$platform-$variant-screen.png" || true
  if path=$(python3 "$RUNNER_TEMP/diagram-control.py" 7878 "shot $platform-$variant" | jq -er .png); then cp "$path" "$out/$platform-$variant.png"; else failed=1; fi
  if ((failed)); then xcrun simctl spawn "$udid" log show --last 3m --predicate 'process == "tern"' | tail -40 || true; fi
  xcrun simctl shutdown "$udid" || true
done
exit "$failed"
