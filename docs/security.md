# Security

## Credentials are stored as plain text

This was a [decision](decisions.md), because all data stays on this computer.
It has three effects worth knowing:

- Tokens and passwords are readable in the YAML files and in history.
- **If you put a workspace in Git or a synced folder, its credentials go with it.** Tern does not warn you.
- Anyone who can read your user folder can read them.

## What Tern does defend against

A REST client shows data from servers it does not control.

| Threat | Defence |
|---|---|
| A response contains hostile script | Responses are shown as text or as an image, never as a page. The window is sandboxed, with a strict content security policy. |
| A compromised page reaches the computer | The page gets a fixed list of functions. Main checks the caller and every argument. |
| The window is sent to another site | Navigation and new windows are refused |
| A redirect carries a token to another site | Authorization, cookie and API key headers are dropped when the origin changes. Other headers are kept, including a token you typed into a custom header yourself. |
| A request id points outside the collection | Ids with `..`, a drive or a backslash are refused |
| A mistaken write to production | A protected environment asks first |

Certificates are checked against this computer's trusted list.
Checks can be skipped for one host at a time, and its responses then carry a badge.
