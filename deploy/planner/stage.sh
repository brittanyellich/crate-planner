#!/bin/sh
set -eu

root=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
revision=$(git -C "$root" rev-parse --verify "${1:-HEAD}^{commit}")
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
git -C "$root" archive "$revision" | tar -xf - -C "$stage"
for file in planner-worker.js planner-grant-store.mjs planner-entrypoint.sh wrangler.jsonc; do
    cp "$stage/deploy/planner/$file" "$stage/$file"
done
printf '\nexport const releaseRevision = "%s";\n' "$revision" > "$stage/planner-release-revision.js"
awk '
    /^USER 65532:65532$/ { print "COPY planner-entrypoint.sh /usr/local/bin/planner-entrypoint.sh" }
    /^ENTRYPOINT / {
        print "ENTRYPOINT [\"/bin/sh\", \"/usr/local/bin/planner-entrypoint.sh\"]"
        next
    }
    { print }
' "$stage/Dockerfile" > "$stage/Dockerfile.planner"
mv "$stage/Dockerfile.planner" "$stage/Dockerfile"
printf '\n!planner-entrypoint.sh\n' >> "$stage/.dockerignore"
grep -q '^COPY planner-entrypoint.sh ' "$stage/Dockerfile"
trap - EXIT
printf '%s\n' "$stage"
