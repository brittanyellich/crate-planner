# Personal Spaces dev PDS smoke test

Use a disposable AT Protocol account on a Spaces-capable HTTPS development
PDS. Its authorization server must support the public loopback client and
`space:` permissions. The PDS and authorized applications can read the
records. Use synthetic data. See the [Spaces alpha announcement](https://atproto.com/blog/atproto-spaces-alpha)
for development PDS options.

Set `SPACE_DEV_PDS` to the dev PDS origin and `SPACE_DEV_DID` to the disposable
account's DID. Neither value is a credential. Each operation prints a browser
consent URL and waits for a callback on an ephemeral port bound to 127.0.0.1.
OAuth keys, tokens, and state are kept in process memory. Run these commands
from the project root.

```sh
dev_space() {
  cargo run --locked -- dev templates/planner "$SPACE_DEV_PDS" "$SPACE_DEV_DID" "$@"
}

dev_space install
dev_space install
```

Both calls should report the same PDS-verified URI under `space`. An older
alpha PDS can return the legacy URI, with `canonicalSpace` included separately. An existing space must report the
expected personal policy.

Create local JSON inputs from the synthetic planner example using `jq`.
Use a fresh record key chosen by the PDS and copy it from the returned URI.

```sh
collection=social.crate.planner.goal
jq --arg c "$collection" '.collections[$c].examples[0]' templates/planner/template.json > /tmp/space-templates-goal.json
jq '.title = "Updated dev smoke goal"' /tmp/space-templates-goal.json > /tmp/space-templates-goal-update.json

dev_space create "$collection" /tmp/space-templates-goal.json
```

Set `SMOKE_RKEY` to that returned key, then verify get, filtering, update, and
put. A filtered page may be empty while returning a cursor. Pass the cursor
as the last argument to continue.

```sh
dev_space get "$collection" "$SMOKE_RKEY"
dev_space list-where "$collection" year 2027
dev_space update "$collection" "$SMOKE_RKEY" /tmp/space-templates-goal-update.json
dev_space put "$collection" "$SMOKE_RKEY" /tmp/space-templates-goal.json

jq --arg key "$SMOKE_RKEY" '[{action:"update", rkey:$key, value:.}]' /tmp/space-templates-goal-update.json > /tmp/space-templates-writes.json
dev_space batch "$collection" /tmp/space-templates-writes.json
dev_space get "$collection" "$SMOKE_RKEY"
dev_space delete "$collection" "$SMOKE_RKEY"
dev_space get "$collection" "$SMOKE_RKEY"
```

The second get before deletion should show the updated title. To delete, type
the exact target URI at the interactive prompt and approve only the requested
account and operation in the browser. The final get should return
`RecordNotFound` or `RepoNotFound` if this was the account's only record.

## Verification status

Live browser OAuth and personal-space record operations passed on
`https://pds.crate.social`. The host accepted the older alpha
`at://<did>/space/<spaceType>/self` form. The adapter probes both forms with
read-only requests and requires the expected account, space, and personal
policy before writing. The live run created one synthetic goal, verified get,
filtered listing, update, put, and batch update, then deleted that goal and
verified its absence. The initial install returned success and the later read
verified the resulting space. Reinstall behavior is covered by mock tests.

The development CLI applies create/update batches to one collection. Use
the separate confirmed delete command for deletion. A future MCP surface
needs a server-issued confirmation flow bound to the account and target.

- [Reference alpha Space Lexicons](https://github.com/bluesky-social/atproto/tree/permissioned-data/lexicons/com/atproto/space)
- [AT Protocol OAuth profile](https://atproto.com/specs/oauth)
- [Spaces proposal and scope semantics](https://github.com/bluesky-social/proposals/blob/main/0016-permissioned-data/README.md)
