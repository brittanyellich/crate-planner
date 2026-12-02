#!/bin/sh
set -eu
umask 077
planner_key_dir=$(mktemp -d /tmp/planner-signing.XXXXXX)
key="$planner_key_dir/signing.jwk"
printf '%s' "${PLANNER_SIGNING_JWK:?Missing signing key}" > "$key"
unset PLANNER_SIGNING_JWK
export SPACE_MCP_WEEKLY_RELEASE_AT_JWK_PATH="$key"
if [ -n "${PLANNER_MCP_GRANT_KEY:-}" ]; then
    printf '%s' "$PLANNER_MCP_GRANT_KEY" | base64 -d > "$planner_key_dir/mcp-grants.key"
    unset PLANNER_MCP_GRANT_KEY
    export PLANNER_MCP_GRANT_KEY_PATH="$planner_key_dir/mcp-grants.key"
fi
if [ -n "${PLANNER_WORKSPACE_SESSION_KEY:-}" ]; then
    printf '%s' "$PLANNER_WORKSPACE_SESSION_KEY" | base64 -d > "$planner_key_dir/workspace.key"
    unset PLANNER_WORKSPACE_SESSION_KEY
    export PLANNER_WORKSPACE_SESSION_KEY_PATH="$planner_key_dir/workspace.key"
fi
exec space-templates mcp-hosted-weekly-release /app/planner
