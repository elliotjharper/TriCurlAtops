# Architecture

## Processes

```mermaid
flowchart LR
  subgraph R[Page: sandboxed]
    UI[React interface]
    Q[Save queue]
  end
  subgraph P[Preload]
    B[window.tern]
  end
  subgraph M[Main process]
    V[Check sender and arguments]
    S[Service]
    W[Store]
    E[HTTP engine]
    H[History]
  end
  UI --> Q --> B
  UI --> B --> V --> S
  S --> W --> D[(YAML files)]
  S --> E --> API[(Your API)]
  S --> H --> L[(SQLite and body files)]
```

| Path | Owns |
|---|---|
| `src/shared` | Data model, variable filling, cURL, query and JSON handling. It imports nothing from Electron. |
| `src/main/store.ts` | Reading and writing collections |
| `src/main/prepare.ts` | Turning a saved request into exactly what to send |
| `src/main/http.ts` | Sending, redirects, timing and naming the step that failed |
| `src/main/history.ts` | What was sent and received |
| `src/main/service.ts` | Joining those together. It needs no window, so tests use it directly. |
| `src/main/index.ts` | The window, dialogs and the checked IPC channels |
| `src/renderer` | The interface |

To add a function that the page can call, add it to `CHANNELS`, to `TernApi`, and to `handlers`.
The type check fails until all three agree.

## Life of a request

1. The page finishes any waiting save, then sends the request with its variables unfilled.
2. Main checks who is calling and the shape of the data.
3. `prepare` adds folder headers and auth, and fills variables. It stops if one is unset.
4. The engine connects and records when each step finishes.
5. The body is decompressed and written to a file. Up to 5 MB is read back for display.
6. History takes over that file.
7. A failure is returned as data, because an error loses its fields when it crosses IPC.

## Saving

- The page waits 300 ms after the last edit, then sends the whole request.
- Saves run one at a time.
- Each save carries the hash of the file as it was last read. If the file no longer matches, nothing is written and the user chooses.
- Files are replaced with a rename, so a crash cannot leave half a file.
- On closing, the window waits up to two seconds for the last save.
- Variables and folder settings do not have the hash check. The last writer wins.

## Tests

| Command | Covers |
|---|---|
| `npm test` | Storage, importers, and the engine against real local servers, including TLS and a proxy |
| `npm run test:e2e` | The real window, with a separate data folder for each test |

The end-to-end tests save screenshots in `test-results/shots`.
