# Spaces SDK compatibility

Reviewed November 28, 2026 against planner main `e5dacd8d39eb207df767fdbb171fa4313ae65b2a` and vlpds main `ae0b5f8eb736527e7628c91aafc42fb75e7d7549`. The [AT Protocol public beta announcement](https://atproto.com/blog/getting-ready-for-the-spaces-public-beta) schedules the reference PDS rollout and Spaces SDK for December 1. The published Rust client at 0.15.0 targets the November 24 alpha wire contract. A published crate version and its supported protocol stage are independent.

| Dependency | Locked version | Planner usage |
| --- | --- | --- |
| [atproto-space-client](https://docs.rs/crate/atproto-space-client/0.15.0), [atproto-space](https://docs.rs/crate/atproto-space/0.15.0), [atproto-identity](https://docs.rs/crate/atproto-identity/0.15.0) | 0.15.0 each | Signed shared sync, URI types and identity resolution. Identity default features are disabled. |
| [atproto-oauth](https://docs.rs/crate/atproto-oauth/0.15.0) | 0.15.0 | Transitive SDK dependency. |
| [atrium-api](https://docs.rs/crate/atrium-api/0.26.0), [atrium-common](https://docs.rs/crate/atrium-common/0.1.4), [atrium-identity](https://docs.rs/crate/atrium-identity/0.2.0), [atrium-oauth](https://docs.rs/crate/atrium-oauth/0.2.0), [atrium-xrpc](https://docs.rs/crate/atrium-xrpc/0.12.4) | 0.26.0, 0.1.4, 0.2.0, 0.2.0, 0.12.4 | Authenticated PDS transport and OAuth lifecycle. API uses the `agent` feature with defaults disabled, and OAuth defaults are disabled. |

The official JavaScript `@atproto/space` registry tags reviewed were `latest=0.0.0-spaces-alpha-20260818022935` and `alpha=0.0.0-spaces-alpha-20261124235736`. The stable releases of `@atproto/api` (0.32.9), `@atproto/oauth-client-node` (0.5.21), and `@atproto/lex` (0.7.1) do not establish a compatible Spaces beta contract.

## Adapter compatibility

- Personal lifecycle and record operations exist in the reviewed vlpds source and in the published Rust SDK. The SDK request helpers take a `SpaceSession` with a raw OAuth access token and DPoP key. Moving these calls off the Atrium session would require deliberate credential ownership and refresh handling. The SDK sends modern `at:space/…` URIs. Its lenient parser exists for legacy references embedded in records, and normalizes their spelling. The planner needs the exact negotiated request spelling and exact write receipts for both modern and previously observed legacy PDS behavior.
- Shared signed sync already uses the published Rust SDK. Keep the separate owner OAuth preflight for `getSpace` and member-scoped credentials for sync. Confirm grant removal, signed receipts, origin boundaries, and opaque cursors before swapping any shared API call.
- The vlpds source review confirms the presence of the expected XRPC surface. The running PDS version and public-beta wire behavior require separate verification. Historical alpha pilot results remain evidence for the paths and server versions exercised then.

## Release gates

1. Check the published package, protocol revision, feature flags, and supported PDS versions after release. Keep the current pins until a candidate demonstrates compatibility.
2. Compare OAuth subject, refresh, scope and DPoP behavior. Compare URI, exact receipt, conditional write, and retry behavior before changing transport. Preserve the application's consent and write boundaries.
3. Run locked Rust checks and synthetic personal and shared integration tests. Then, with separate authorization, use existing isolated test Spaces to exercise personal record operations and shared sync and member removal on the intended PDS version.
