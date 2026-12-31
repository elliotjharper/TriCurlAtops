# Tern

Tern is a local-first desktop REST client for one person, in the same family as Insomnia and Yaak.
A tern flies out and comes back, which is what a request does.

There is no account, no setup and no Save button.
All data stays on this computer, and credentials are stored as plain text.

## Install it

You need Node 22.19 or later, only to build it.

```bash
npm install
npm run package
```

Then run `dist/Tern Setup 0.1.0.exe`.
The installer is not signed, so Windows may ask you to confirm.

## Work on it

| Command | What it does |
|---|---|
| `npm run dev` | Starts the app with hot reload |
| `npm test` | Runs the unit tests |
| `npm run test:e2e` | Builds the app, then drives the real window |
| `npm run typecheck` | Type-checks every process |
| `npm run package` | Builds the installer into `dist/` |

`npm run dev` and the installed app use the same data.
Set `TERN_DATA_DIR` to a folder to keep them apart.

## Documentation

Start with the proposal.

| Document | Answers |
|---|---|
| [Proposal](docs/proposal.md) | What is it, what does it do, and what is left out? |
| [User flow](docs/user-flow.md) | What does a person do, screen by screen? |
| [Architecture](docs/architecture.md) | How do the processes fit together, and how is a request sent? |
| [File format](docs/file-format.md) | What is written to disk, and where? |
| [Security](docs/security.md) | What do we defend against, and how? |
| [Roadmap](docs/roadmap.md) | What is done, and what might come next? |
| [Decisions](docs/decisions.md) | What was chosen, and what was rejected? |
