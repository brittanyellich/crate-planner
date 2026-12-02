# Deploy Planner

In GitHub, open **Actions → Deploy Planner → Run workflow** from `main`. The workflow stages the selected commit and deploys the existing `planner-weekly` Worker at `planner.crate.social`. On the first request after an image change, the Worker replaces the old runtime. The workflow waits for the workspace routes and checks OAuth and MCP after startup.

In the GitHub `planner-production` environment, configure the account ID as `CLOUDFLARE_ACCOUNT_ID` and an API token authorized to deploy the existing Worker and Container as the secret `CLOUDFLARE_API_TOKEN`. Set `PLANNER_OPERATOR_DID` to the operator DID already configured on the existing Worker. The Worker retains its existing Planner signing and connector secrets in Cloudflare.

The browser workspace accepts any eligible account on the configured `https://pds.crate.social` PDS. First-time users authorize setup of their own private Planner Space. Each browser or agent session is bound to the DID verified by the PDS and to that account’s Space. The MCP at `https://planner.crate.social/mcp` exposes all 17 tools with explicit `planner:rhythms` consent. Reflections and Planner records live on the PDS. Container restarts can require signing in again because this deployment has no persistent browser session store.

For rollback, record the current Cloudflare deployment before changing it and redeploy the previous known-good image and Worker configuration if the new version fails verification.


Claude and Muse use the same MCP URL. Muse's public client ID is
`https://planner.crate.social/.well-known/muse-client.json`; leave its client
secret blank. Reconnect old Weekly grants to approve the new scope. The earlier
workers.dev Rhythms endpoint was a separate deployment and is no longer needed
for this workflow.

## Standalone repository cutover

The standalone deployment workflow is `deploy-planner.yml`, and its production job is named `deploy`. Each push to main validates the exact commit. With `PLANNER_PRODUCTION_ENABLED=true`, a successful validation stages that commit, deploys the existing `planner-weekly` Worker with `--keep-vars`, and verifies public routes and the `X-Planner-Revision` response header on `/healthz`.

Use a main-restricted `planner-production` environment with a Cloudflare deployment token scoped to the existing account and the existing account ID. Keep the Planner signing JWK and OAuth client secret in the existing Worker bindings. Record the active Cloudflare deployment before cutover, then disable the old repository's deploy workflow before enabling the new producer. Retain the previous Worker version and staging revision for rollback. The Durable Object name, production host, PDS, and Space key remain part of the compatibility contract.

Crate's Pages workflow verifies a successful main-push deployment and refreshes the guide hourly. To request an immediate refresh, provision a dedicated credential with Actions write access only to `collectivesocial/crate` in the main-restricted `crate-docs-dispatch` environment. Set `CRATE_DOCS_ACTIONS_TOKEN` there and enable `PLANNER_DOCS_DISPATCH_ENABLED` after the Crate-side docs refresh is enabled. The dispatcher compares the completed deployment's SHA with live Planner health before invoking Crate's `deploy-landing.yml`.

## Renewable MCP grants

Planner offers a **Keep this connector signed in** choice during agent consent. A new opted-in grant can renew across container restarts until it is revoked or the 30-day grant lifetime ends. The advertised Planner scope stays the same. Browser and Space setup grants use their existing consent and storage paths.

The production workflow checks for the Worker secret `PLANNER_MCP_GRANT_KEY`. If absent, it generates a dedicated 256-bit key and uploads it alongside the new Worker version. Existing key values are preserved on later deployments. Keep the key binding when rolling back. Replacing or deleting it makes existing encrypted grants unreadable.

The container encrypts MCP grant and upstream session records before sending them through a private outbound bridge to the existing Planner Durable Object. The production health gate checks the bridge during startup, and release smoke checks refresh discovery for the public issuer and the Muse client profile.

## Renewable workspace browser sessions

An optional, dedicated Worker secret, `PLANNER_WORKSPACE_SESSION_KEY`, enables browser workspace sessions for up to seven days. Use an independent base64-encoded 32-byte key and retain it across releases. Browser sessions use a separate encryption context and the private Durable Object bridge. Setup, Weekly Review, and MCP use their existing client profiles. After verified authorization, `/planner` automatically opens an existing workspace session. Signing out removes its stored session.

The workspace's existing OAuth client advertises refresh only while browser persistence is configured. Enable the secret only after reviewing the browser changes and verifying the deployed provider supports this profile. Any existing in-process workspace session needs a fresh sign-in after its container is replaced.
