# Security Policy

## Supported Versions

| Version | Supported |
| --- | --- |
| Latest release | Yes |

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.

Instead, report vulnerabilities privately through GitHub Security Advisories:
https://github.com/cael-apps/caeljson/security/advisories/new

Include a clear description of the issue, reproduction steps (or a sample JSON/JSONL file), and the affected version.

## Security Architecture Summary

CaelJSON treats opened `.json`, `.jsonl`, and `.ndjson` files as untrusted input:
- Every WebView render uses a strict per-render nonce Content Security Policy (`default-src 'none'; script-src 'nonce-...'; connect-src 'none'; frame-src 'none'; object-src 'none'`).
- Untrusted strings containing `</script>`, HTML characters, `U+2028`/`U+2029`, or Unicode bidirectional override controls (`U+202E`, `U+2066`–`U+2069`) are escaped or stripped before rendering or displaying in dialogs.
- JSON parsing enforces bounded file-size and nesting-depth checks and handles invalid UTF-8 sequences safely without crashing or leaking memory.
- UNC network shares (`\\server\share\...`), raw device paths (`\\?\GLOBALROOT\...`, `\\.\...`), NTFS alternate data streams, and escaping symlinks/reparse points are blocked before filesystem canonicalization.
- Single-instance IPC restricts connections locally: Windows named pipes use `PIPE_REJECT_REMOTE_CLIENTS` and the current user's SID, while Linux Unix domain sockets are placed under `$XDG_RUNTIME_DIR` with `0600` permissions.
