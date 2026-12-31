# File format

The built-in collection and a workspace use the same layout.

```text
tricurlatops.yaml                 format version and shared variables
environments/
  local.yaml
requests/
  payments/
    _folder.yaml          headers and auth shared by the folder
    create-payment.yaml
```

A file name is chosen when a request is created or renamed through *Rename or move*.
Typing in the name field changes only the name inside the file.

## A request

```yaml
name: Create payment
method: POST
url: "{{baseUrl}}/v1/payments"
headers:
  - name: Idempotency-Key
    value: "{{$uuid}}"
  - name: X-Debug
    value: "1"
    enabled: false
auth:
  type: bearer
  token: "{{token}}"
body:
  type: json
  text: |
    {
      "amount": 1250
    }
```

- Values that match the default are left out. Without `auth`, a request uses its folder's auth.
- Parameters are part of `url`. Switched-off ones are in `disabledParams`, where `position` is the place in the whole list, counted from zero.
- Body types are `json`, `text`, `form`, `multipart` and `file`.
- Keys that TriCurlAtops does not know at the top level of a request, folder or environment are kept.

## An environment

```yaml
name: Production
protected: true
variables:
  baseUrl: https://api.example.com
```

## Variables

- `{{name}}` is looked up in the environment, then in the shared variables.
- A value may use other variables.
- `{{$uuid}}`, `{{$timestamp}}` and `{{$isoDate}}` are generated for each use.
- An unknown name stops the send. It is never replaced by nothing.
- A value placed in a URL is not encoded for you.

## Data outside the collection

On Windows this is in `%APPDATA%\TriCurlAtops`.

| Path | Holds |
|---|---|
| `collection/` | *My requests* |
| `history/` | SQLite database and response bodies |
| `settings.json` | Settings, recent workspaces and active environments |
