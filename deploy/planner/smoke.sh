#!/bin/sh
set -eu
origin=https://planner.crate.social
revision=${1:-}
check_revision() {
    [ -z "$revision" ] && return 0
    live=$(curl -fsS --max-time 30 -D - -o /dev/null "$origin/healthz" |
        awk 'tolower($1) == "x-planner-revision:" {sub(/\r$/, "", $2); print $2}')
    test "$live" = "$revision" || { echo "Planner health reports revision $live, expected $revision" >&2; return 1; }
}
check() {
    expected=$1
    path=$2
    actual=$(curl --silent --show-error --max-time 30 --output /dev/null --write-out '%{http_code}' "$origin$path")
    test "$actual" = "$expected" || { echo "$path: expected $expected, got $actual" >&2; return 1; }
}
for attempt in 1 2 3 4 5 6; do
    if check 204 /healthz && check 200 /planner && check 401 /planner/assets/calendar.js && check_revision; then break; fi
    test "$attempt" -lt 6 || exit 1
    sleep 10
done
check 401 /planner/assets/tasks.js
check 401 /planner/assets/header.css
check 401 /planner/assets/header.js
check 200 /oauth/atproto/planner-client-metadata.json
check 303 /home
curl -fsS --max-time 30 "$origin/weekly/manifest.webmanifest" |
    jq -e '.id == "/weekly" and .start_url == "/planner" and .scope == "/"' >/dev/null
curl -fsS --max-time 30 "$origin/.well-known/oauth-protected-resource/mcp" |
    jq -e --arg origin "$origin" '.resource == ($origin + "/mcp") and .scopes_supported == ["planner:rhythms"]' >/dev/null
curl -fsS --max-time 30 "$origin/.well-known/muse-client.json" |
    jq -e --arg origin "$origin" '.client_id == ($origin + "/.well-known/muse-client.json") and .scope == "planner:rhythms" and .redirect_uris == ["https://agent.meta.ai/api/hatch/oauth/callback"]' >/dev/null
check 401 /mcp

if [ "${2:-}" = "--require-refresh" ]; then
    curl -fsS --max-time 30 "$origin/.well-known/muse-client.json" |
        jq -e '.grant_types == ["authorization_code", "refresh_token"]' >/dev/null
    curl -fsS --max-time 30 "$origin/.well-known/oauth-authorization-server" |
        jq -e --arg origin "$origin" '.issuer == $origin and .token_endpoint == ($origin + "/oauth/token") and (.grant_types_supported | index("refresh_token") != null)' >/dev/null
fi

if [ "${3:-}" = "--require-workspace-refresh" ]; then
    curl -fsS --max-time 30 "$origin/oauth/atproto/planner-client-metadata.json" |
        jq -e --arg origin "$origin" '
            .client_id == ($origin + "/oauth/atproto/planner-client-metadata.json") and
            .grant_types == ["authorization_code", "refresh_token"]
        ' >/dev/null
fi
