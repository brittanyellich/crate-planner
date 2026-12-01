# Scheduled planner recovery

The recovery worker is a separate `planner-backup` command. The hosted
discovery process does not serve recovery tools or store these grants.
Use a read-only app for scheduled exports and a distinct restore app for
operator-authorized creates in explicitly approved collections. Both profiles
target the same verified planner DID and canonical personal Space.

## Profiles

Set these values separately for the scheduler and the restore operator.
Prepare empty private state and artifact directories with mode `0700`.
Keys are binary 32-byte files with mode `0600`. Use the approved secret
store to supply separate grant-store keys and P-256 signing keys per app.
Mount worker key files directly as regular files owned by the effective worker
UID with mode `0600`. If the secret provider supplies a symlink or a file
owned by another UID, stage a private copy under the worker UID before starting
the worker.
The artifact key can be handed to the approved restore operator separately
from a selected encrypted backup.

| Setting | Purpose |
| --- | --- |
| `SPACE_BACKUP_ROLE` | `read` for the scheduled worker or `restore` for manual recovery. |
| `SPACE_BACKUP_ORIGIN` | Dedicated HTTPS origin for that app's client ID. Use different origins for read and restore. |
| `SPACE_BACKUP_DID`, `SPACE_BACKUP_PDS` | Verified operator PLC DID and its exact HTTPS PDS origin. |
| `SPACE_BACKUP_CLIENT_JWK` | Private P-256 signing JWK with a key ID for that app. |
| `SPACE_BACKUP_STORE_DIR`, `SPACE_BACKUP_STORE_KEY_FILE` | Profile-specific locked directory and encryption key file. |
| `SPACE_BACKUP_ARTIFACT_KEY_FILE` | Separate key file for authenticating and decrypting backup files. |
| `SPACE_BACKUP_RESTORE_COLLECTIONS` | Space-delimited collection IDs approved for create. Set only on restore. |
| `SPACE_BACKUP_CALLBACK_PORT` | Port of the temporary loopback enrollment callback. Set only for enrollment. |

`space-templates planner-backup metadata templates/planner` prints the
public AT Protocol client metadata. Serve it at the client ID URL. During
enrollment, forward only its exact HTTPS callback path
`/oauth/atproto/callback` to the configured loopback port. Exclude callback
queries, bodies, and authorization headers from proxy logs. Run
`space-templates planner-backup enroll templates/planner` and approve the
displayed PDS scope for the correct app. Stop forwarding the callback when
enrollment completes. Metadata, issuer, refresh support, and consent must
be verified with the approved live test PDS before relying on the worker.

The encrypted Atrium session binds the DID, issuer/PDS, OAuth client ID,
Space, role, and exact scope set. Its profile lock spans OAuth refresh and
the entire job. A refreshed token is persisted with an atomic encrypted
file replacement before it is used. Jobs and revocation fail closed
when the profile is busy. If power loss or a write failure interrupts
refresh rotation after the issuer commits it, an operator may need to
revoke and enroll again.

## OS scheduling

Use the approved host's existing scheduler. On a Linux host with systemd,
a user timer can invoke a small wrapper under the dedicated scheduler
identity. The wrapper needs its own read profile only.

```sh
#!/bin/sh
set -eu
umask 077
stamp=$(date -u +%Y%m%dT%H%M%SZ)
exec /approved/bin/space-templates planner-backup run /approved/templates/planner \
  "/private/backup-artifacts/planner-${stamp}.enc"
```

Example user service and timer, kept as reference until approved:

```ini
# planner-backup.service
[Service]
Type=oneshot
UMask=0077
EnvironmentFile=/approved/private/backup-read.env
ExecStart=/approved/bin/run-planner-backup
TimeoutStartSec=150

# planner-backup.timer
[Timer]
OnCalendar=*-*-* 03:00:00 UTC
Persistent=true
```

Pass an unused path for each run. The worker publishes a private encrypted
file atomically and refuses to overwrite an existing file. Successful
stdout contains a record count and ciphertext SHA-256. The scheduler
provides the run timestamp. Restrict retained ciphertext and independently
protect an authorized copy of its artifact key.

## Restore and revoke

Use the restore profile by hand with
`space-templates planner-backup restore templates/planner /private/selected.enc`.
The artifact must authenticate for the selected Space before records are
written. The importer refuses conflicts and reusing the same artifact
skips identical rows. Restore does not delete or update records.

