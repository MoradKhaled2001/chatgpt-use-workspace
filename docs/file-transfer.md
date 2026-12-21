# PC ↔ ChatGPT file transfer

Downloads use the existing MCP listener and public tunnel. No separate deployment
or file-hosting provider is involved. Node >=22 is needed for imports; Rust serves
HTTP exports directly.

## Configuration

Set these variables on the MCP process before startup:

- `CHATGPT_USE_PUBLIC_URL`: the HTTPS origin used by your connector, e.g.
  `https://your-tunnel.trycloudflare.com`. Use a DNS hostname, optionally a port;
  no path, query, credentials, IP address or localhost. A trailing slash is accepted.
  This is explicit configuration, never an untrusted Host-header inference.
  The project does not launch/discover cloudflared itself. When a quick tunnel
  changes address, update this variable and restart MCP.
- `CHATGPT_USE_EXPORT_MAX_BYTES`: positive integer; defaults to 10 GiB per file.
  Independent of MCP upload/share limits. Snapshots need equivalent free space
  in the server account's temporary directory.
- `CHATGPT_USE_IMPORT_URLS`: JSON array of exact approved source URLs, including
  query strings. No wildcards or redirects. Example PowerShell:
  `$env:CHATGPT_USE_IMPORT_URLS = '["https://files.example.com/temporary?signature=..."]'`.
  Only grant URLs whose host and DNS you trust. These grants permit network access;
  they are not an OS/network sandbox. Treat signed URLs as credentials. No browser
  cookies or connector credentials are forwarded.

Keep your existing startup arguments:

```powershell
$env:CHATGPT_USE_PUBLIC_URL = 'https://your-tunnel.trycloudflare.com'
chatgpt-use mcp --port 8788 --profile full --cwd D:\ExampleProject --auth-mode oauth
```

The tunnel must route `/files/*` as well as MCP/OAuth routes to that same port.
Missing/invalid public configuration produces:
“Public URL is not configured. Set CHATGPT_USE_PUBLIC_URL or start the supported tunnel.”
No localhost download link is returned. Setting an origin does not start or verify
a tunnel. The server must stay running for links to work.

## Send a file to the user

Call `export_file`:

```json
{"path":"dist/bee-labs-build.zip","ttl_seconds":3600}
```

Or call `transfer_file`:

```json
{"direction":"to_chat","path":"dist/bee-labs-build.zip"}
```

Results include `success`, `export_id`, original `name`, `size`, `sha256`,
ISO-8601 UTC `expires_at`, and a real HTTPS `download_url`:
`https://your-tunnel/files/<256-bit-token>/<encoded-original-name>`.
The MCP response never embeds the file bytes.

For “Build the project and send it to me here”, build, create the ZIP, export it,
then reply with `[Download build](<the returned download_url>)`.

Relative paths resolve inside `--cwd`. Absolute paths must be inside that
workspace or an explicitly configured `--allow-root` directory. No external root
is implicitly granted. Directories, traversal, Git internals, symlinks and reparse
components are rejected using the existing workspace path checks.

Exports default to one hour; `ttl_seconds` accepts 1–86400. At most 32 exports
are active per server, with eight concurrent downloads (excess requests receive
503). Each snapshot and SHA-256 calculation uses a 64 KiB buffer. Later edits or
deletion of the original do not change exported bytes. GET/HEAD and single byte
ranges are supported; invalid/multi-range requests return 416. Arabic, spaces and
special characters are UTF-8 percent encoded. `Content-Disposition` supplies the
original filename using `filename*` plus an ASCII fallback. Common build/media
MIME types are mapped by extension; unknown types use `application/octet-stream`.
Downloads are always attachments.

Use `list_exports({})` for active metadata without source paths. Use
`revoke_export({"export_id":"RETURNED_ID"})` to invalidate a link immediately.
Invalid/expired/revoked tokens return 404. Already sent/network-buffered bytes
cannot be recalled; streams check revocation/expiry before each read. Revocation
only removes the session/snapshot, never the original. Listing and revocation
are scoped to the creating workspace.

## Save an incoming ChatGPT file

Call `import_chat_file` for an accessible, explicitly granted temporary URL:

```json
{"source_url":"https://files.example.com/temporary?signature=...","destination":"incoming/project.zip","sha256":"OPTIONAL_64_HEX_DIGITS"}
```

Or add `"direction":"to_pc"` and call `transfer_file`. URL mode requires trusted
or dangerous permission mode, an exact configured URL grant, and HTTPS (literal
loopback HTTP is allowed for offline fixtures). It rejects redirects and HTTP
errors. It reuses existing upload reservation, chunk validation, checksum
validation and atomic no-overwrite publication. Provide `size` if Content-Length
is unavailable or differs from decoded bytes. The received byte count must match.
Downloads have a 20-second network timeout; use chunks for slower transfers.

MCP cannot automatically obtain attachment bytes, cookies or private sandbox
paths. `file://`, `sandbox:` and inaccessible ChatGPT handles cannot be fetched.
If the model can read attachment bytes, use:

1. `import_chat_file({"destination":"incoming/project.zip","size":12345,"sha256":"..."})`
   without source_url. It returns `mode: "chunked"`, `upload_id`, `max_chunk_bytes`
   and the next tool names.
2. `upload_chunk({"upload_id":"...","offset":0,"data_base64":"..."})` repeatedly,
   at sequential byte offsets, at most 192 KiB decoded per call.
3. `finish_upload({"upload_id":"..."})` verifies and publishes the new file.
4. `cancel_upload({"upload_id":"..."})` discards an interrupted upload.

Chunk mode needs no network permission. Both import modes retain the existing
256 MiB total active upload reservation and one-hour expiry. Destinations are
never silently overwritten; checksum failure discards partial data. For “put
this in D:\Projects”, configure `--allow-root D:\Projects` and supply an absolute
file destination such as `D:\Projects\project.zip`. If the model has neither
accessible bytes nor an approved URL, it must report the limitation.

## Security and compatibility

A download URL is a bearer capability: anyone holding it can download its one
snapshot until expiry/revocation. No connector OAuth token is needed in the user's
browser. Creation/revocation remains behind existing MCP authentication and
full-profile approval rules; listing is read-only. URL filenames are matched to
registered tokens, never interpreted as filesystem paths. No directory listing
exists. Responses use no-store, nosniff and no-referrer. Keep capabilities private;
tunnel/access logs may contain request URLs.

Snapshots are removed on expiry, revocation and graceful shutdown after readers
release them. Forced termination can leave randomly named `chatgpt-use-export-*`
files in the account's temporary directory. Sessions never survive restart, so
these files are no longer downloadable. Like existing workspace tools, path
checks are not an OS boundary against local processes racing filesystem changes.
Exported content is never executed.

Existing share/read/revoke, upload, copy and import tools retain their APIs.
`share_file` remains an internal chunk-readable handle; `import_file_from_url`
remains loopback-only. OAuth and token startup APIs are unchanged.

## Offline verification

After the standard Cargo/Node checks, run:

```text
node --test tests/file-transfer.test.cjs
```

This starts a real loopback MCP process using the release binary (override with
`CHATGPT_USE_TEST_BINARY`), creates a ZIP and 270 MiB file, downloads separate
copies, compares SHA-256, and checks revocation/expiry, headers, Unicode, ranges,
path restrictions and imports. The generated HTTPS URL's path is routed to the
local listener. It does not test public DNS, TLS, cloudflared or live ChatGPT, and
never opens the signed-in browser.
