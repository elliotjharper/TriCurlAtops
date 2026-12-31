# Decisions

| # | Decision | Rejected | Reason |
|---|---|---|---|
| 1 | TriCurlAtops is a personal tool | Internal or open source product | It needs no accounts, signing, support or onboarding |
| 2 | Workspaces are opt-in | Choosing a workspace first | Requests go into a built-in collection until you ask for a folder of your own |
| 3 | Everything saves itself | An explicit Save | There is nothing to remember and no draft to lose |
| 4 | Credentials are ordinary values | Secret storage, detection and masking | All data stays on this computer |
| 5 | Native Rust with egui | Electron, which the first version used, and Tauri | One small file with no browser inside. The cost is drawing every control ourselves. |
| 6 | Each send has its own thread | An async runtime | One person sends a few requests at a time, and plain threads are easier to follow |
| 7 | Our own HTTP/1.1 client | A client library such as `reqwest` | The failure and timing views need to see each connection step. The cost is no HTTP/2. |
| 8 | YAML, one file per request | A database | Readable without TriCurlAtops, and easy to compare |
| 9 | No scripts in requests | Pre-request scripts | Opening a folder must never run code |
| 10 | A 500 is a response, a DNS error is a failure | One error state | A 500 is an answer |

Decisions 2, 3 and 4 replaced the first draft of the proposal.
That draft had drafts, a Save step and a secret store.

Decisions 5, 6 and 7 replaced the ones made for Electron.
That version is commit `ac9e425`.
