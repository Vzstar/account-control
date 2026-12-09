---
status: accepted
---

# Application-Level AEAD Encryption for Local Account Secrets

Even in a single-node local deployment, every `Channel Account`'s persisted browser session (`Storage State`) and `Proxy Endpoint` credentials must be encrypted by the Rust core using authenticated encryption (AES-256-GCM or XChaCha20-Poly1305) before touching disk, with the master key supplied only via environment variable or OS credential storage (Windows Credential Manager).

## Considered Options

- **Application-level AEAD encryption + externalized master key (chosen)**: Prevents accidental plaintext leakage of 10–30 live creator cookies and proxy credentials through Git commits, backups, or casual file inspection.
- **Plaintext local SQLite / JSON storage**: Faster initial setup, but one accidental commit or leaked data directory compromises every managed creator account at once.

## Consequences

- Runtime data directories and key material must be strictly gitignored from initial repository scaffold.
- Exporting or migrating the local database to another machine requires explicitly transferring the master key out-of-band.
- In third-party desktop client builds (see ADR-0006), the master key is generated automatically on first launch and stored in the OS credential manager (Windows Credential Manager / macOS Keychain) so end users never hand-edit `.env` files.
