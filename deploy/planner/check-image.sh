#!/bin/sh
set -eu

stage=$(sh deploy/planner/stage.sh HEAD)
image="crate-planner-ci:$(git rev-parse --short HEAD)"
container=
cleanup() {
    if [ -n "$container" ]; then
        docker rm -f "$container" >/dev/null 2>&1 || true
    fi
    rm -rf "$stage"
}
trap cleanup EXIT
docker build --tag "$image" "$stage"
key=$(node -e '
  const { privateKey } = require("node:crypto").generateKeyPairSync("ec", { namedCurve: "P-256" });
  process.stdout.write(JSON.stringify({ ...privateKey.export({ format: "jwk" }), kid: "synthetic-ci" }));
')
container=$(docker run --detach --publish 127.0.0.1::8082 \
    --env "PLANNER_SIGNING_JWK=$key" \
    --env SPACE_MCP_WEEKLY_RELEASE_RESOURCE=https://planner.crate.social/mcp \
    --env SPACE_MCP_WEEKLY_RELEASE_LOGIN_PDS=https://fixture-pds.example \
    --env SPACE_MCP_WEEKLY_RELEASE_OPERATOR_DID=did:plc:abcdefghijklmnopqrstuvwx \
    --env SPACE_MCP_WEEKLY_RELEASE_ALLOWED_DIDS=did:plc:abcdefghijklmnopqrstuvwx \
    --env SPACE_MCP_WEEKLY_RELEASE_CLIENT_ID=synthetic \
    --env SPACE_MCP_WEEKLY_RELEASE_CLIENT_SECRET=synthetic-ci-fixture-only-long-secret \
    --env SPACE_MCP_WEEKLY_RELEASE_SPACE_KEY=weekly \
    --env SPACE_MCP_WEEKLY_RELEASE_ENABLE_RHYTHMS=true \
    --env SPACE_MCP_WEEKLY_RELEASE_ENABLE_FULL_MCP=true \
    --env SPACE_MCP_WEEKLY_RELEASE_BIND=0.0.0.0:8082 "$image")
for notice in LICENSE THIRD_PARTY_NOTICES.md FONT-LICENSES.txt; do
    docker exec "$container" cat "/app/$notice" > "$stage/runtime-$notice"
    case "$notice" in
        FONT-LICENSES.txt) source="$stage/web/weekly/$notice" ;;
        *) source="$stage/$notice" ;;
    esac
    cmp "$source" "$stage/runtime-$notice"
done
address=$(docker port "$container" 8082/tcp) || { docker logs "$container"; exit 1; }
origin="http://$address"
curl -fsS --retry 8 --retry-connrefused "$origin/healthz"
curl -fsS "$origin/planner" >/dev/null
curl -fsS "$origin/weekly/manifest.webmanifest" |
    jq -e '.id == "/weekly" and .start_url == "/planner" and .scope == "/"' >/dev/null
curl -fsS "$origin/.well-known/oauth-protected-resource/mcp" |
    jq -e '.resource == "https://planner.crate.social/mcp" and .scopes_supported == ["planner:rhythms"]' >/dev/null
curl -fsS "$origin/.well-known/oauth-protected-resource" > "$stage/prm-root.json"
curl -fsS "$origin/.well-known/oauth-protected-resource/mcp" > "$stage/prm-path.json"
cmp "$stage/prm-root.json" "$stage/prm-path.json"
cat > "$stage/security-expected.txt" <<'EOF'
Contact: https://github.com/brittanyellich/crate-planner/security/advisories/new
Expires: 2027-12-18T00:00:00.000Z
Preferred-Languages: en
Canonical: https://planner.crate.social/.well-known/security.txt
EOF
for path in /.well-known/security.txt /security.txt; do
    status=$(curl -fsS -D "$stage/security-headers.txt" -o "$stage/security-response.txt" -w '%{http_code}' "$origin$path")
    test "$status" = 200
    tr -d '\r' < "$stage/security-headers.txt" | grep -iFx 'content-type: text/plain; charset=utf-8' >/dev/null
    cmp "$stage/security-expected.txt" "$stage/security-response.txt"
done
curl -fsS "$origin/llms.txt" | grep -F 'https://planner.crate.social/mcp' >/dev/null
curl -fsSL "$origin/" | grep -F 'For agents' >/dev/null
for icon in logo.svg icon-192.png icon-512.png; do
    curl -fsS "$origin/weekly/assets/$icon" -o "$stage/$icon"
    cmp "$stage/web/weekly/$icon" "$stage/$icon"
done
status=$(curl -sS -o /dev/null -w '%{http_code}' "$origin/mcp")
test "$status" = 401
