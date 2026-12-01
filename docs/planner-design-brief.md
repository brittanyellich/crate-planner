# Planner surface design brief

Planner is a private workspace for deciding what matters today, reflecting at the end of a period, and translating longer-term goals into smaller commitments. An alternate client can reuse the Planner Space and account MCP tools while choosing its own visual language. The reference interface uses Fraunces for headings, Plus Jakarta Sans for controls, indigo for primary actions, and distinct Compass category colors. Keep the navigation and active-page treatment consistent across screens.

## Interaction contract

Use the signed-in user's local date for daily keys, ISO week years for weekly keys, and explicit `YYYY-MM`, `YYYY-Qn`, and `YYYY` values for longer periods. Read the latest record before editing, preserve fields the client does not own, and pass the last observed value as `previous` for daily changes and goal outcomes. On conflict, reload and let the user reconcile changes. Keep browser-session setup, connector consent, and data access separate. Present only actions advertised by the user's connected MCP server.

### Home

Start with today's date and the next useful action. Show a plan prompt before 10 a.m. when today's plan is incomplete, an unfinished yesterday-review prompt in the same window, and today's unfinished review from 3:30 p.m. until 10 p.m. Skip is a browser preference keyed by prompt and local date. Below the prompts, show the previous week's review invitation, current weekly goals, today's focus and tasks, an hourly schedule, and upcoming review dates. Let users add tasks, complete or reopen them, star wins, and expand a single layer of subtasks.

- Read with `planner_home` using `day`, `week`, and `closed`. It returns the dashboard data and yesterday's review status.
- Create or change tasks with `planner_save_daily_change`. Reuse the same record key for completion, reopening, stars, and checklist edits.
- Navigate to Today, Reviews, or Plans for the requested date or period. The clock, prompt dismissal, subtask expansion and navigation are client state.

### Today

Show the selected day and a read-only plan summary with a pencil to edit. Keep the schedule, task list, routine checks and Daily Wrap available without opening the plan editor. Show manual schedule items, calendar events and focus blocks in the same hourly view. Reveal timing and join links on hover or keyboard focus. Provide separate add actions for appointments and focus blocks. Show earlier unfinished tasks and a collapsible Someday list with explicit actions to bring a task into the selected day. Daily Wrap records a note, completion, and wins. The weekly evidence view summarizes completed and open tasks, routine checks, and selected wins.

- Read a date or ISO week with `planner_daily_context`. It includes day records, tasks, carry candidates, Someday items, routine checks, calendar events, and meeting-note references.
- Save the plan, wrap note, schedule items, focus blocks and task changes with `planner_save_daily_change`. Tasks use a single `checklist` array. Carry and reschedule update the existing task and append a triage entry. Supply a `link` only when a destination exists.
- Link an Obsidian note and action items using a meeting-note record in `planner_save_daily_change`. Use `planner_calendar_set` for an agent-provided calendar feed and `planner_routine_tick` for a persisted routine check. Agent-supplied events are stored in the private Planner Space as a date-keyed `social.crate.planner.calendarDay` record. Call `planner_calendar_set` once per date to populate a week. Each call replaces that date’s supplied events, and an empty list clears them. Manual appointments and focus blocks are stored in the day record and remain available after a calendar refresh.

#### Update a subtask without losing existing work

Read the current task with `planner_daily_context` or `get_record`. Keep its record key and pass the full observed task as `previous` to `planner_save_daily_change`. Build `record` from that task, preserving all its fields, and append the new `{ "title": "...", "done": false }` entry to the existing `checklist` (or start an empty checklist if the field is absent). To check off or reopen a subtask, change only that entry’s `done` value in the copied checklist.

The tool replaces only the task at that key. Other daily records, tasks, notes, and schedule items are unaffected. Because the submitted task is a full replacement, leaving existing entries out of the checklist removes them. If the observed task is stale, reload it and reapply the intended edit to the latest checklist before retrying.

### Reviews

Offer Weekly, Monthly, Quarterly and Annual in one picker. Use the selected week, month, quarter or year in the label and deep link. Place prior evidence, saved entries and goal outcomes beside the reflection prompts. Weekly brings forward day and task evidence. Quarterly and Annual can record Compass scores and compare them with the opening baseline. Show a clear save result, keep review entries readable after reload, and link to the corresponding plan.

- Weekly uses `planner_list_weekly_reviews` and `planner_save_weekly_review`, plus `planner_daily_context` for weekly evidence. The hosted Weekly connector offers `list_weekly_reflections` and `save_weekly_reflection` for its reflection contract.
- Other rhythms use `planner_load_review` and `planner_save_period_review`. Use `planner_save_goal_outcome` with the observed goal record and `planner_save_review_compass` with one score per area. Compare the returned opening and current values locally.
- Selecting evidence, choosing a period, and opening a corresponding plan are UI actions.

### Plans

Offer Weekly, Monthly, Quarterly and Annual. Default Annual to next year. Show saved goals for the selected interval alongside a compact add form. A standalone goal needs a title, kind and area. A linked goal inherits the parent's area. Only offer parent goals that are valid for the selected horizon, and always allow No parent goal.

- Read with `planner_load_plan`. Save with `planner_save_period_goal`, supplying the rhythm and period along with title, kind, and either `area` or `parent_goal`.
- Keep form visibility, period switching and the optional parent selection in the client.

### Realign

Offer the annual planning walkthrough in November and December. Preserve the categorized Compass, progress indicators and multiple paths through the draft. Users can resume where they left off, choose any section, and finish when ready. Use the Planner accent for navigation and primary actions. Keep Weekly Review out of the annual walkthrough.

- Use `planner_realign_load` to open or resume the draft. Save changes with `planner_realign_save` using the returned revision. Finalize exactly that saved revision with `planner_realign_finish` so the draft becomes native Planner records.
- Tabs, steps, the interactive Compass, progress counters and retry affordances are UI. Writing a Compass score within the walkthrough changes the draft until finalization. Editing a period review's Compass uses the separate review operation.

### Connect Agent

Show the environment's exact remote MCP URL, the steps to add it to an agent, the scope the user will consent to, and a clear Back to Planner action. Keep demo data and the real account visibly distinct.

- This surface uses MCP discovery and OAuth in the target agent. Connecting, disconnecting, and managing consent are protocol or application operations. They are not Planner record tools.

## Connector coverage

The hosted Rhythms profile exposes the Planner data actions on Home, Today, Review, Plans, and Realign. It uses the same operations and Lexicons as the browser. Agent consent includes writing calendar snapshots and the annual records that Realign can finalize. The browser and agent authorize independently.

The unified production connector at `https://planner.crate.social/mcp` exposes all 17 tools under `planner:rhythms`. Previously authorized Weekly clients reconnect to approve the expanded scope. Browser-only controls such as opening a form or skipping a reminder remain client-side.
