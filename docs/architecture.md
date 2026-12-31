# Architecture

## Parts

TriCurlAtops is one process.

```mermaid
flowchart LR
  UI[Interface] --> A[App: open view, save timer]
  A --> S[Service]
  S --> W[Store] --> D[(YAML files)]
  S --> P[Prepare] --> E[HTTP engine, on its own thread] --> API[(Your API)]
  E --> H[History] --> L[(SQLite and body files)]
  E -->|result| A
```

| Path | Owns |
|---|---|
| `src/model.rs` | The data model |
| `src/variables.rs`, `address.rs`, `query.rs`, `json.rs`, `curl.rs`, `openapi.rs` | Filling variables, and reading and writing each format |
| `src/store.rs` | Reading and writing collections |
| `src/prepare.rs` | Turning a saved request into exactly what to send |
| `src/http.rs` | Sending, redirects, timing and naming the step that failed |
| `src/history.rs` | What was sent and received |
| `src/service.rs` | Joining those together. It needs no window, so tests use it directly. |
| `src/ui/` | The interface |
| `src/main.rs` | The window, the Windows dialogs and the single-copy lock |

## How the interface works

- egui draws the whole window again for each frame, from the state in `App`.
- Drawing code does not change the app directly. It adds an action to `Acts`, and the actions run after the frame.
- `App::ui` runs only when Windows asks for drawing. It does not while the screen is locked.
- Saving, receiving results and holding the window open therefore live in `App::logic`, which always runs.

## Life of a request

1. The app finishes any waiting save.
2. `prepare` adds folder headers and auth, and fills variables. It stops if one is unset.
3. A new thread connects and records when each step finishes.
4. The body is decompressed and written to a file. Up to 5 MB is read back for display.
5. History takes over that file.
6. The thread sends the result to the app and asks for a new frame.

Each request uses its own connection.
Cancelling interrupts whichever step is waiting.

## Saving

- The app waits 300 ms after the last edit, then writes the whole request.
- Each save compares the file with the text that was last read. If they differ, nothing is written and the user chooses.
- Files are replaced with a rename, so a crash cannot leave half a file.
- A save that fails is tried again every five seconds, and you stay on that request until it works.
- Closing saves first. The window stays open while a conflict waits for an answer.
- Variables and folder settings do not have this check. The last writer wins.

## Tests

| Command | Covers |
|---|---|
| `cargo test --lib` | Formats, variables and the response viewer |
| `cargo test --test store` | Collections on a real disk |
| `cargo test --test send` | The engine and history against real local servers, including TLS and a proxy |
| `cargo test --test window` | The interface, driven by the names a screen reader would use |

The window tests run the whole interface but do not open a real window.
They do not cover `src/main.rs`, so start the program after changing it.
