# Personal planner

The planner gives people a place to reflect, choose a few priorities, and carry them into daily life. Use one personal space, `social.crate.planner.notebook`, for all years. Filter by the record's year and period. Link weekly goals to monthly goals and monthly goals to annual goals.

The life compass covers Personal, Fun + Recreation, Work + Learning, Family + Relationships, Health + Wellness, Spiritual + Personal Growth, Financial, and Physical Environment.

| Record | Contents |
| --- | --- |
| `checkin` | Energy from 1 to 10, feelings, and what's weighing on or lifting the person |
| `reflection` | Prompt and answer pairs by ritual and period |
| `compass` | Score and target from 1 to 10 for each area, with up to three focus areas |
| `intentions` | One per year, keyed by year. Word, values, yes/no choices, habits, and why each focus area matters |
| `goal` | Area, stretch/progress/maintain, annual/monthly/weekly horizon, status, and parent goal |
| `routine` | Habit, cadence, anchor, and linked intention |
| `routineLog` | One entry per routine per day |
| `letter` | One per year, keyed by year. Letter to self and affirmations |
| `realignStep` | Immutable completed step keyed by year and step. Records the chosen full or short path |

## Rituals

1. **Annual realignment** starts with a check-in, then looks back, scores the compass, explores what to release and what sparked energy, chooses intentions and a word, sets goals, anchors routines, and ends with a letter. Offer a short path of check-in, compass, and word. Save progress at each step so a later session can resume.
2. **Weekly review** starts with wins, then covers what worked, what didn't, lessons, and adjustments. Close out last week's goals and choose next week's actions from the relevant monthly goals.
3. **Monthly goals** use the month's weekly reflections and turn annual goals into concrete plans by area.
4. **Quarterly compass** collects fresh scores before showing old ones, compares against the year's starting scores, and helps the person keep, revise, pause, or release goals.

Keep the tone supportive and make the next step small. Releasing a goal is a valid outcome. Aim for one to three stretch goals for the year.

## Planner tools and validation

The four planner prompts call `planner_context` for a single period. Annual
resume reads the saved checkpoint prefix and returns the next step and
record keys for that year. A quarterly comparison requires the key of a
compass saved for the selected quarter before returning the year's starting
scores. The baseline is the periodless annual compass. If several exist,
the earliest record key is used. If none exists, the comparison is empty.
Weekly and monthly goals reference a parent goal by record key. Their
parent must match the expected horizon, planning year, and area. A weekly
goal's ISO week must overlap its parent's month.

Authenticated MCP startup accepts one or more explicit writable collection
NSIDs after the account DID. Pass only the collections needed for the
selected ritual. Goal consent covers create and update. Other writable
collections get create scope. The same account can export declared
collections as JSON or Markdown with `export_space`.

The native JSON restore accepts an export for this exact account, template,
and space. It validates all records and checks for conflicting keys before
writing. Matching records are skipped. New records are created with their
original keys, with annual parents before monthly and weekly descendants.
If the PDS fails partway through, rerun the same import to complete missing
records. Imports do not replace conflicting existing records.

The synthetic MCP acceptance test covers an interrupted annual short path,
weekly and monthly goal linkage, quarterly score reveal, import twice, and
Markdown output. The [isolated fixture checks](../README.md#develop)
uses a fresh Space. The live test used a new Space key on the authorized
test account, outside its existing planner Space.

## Realign for 2027 UI

The [Realign port](realign.md) serves the original workflow alongside MCP.
It stores the editable browser draft in the authorized planner Space and
can import an original browser JSON snapshot into native planner records.
The synthetic fixture was captured by running the supplied page offline.

### Connect from Claude using its published identity

The invited Weekly Review release can advertise support for Claude's
published client metadata document. In Claude, add the Planner MCP URL
as a custom connector and choose **Use Claude's published identity**.
Enter your invited AT Protocol handle on Planner's account screen and
approve the separate reflection grant.

Planner pins Claude's published client identifier
`https://claude.ai/oauth/mcp-oauth-client-metadata` and its exact callback
`https://claude.ai/api/mcp/auth_callback`. It does not fetch arbitrary
client identifiers or accept dynamic callback URLs. The public client
uses S256 PKCE without a client secret. Existing preregistered clients
continue to authenticate with their own secrets. The PDS OAuth grant
stays inside Planner.

The local integration test
`weekly_shared_site_isolates_two_browser_and_agent_accounts` exercises
metadata discovery, public client sign-in, a scoped MCP read, and
revocation without affecting another connector or browser session.
A real Claude connector requires a separately approved hosted test.

### Opt-in hosted browser workspace

For a disposable rehearsal of the wider app, the invited release profile
accepts `SPACE_MCP_WEEKLY_RELEASE_ENABLE_RHYTHMS=true` with an explicit
`SPACE_MCP_WEEKLY_RELEASE_ALLOWED_DIDS` list. Open `/planner` on the same
origin as Weekly Review. Set up the disposable Space through Weekly
Review first, then sign in to the workspace. The feature flag defaults off.

The workspace has its own AT Protocol client metadata, consent, and
HttpOnly browser session. It can save days, tasks, routine checks,
reflections, Compass scores, goals, and Realign drafts for the verified
owner. The MCP connector retains its existing weekly reflection grant.
Workspace sign-out revokes that browser session. Space installation,
bulk import, and record deletion are outside the workspace grant.

For a local HTTPS rehearsal with a synthetic PDS, run
`cargo test --locked hosted_rhythms_native_chrome -- --ignored` with the
same Chrome and Playwright settings as the weekly test.
