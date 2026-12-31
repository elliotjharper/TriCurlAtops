# Decisions

| # | Decision | Rejected | Reason |
|---|---|---|---|
| 1 | Tern is a personal tool | Internal or open source product | It needs no accounts, signing, support or onboarding |
| 2 | Workspaces are opt-in | Choosing a workspace first | Requests go into a built-in collection until you ask for a folder of your own |
| 3 | Everything saves itself | An explicit Save | There is nothing to remember and no draft to lose |
| 4 | Credentials are ordinary values | Secret storage, detection and masking | All data stays on this computer |
| 5 | Electron | Tauri | One rendering engine, and Node's HTTP stack. The cost is size and memory. |
| 6 | Send from the main process | Fetch in the page | A page is bound by CORS and cannot set every header |
| 7 | Node's own `http` and `https` | undici | They report each connection stage, which the failure and timing views need |
| 8 | YAML, one file per request | A database | Readable without Tern, and easy to compare |
| 9 | No scripts in requests | Pre-request scripts | Opening a folder must never run code |
| 10 | A 500 is a response, a DNS error is a failure | One error state | A 500 is an answer |

Decisions 2, 3 and 4 replaced the first draft of the proposal.
That draft had drafts, a Save step and a secret store.
