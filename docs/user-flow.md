# User flow

The canvas [Tern user flow](https://claude.ai/artifact/Ga787zFG5N1rcqQaPmv3sX) draws these screens.
The step numbers here and on the canvas are the same.
When the two disagree, fix this file first and then the canvas.

```mermaid
flowchart LR
  F1[1 Home] --> F2[2 New request]
  F1 -->|paste or file| F3[3 Import]
  F2 --> F4[4 Build request]
  F3 --> F4
  F4 -->|variable is unset| F5[5 Variables]
  F5 --> F4
  F4 -->|responds| F6[6 Response]
  F4 -->|no reply| F7[7 Failure]
  F7 -->|fix and retry| F4
  F6 -->|edit and resend| F4
  F6 --> F8[8 History]
  F8 -->|resend or copy| F4
  F1 -.->|only if wanted| F9[9 Workspace]
  F9 -.-> F1
```

## 1. Home

- Shown when no request is open. Later launches reopen the last request.
- Pasting a URL or a cURL command here starts a request from it.

## 2. New request

- `Ctrl+N` creates one and puts the cursor in the URL.
- It is saved straight away in the built-in collection, *My requests*.
- An empty unnamed request is reused, so they do not pile up.
- A request without a name is shown by its path.
- A URL without a scheme means `http` for this computer and `https` for everything else.

## 3. Import

- Accepts a cURL command or an OpenAPI 3 file.
- Shows what will be created before writing anything.
- Lists by name everything it could not convert.

## 4. Build request

- Method and URL are on one line, with Params, Headers, Auth and Body below.
- Parameters in the URL and in the Params tab are the same data.
- The full address is shown as you type. An unset variable is named there.
- `Ctrl+Enter` sends from anywhere, and `Esc` cancels.
- Edits are written about a third of a second after you stop typing, and again on closing.
- In a protected environment, methods other than GET, HEAD and OPTIONS ask first.
- If the file also changed on disk, Tern asks which version to keep.

## 5. Variables

- One table has variables down the side, a shared value, and a column for each environment.
- An environment's value wins over the shared one.

## 6. Response

- Status, time and size come first. Then Body, Headers, Timing and Sent.
- Bodies over 5 MB show their start. *Save to file* writes all of it.
- A 404 or 500 is a response and appears here.

## 7. Failure

- Used only when no complete response arrived.
- Shows each step and marks the one that failed.
- An untrusted certificate offers two fixes: choose a CA certificate, or skip checks for that host.

## 8. History

- Everything sent is listed with its status, time and environment.
- *Resend* uses today's variable values.
- *Copy to a new request* leaves the original alone.
- Entries are kept for 30 days by default, and up to 1 GB of bodies.

## 9. Workspace, only if wanted

- A workspace is the same collection in a folder you choose.
- Open one from the collection name in the title bar.
- *My requests* is always there to go back to.

## Shortcuts

| Keys | Action |
|---|---|
| `Ctrl+N` | New request |
| `Ctrl+Enter` | Send |
| `Esc` | Cancel |
| `Ctrl+L` | Go to the URL |
| `Ctrl+K` | Go to any request or command |
| `Ctrl+E` | Variables and environments |
| `Ctrl+H` | History |
| `Ctrl+,` | Settings |
| `Ctrl+F` | Find in the body or response |