Run `space-templates planner-backup revoke templates/planner` with the local
profile's binding and store key to remove that profile's session. This
takes the same lock as a running job. For complete revocation, also revoke
the corresponding app authorization at the PDS through its operator
workflow. The other profile and already exported ciphertext remain
independent. Select the specific app by client ID when revoking upstream.

The synthetic restart test loads independent expired grants from disk,
refreshes and persists them through Atrium, disables one local grant,
and restores through the other. Live consent and refresh behavior,
scheduler installation, ciphertext destination and retention, and a
live same-Space restore still require approval and verification.

## Recover an unreadable local grant

When a session cannot be read, run
`space-templates planner-backup reset templates/planner` with the original
profile settings and store key. Reset authenticates a separate encrypted
profile marker under the same lock as a running job. It moves the unreadable
file into a private quarantine under the profile directory. A readable
session must use the normal revoke workflow. Reset leaves the corresponding
PDS authorization active. Revoke that app at the PDS as appropriate, then
rerun `enroll` with the same profile. Handle quarantined bytes as credentials.

A readable session from before profile markers is bound on its next successful
store write, including a refresh. If an older session is already unreadable
or the marker or key is lost, preserve the old directory and enroll in a new
private directory after verifying the app and revoking its old grant at the PDS.

## Disposable Space drill

Use `planner-backup --space-key <pilot-key> <operation> ...` for every
operation on a disposable planner Space, including metadata generation,
enrollment, the scheduler wrapper, restore, local revoke and reset. Use
the exact key from the fresh Space installation for both profiles.
Configure dedicated app identities and empty profile directories. The
worker rejects a profile or artifact bound to another Space, even with
the same account and encryption key. Existing invocations without the flag
continue to target `self`.

The worker requests offline operation using AT Protocol's `refresh_token`
client metadata grant type and requires a nonempty refresh token at
enrollment and after rotation. vlpds does not require the OpenID Connect
`offline_access` scope. Extra scopes are rejected. The worker accepts the
provider's equivalent subject-bound authority and parameter ordering while
preserving the exact encrypted profile and Space binding.

### Single-goal deletion gate

The deletion command is separate from both scheduled profiles. After a
successful scheduled backup, pause all writers to the disposable Space and
use an interactive terminal:

```sh
space-templates planner-backup --space-key "$pilot_key" delete-backed-up-goal \
  templates/planner "$encrypted_artifact" "$approved_rkey"
```

The command authenticates the artifact for the exact Space and requires
exactly one independently restorable goal with the specified key. A goal
that references a parent is refused before OAuth. It then starts a one-shot loopback
OAuth flow with a new read-and-delete grant for that Space and collection.
This is separate consent from the backup and restore grants. The PDS
grant is collection-scoped. The command constrains its use to the single
record whose URI and current CID the operator enters. It verifies the
live value against the artifact, rechecks the value and CID after
confirmation, and requires an explicit record-not-found response after
deletion. The transport allows only one outbound delete request, including
when the OAuth library retries an invalid-token response. The Spaces delete contract has no server-side CID precondition.
Keep other writers paused from backup verification through restore and
replay. If delete or post-delete verification fails, retain the encrypted
artifact and determine the exact-key state before proceeding. Revoke the
loopback deletion app at the PDS after the drill.

### Enrollment ingress

The scheduled read and restore worker uses two distinct confidential
client IDs. The localhost development OAuth exception is a public client
and does not replace either confidential profile. An authorized tunnel
operator can reuse the dedicated preview connector on the Mac with two
distinct exact HTTPS hostnames. For each hostname, publish only the public
client metadata and route the HTTPS callback path to that profile's
one-shot loopback listener. Do not send callback queries to ingress logs.
Keep public metadata available until the corresponding grant has been
used and revoked. Remove the callback route after enrollment and remove
metadata ingress after revocation. The existing planner preview hostname,
PDS routes, and wildcard DID route do not need changes.

Confirm the tunnel operator can add and remove these specific routes
before starting enrollment. A connector token runs the connector and
does not grant dashboard route administration. The deletion CLI uses the
PDS-supported local browser callback and needs no new tunnel route.

[AT Protocol OAuth client metadata and localhost development](https://atproto.com/specs/oauth)
