# Proposal: TriCurlAtops

## Summary

TriCurlAtops is a desktop REST client for one person.
It opens fast, needs no account, and keeps every request as a readable file on this computer.

One loop matters most: **type a URL, send it, read the answer, change it, send it again.**
Everything else must stay out of the way of that loop.

## The problem

API clients drift towards being platforms.
Three things then get in the way of someone who only wants to call an API:

1. **Setup comes first.** You choose an account, a workspace and a collection before you can send anything.
2. **The data is somewhere else.** Requests live in a cloud account or a database that only the app can read.
3. **Failures are vague.** "Could not get response" does not say whether the host name, the certificate or a variable was at fault.

## Principles

1. **No setup.** The first request needs no decisions.
2. **Nothing to save.** Edits are written as you type.
3. **All data is local.** TriCurlAtops makes no network call that you did not ask for.
4. **Show what will be sent.** A variable with no value is named before sending, and the exact request is shown after.
5. **Every failure names the step that broke.**
6. **The keyboard is enough** for the whole loop.

## Scope

**Built**

- A built-in collection, with folders, and workspaces in any folder you choose
- Automatic saving, with a warning when a file also changed on disk
- Every method, query parameters and headers, each of which can be switched off
- Bodies: JSON, text, form, multipart with files, and a single file
- Auth: basic, bearer and API key, set on a request or shared by a folder
- Shared variables, environments, and protected environments that ask before changing anything
- Responses: formatted or raw, images, headers, timing, the exact request sent, save to file
- Failures that name the step, with a fix where there is one
- Cancel, timeout, redirects, proxy, extra CA certificate, and per-host certificate skipping
- History with search, resend and copy to a new request
- Import from cURL and OpenAPI 3, and copy as cURL
- A command palette, and light and dark themes, including the well-known ones from code editors

**Not built, and worth adding only when missed**

- OAuth 2.0 sign-in. Paste a token into a variable for now.
- A cookie jar. Set a `Cookie` header for now.
- Using a value from one response in the next request
- GraphQL, WebSocket and streaming responses
- HTTP/2
- Find inside the request body
- An installer
- Import from Insomnia, Postman and Yaak

**Out**

- Accounts, sync, teams, mock servers and API design
- Scripts in requests
- A built-in Git client

## Targets

| Measure | Target | How it is checked |
|---|---|---|
| Cold start to a usable window | Under 2 seconds | Measured by hand on the release build |
| Time that TriCurlAtops adds to a request | Under 20 ms at the median | Test against a local server |
| Listing 1,000 requests | Under 1 second | Test on a real disk |
| Scrolling a large JSON response | Under 50 ms a frame | Window test with about 3 MB |

## Risks

| Risk | Response |
|---|---|
| A good free tool already does this | Use TriCurlAtops for two weeks. If you go back to another tool, write down why. |
| egui is young, and its interface changes between versions | Keep to one version, and update it on purpose |
| TriCurlAtops has its own HTTP code, so it can have its own bugs | Test it against real servers. When a reply looks wrong, compare it with cURL. |
| Scope creeps towards a platform | The "Out" list changes only through a recorded [decision](decisions.md) |
