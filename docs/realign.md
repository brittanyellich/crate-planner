# Realign for 2027

The local Realign page keeps the original planner's shortcuts, sections,
Life Compass, goal cards, routine builder, summary, and Markdown copy.
It uses system font fallbacks and works without external font or storage
services. The browser sends data only to the loopback planner server.
Autosave stores the whole 2027 browser draft in the authorized planner
Space. The session token stays in page memory. Reopen the printed URL, enter
the token, and choose **Resume** to return to the last section you edited.
**Look back** is available on the first run even with an empty Space.
Use **Save annual plan** on the summary to create native goal, intention,
Compass, routine, and related records from your saved draft. Identical
retries reuse those records. Conflicts with existing records stop the
save and preserve the draft and existing records.

## Run the port

With an authorized planner DID and HTTPS dev PDS, set `SPACE_DEV_DID`
and `SPACE_DEV_PDS`. Create a fresh local HTTP token, start the server, and
complete the browser OAuth flow. Open the printed `/realign` URL and enter
the local token. Use **Connect** for an installed planner or **Install
planner** to create one.

```sh
export SPACE_TEMPLATES_MCP_TOKEN="$(openssl rand -hex 32)"
cargo run --locked -- mcp-http templates/planner "$SPACE_DEV_PDS" "$SPACE_DEV_DID" \
  social.crate.planner.realignDraft
```

Only `realignDraft` write access is needed for draft editing. Import uses the
additional collections written by the included state. Reuse one server
process per account for draft editing. Revision checks prevent stale
browser tabs on that server from overwriting a newer draft. The alpha PDS
API provides no conditional update across separate server processes.
An unsaved draft stays in the open tab. Use **Download draft JSON** before
reloading after a failed save.

## Save a weekly reflection

After connecting, open **Weekly review**, choose the week, and answer at
least one prompt. **Save reflection** creates a native planner reflection
in the connected Space. The server needs create consent for
`social.crate.planner.reflection`. If the save is uncertain, retry with
the same answers to reuse the same record key.

From an authenticated agent connected to the same Space, ask for the
monthly goals ritual for a month that overlaps the review week. The
`planner_context` response includes the saved reflection in
`weeklyReflections`. In the browser, **Saved reflections** shows that
week's answers from either client. After a reload, reconnect and choose the
week again. Use **Refresh** to pick up changes made while the page is open.

### Test the browser and agent locally

With Node.js and Playwright's Chromium installed, run this from the repo root.

```sh
cargo test --locked planner_weekly_browser_journey -- --ignored --nocapture
```

Set `PLANNER_PLAYWRIGHT_MODULE` to an absolute module path if Playwright is
installed elsewhere. Set `PLANNER_CHROME_PATH` to a compatible installed
Chrome executable to use it instead of Playwright's bundled Chromium. The
test starts the real loopback router on an ephemeral port, uses MCP over a
local duplex stream, and shares one in-memory PDS between them. It verifies
a lost response after the backend commits, retry without a duplicate, agent
readback, and browser readback after reload. No account setup is needed.

## Import the original browser state

Use **Import browser JSON** with a JSON file containing the value stored
under `realign-2027-v1` on the original page. The original page's
**Copy as Markdown** output is for reading. For a JSON copy, open the
original page in the browser where it was used and run this in its console:

```js
copy(localStorage.getItem('realign-2027-v1'))
```

Save the copied JSON to a local file and select it in Realign. Keep the
original copy until the import succeeds.

| Legacy content | Native planner mapping |
| --- | --- |
| Check-in energy and emotional feeling | Check-in, with heavy and lifting text if present |
| Eight complete current and target scores | Periodless annual compass, including starred areas |
| Look back, release, and sparks | Reflections with their original field names and answers. Look back has period 2026 |
| Word, values, commitments, habits, and complete area focus pairs | 2027 intentions |
| Nonblank goal titles with a known kind | Active annual goals with the matching life area and kind |
| Complete routine rows | Habit, cadence, and anchor |
| Letter and hard-day lines | 2027 letter and affirmations |

Known Compass areas accept integer scores from 1 to 10 and preserve missing,
null, or blank string scores as unanswered. Import and autosave reject invalid
scores before writing records. A stored draft with invalid scores reports a
load error and stays intact.

The lossless draft retains everything, including incomplete answers, blanks,
unrecognized fields, check-in dimensions and prompts, compass notes,
intention nuance, goal focus notes, and the routine's free-text intention
and why. A partial compass does not manufacture missing scores. Incomplete
or oversized fields that cannot satisfy a native schema stay in the draft.
The original UI does not record goal links, completion checkpoints, or
record IDs. The importer does not infer them.

Stable target keys are derived from the original slots for multi-record
collections. Year singletons use the existing `2027` key. Import creates
records without overwriting conflicts, skips identical rows on repeat runs,
and writes the complete draft last. If interrupted, retry the same source
file. Later edits autosave the draft. They do not rewrite the imported
planner records.

## Verification

The original fixture came from offline Chrome, not hand-authored JSON.
Rust tests use a synthetic PDS to verify authorization, partial input,
repeat imports, conflict preservation, stale saves, and recovery when
the PDS commits a record but loses its response. A separate Chrome run
used the real loopback HTTP router with a synthetic PDS and verified
installation, import replay, desktop and mobile views, shortcut navigation,
autosave, and reload. Live PDS and browser OAuth were outside this run.

## Try Today and daily wrap locally

Start the same loopback server with write access to
`social.crate.planner.day` and `social.crate.planner.task`. Open `/today`
on the printed loopback origin and connect with the token. Open `/home`
for the dashboard with daily tasks, weekly goals, and upcoming reviews. Use **Save day**
to save daily notes and priorities, and **Daily wrap** to star a completed
task or triage one that is still open. Select an ISO week to see daily
energy, wrap notes and starred tasks. An agent on the same server can
create tasks using `create_record` and read the shared day and week using
`planner_daily_context`.

The local browser journey uses a disposable in-memory PDS:
`cargo test --locked planner_today_browser_mcp_journey -- --ignored`.

Weekly completion counts use the calendar date in the saved completion
timestamp. Open counts describe current plans for that week. Calendar
integration, historical triage counts and hosted access are follow-ups.

## Run the combined local Planner preview

Use a disposable account and HTTPS development PDS for this rehearsal.
Set `SPACE_DEV_DID` and `SPACE_DEV_PDS` for that account, then start the
loopback server with the collections required by the flows you want to try:

```sh
export SPACE_TEMPLATES_MCP_TOKEN="$(openssl rand -hex 32)"
cargo run --locked -- mcp-http templates/planner "$SPACE_DEV_PDS" "$SPACE_DEV_DID" \
  social.crate.planner.realignDraft social.crate.planner.day \
  social.crate.planner.task social.crate.planner.meetingNote \
  social.crate.planner.goal social.crate.planner.reflection \
  social.crate.planner.compass social.crate.planner.routineLog \
  social.crate.planner.checkin social.crate.planner.intentions \
  social.crate.planner.routine social.crate.planner.letter
```

After the account operator approves OAuth, open the printed Home address.
Use the same loopback origin for `/today`, `/review`, `/plan` and
`/realign`. Each page prompts for the local server token. Install a Space
only when the operator has chosen a disposable repository and confirmed
the setup. Keep the local server running to compare the website to MCP.

The automated journeys run without an account or external PDS. Set
`PLANNER_PLAYWRIGHT_MODULE` and, if needed, `PLANNER_CHROME_PATH`, then run:

```sh
cargo test --locked --workspace
cargo test --locked --bin space-templates -- --ignored
```
