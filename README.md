# Crate Planner

Planner stores daily plans, tasks, routines, goals, reviews and annual plans in a private AT Protocol Space. The hosted workspace is at https://planner.crate.social/planner. Agents use https://planner.crate.social/mcp with the `planner:rhythms` scope after separate consent.

<img width="737" height="638" alt="Screenshot of the planner app with a schedule and to do list showing" src="https://github.com/user-attachments/assets/80136bf0-90f0-4bd1-9987-e583a526d20d" />

## Develop

Use Rust 1.100.0 and Node.js. Run `sh deploy/planner/check.sh` to format-check, lint, build, test and validate the Planner template. The optional browser tests require Playwright and Chromium. See [the fixture instructions](tests/fixtures/realign/README.md).

- [Planner workflows](docs/planner.md)
- [Deployment and cutover](deploy/planner/README.md)
- [Font notices](web/weekly/FONT-LICENSES.txt)

## License

Planner is licensed under [MIT](LICENSE). Third-party assets retain the terms listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
