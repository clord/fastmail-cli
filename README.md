# fastmail-cli

CLI for Fastmail's JMAP API. Read, search, send, and manage emails from your terminal or AI assistant.

## Features

| Feature               | Description                                                            |
| --------------------- | ---------------------------------------------------------------------- |
| **Email**             | List, search, read, send, reply, forward, threads, identity selection, HTML bodies, file attachments |
| **Mailboxes**         | List, create and delete folders; move emails; mark spam / not junk / read |
| **Bulk Actions**      | `move`, `spam`, `notjunk`, `delete`, `flag` take ids or a search filter, with `--dry-run` |
| **Keywords**          | Set and clear JMAP keywords; search by keyword present or absent      |
| **Classifier**        | Local model that learns your folders from mail you already filed      |
| **Push**              | `watch` streams account changes over JMAP push (SSE)                   |
| **Export**            | Save the raw RFC 5322 `.eml`; extract links with tracking stripped     |
| **Calendar**          | List calendars and create events via CalDAV                            |
| **Contacts**          | Search, create, update, delete contacts via CardDAV                    |
| **Attachments**       | Download files, extract text, resize images                            |
| **Text Extraction**   | 56 formats via [kreuzberg](https://github.com/kreuzberg-dev/kreuzberg) |
| **Image Resizing**    | `--max-size` to resize images on download                              |
| **Masked Email**      | Create, list, enable/disable aliases                                   |
| **MCP Server**        | Claude integration via Model Context Protocol                          |
| **Shell Completions** | Bash, Zsh, Fish, PowerShell                                            |
| **JSON Output**       | All commands output JSON for scripting                                 |

## Quick Start

### Installation

#### From GitHub Releases (recommended for mise)

```bash
# Add to mise config
mise use -g github:radiosilence/fastmail-cli
```

#### From Source

```bash
cargo install --git https://github.com/radiosilence/fastmail-cli
```

The `classify` command pulls in an ML runtime ([candle](https://github.com/huggingface/candle))
and adds to compile time. To build without it:

```bash
cargo install --git https://github.com/radiosilence/fastmail-cli --no-default-features
```

#### With Nix

This repository is a flake. The package is built from `Cargo.lock` and takes
PDFium from nixpkgs instead of downloading it during the build:

```bash
nix run github:clord/fastmail-cli -- --help
```

`overlays.default` adds `fastmail-cli` to a nixpkgs of your own, and
`nix flake check` builds the package, runs the tests and starts the binary.

### Authentication

1. Generate an API token at [Fastmail Settings > Privacy & Security > Integrations > API tokens](https://app.fastmail.com/settings/security/tokens)
2. Auth with the CLI — the token is read from stdin so it stays out of shell history, `ps`, and the process environment:

```bash
# interactive — paste the token at the prompt
fastmail-cli auth

# non-interactive — pipe from a password manager, file, or env var
echo "$FASTMAIL_TOKEN" | fastmail-cli auth
```

The positional form `fastmail-cli auth YOUR_TOKEN` still works for backward compatibility, but the stdin form is preferred.

Token is stored in `~/.config/fastmail-cli/config.toml` with `0600` permissions (directory `0700`). The file is written atomically via rename, and the path is refused if it's a symlink.

### Configuration

Credentials can be set via environment variables or config file. Env vars take precedence.

**Environment variables:**

```bash
export FASTMAIL_API_TOKEN="fmu1-..."      # Required for JMAP (email)
export FASTMAIL_USERNAME="you@fastmail.com"  # Required for CardDAV (contacts)
export FASTMAIL_APP_PASSWORD="xxxx..."    # Required for CardDAV (contacts)
```

**Config file** (`~/.config/fastmail-cli/config.toml`):

```toml
[core]
api_token = "fmu1-..."

[contacts]
username = "you@fastmail.com"
app_password = "xxxx..."
```

The `auth` command only sets `[core].api_token`. For contacts, add `[contacts]` section manually or use env vars.

## Usage

All output is JSON for easy scripting with `jq`.

### List Mailboxes

```bash
fastmail-cli list mailboxes
```

### List Emails

```bash
# Default: INBOX, 50 emails
fastmail-cli list emails

# Specific mailbox and limit
fastmail-cli list emails --mailbox Sent --limit 10
```

### Get Email Details

```bash
fastmail-cli get EMAIL_ID
```

### Search

Search uses JMAP filter flags (all filters are ANDed together):

```bash
# Full-text search
fastmail-cli search --text "meeting notes"

# Filter by header fields
fastmail-cli search --from "alice@example.com"
fastmail-cli search --to "bob" --subject "project"

# Filter by mailbox
fastmail-cli search --mailbox Sent --limit 10

# Attachments and size
fastmail-cli search --has-attachment
fastmail-cli search --min-size 1000000  # > 1MB

# Date range (ISO 8601)
fastmail-cli search --after 2024-01-01 --before 2024-12-31

# Status filters
fastmail-cli search --unread
fastmail-cli search --flagged

# Combine filters
fastmail-cli search --from "boss" --has-attachment --after 2024-06-01 --limit 20
```

Available flags: `--text`, `--from`, `--to`, `--cc`, `--bcc`, `--subject`, `--body`, `--mailbox`, `--has-attachment`, `--min-size`, `--max-size`, `--before`, `--after`, `--unread`, `--flagged`

### List Identities

View available sender identities (useful for `--from`):

```bash
fastmail-cli list identities
```

### Send Email

```bash
fastmail-cli send \
  --to "alice@example.com, bob@example.com" \
  --subject "Hello" \
  --body "Message body here"

# With CC/BCC
fastmail-cli send \
  --to "alice@example.com" \
  --cc "bob@example.com" \
  --bcc "secret@example.com" \
  --subject "Hello" \
  --body "Message"

# Send from a specific identity/alias
fastmail-cli send \
  --to "alice@example.com" \
  --from "alias@yourdomain.com" \
  --subject "Hello" \
  --body "Message"

# HTML email body (inline or from file)
fastmail-cli send \
  --to "alice@example.com" \
  --subject "Newsletter" \
  --body "Plain text fallback" \
  --html-body "<h1>Hello</h1><p>Rich content here</p>"

fastmail-cli send \
  --to "alice@example.com" \
  --subject "Report" \
  --body "See attached" \
  --html-file ./email.html

# File attachments (repeatable)
fastmail-cli send \
  --to "alice@example.com" \
  --subject "Documents" \
  --body "Please review" \
  -a report.pdf -a data.xlsx
```

### Move Email

```bash
fastmail-cli move EMAIL_ID --to-mailbox Archive
fastmail-cli move EMAIL_ID --to-mailbox "Work/Receipts"   # Parent/Child path
fastmail-cli move EMAIL_ID --to-id MAILBOX_ID
```

### Bulk Actions

`move`, `spam`, `notjunk`, `delete` and `flag` take either email ids or the same
filter flags as `search`. Preview a filter with `--dry-run` before running it. A
filter resolves at most `--limit` emails (default 50), so set it above the
dry-run count.

```bash
# Preview, then move
fastmail-cli move --from-domain example.com --before 2025-01-01 --to-mailbox Archive --dry-run
fastmail-cli move --from-domain example.com --before 2025-01-01 --to-mailbox Archive --limit 500

# Trash, or destroy for good
fastmail-cli delete --mailbox Newsletters --before 2024-01-01 -y
fastmail-cli delete EMAIL_ID --hard -y
```

`--from-domain` matches the sender's domain exactly; `--from` is a substring
match and would also catch subdomains.

### Keywords

```bash
# Set or clear keywords, by id or by filter
fastmail-cli flag EMAIL_ID --keyword '$processed'
fastmail-cli flag --mailbox Inbox --from-domain example.com --keyword '$processed'
fastmail-cli flag EMAIL_ID --keyword '$processed' --remove

# Select by keyword present or absent
fastmail-cli search --mailbox Inbox --not-keyword '$processed'
```

A keyword that marks "done" plus `--not-keyword` makes a script safe to re-run.

### Mark as Spam

```bash
# Requires confirmation
fastmail-cli spam EMAIL_ID

# Skip confirmation
fastmail-cli spam EMAIL_ID -y
```

### Mark as Not Junk

The inverse of `spam`: clears `$junk`, sets `$notjunk`, and moves the message to
the Inbox (or `--to-mailbox` / `--to-id`).

```bash
fastmail-cli notjunk EMAIL_ID

# With no ids and no filter, empty a drop-box mailbox (default: NotJunk)
fastmail-cli notjunk
fastmail-cli notjunk --dropbox "Not Spam" --dry-run
```

The drop-box form suits a phone or webmail: drag a false positive out of Junk
into `NotJunk`, and a scheduled `fastmail-cli notjunk` does the rest.

### Classify

`classify` files mail with a model trained on your own account. The mailbox a
message sits in is its label, so there is nothing to annotate: file mail as you
always have, then train.

```bash
# Learn from filed mail. Globs match mailbox paths; * crosses "/".
fastmail-cli classify train \
  --labels-from 'Work/*' 'Home/*' Newsletters \
  --exclude '*/ToReview'

# What would it do with this message? (read-only)
fastmail-cli classify predict EMAIL_ID

# File what it is sure of; leave the rest where it is
fastmail-cli classify predict --mailbox Inbox --not-keyword '$classified' \
  --apply --min-confidence 0.9 --mark '$classified' --dry-run
```

**Training** holds out the newest fifth of each mailbox, trains on the rest, and
reports how the model did on the held-out mail: accuracy per mailbox, the pairs
of mailboxes it confuses most, and a table showing, for each `--min-confidence`,
how much mail would be filed and how much of that would be wrong. Pick your
threshold from that table. It then retrains on everything and writes the model
to `~/.config/fastmail-cli/classify.json` (or `--model`).

**Prediction** is read-only unless you pass `--apply`. With `--apply`, a message
moves only when the top prediction reaches `--min-confidence`; everything else
stays put and is reported as `left-unclear`. `--mark` sets a keyword on every
message processed and `--mark-unclear` on those left behind. `--jsonl` prints one
result per line, each with an `action` of `moved`, `left-unclear`,
`already-there`, `would-move`, `would-leave`, or `none`.

Inbox, Drafts, Sent, Trash and Junk are never labels and never destinations.

**To correct it**, move the message to the right mailbox in any mail client and
run `classify train` again. Retraining takes seconds, because embeddings are
cached.

How it works: a small embedding model
([bge-small-en-v1.5](https://huggingface.co/BAAI/bge-small-en-v1.5), about 130 MB,
downloaded on first use) turns the sender, subject and preview into a vector.
Hashed sender and recipient addresses are appended, and a softmax-regression head
is trained on top. A temperature fitted on the held-out mail scales the
confidences so a threshold means what it says. Everything runs on CPU: about
20 messages a second to embed, and no mail leaves your machine.

Files, none of which belong in a repository:

| File | Holds |
| --- | --- |
| `~/.config/fastmail-cli/classify.json` | Trained weights, mailbox names and ids |
| `<cache>/fastmail-cli/models/` | The downloaded embedding model |
| `<cache>/fastmail-cli/embeddings-*.jsonl` | Cached vectors by email id. Embeddings can be partly inverted back into text, so treat this file like the mail itself. |

`FASTMAIL_CLI_CACHE` overrides the cache directory.

### Watch for Changes

```bash
# One JSON object per account change, over JMAP push (SSE). Reconnects itself.
fastmail-cli watch --types Email

# React to new mail from a shell loop
fastmail-cli watch --types Email | while read -r _; do
  fastmail-cli classify predict --mailbox Inbox --not-keyword '$classified' \
    --apply --mark '$classified' --jsonl
done
```

### Read, Export and Inspect

```bash
fastmail-cli get EMAIL_ID --format text     # clean plain-text body, HTML stripped
fastmail-cli get EMAIL_ID --format html     # raw HTML body
fastmail-cli links EMAIL_ID                 # anchor text + URL, tracking redirects stripped
fastmail-cli replied EMAIL_ID               # is the thread's latest message mine?
fastmail-cli export EMAIL_ID -o archive/    # raw RFC 5322 .eml, auto-named
```

`search` also takes `--fields id,subject,from` to trim output, `--jsonl` for one
object per line, `--offset` for paging, and `--since STATE` to return only what
changed since an earlier search's `state` token.

### Manage Mailboxes

```bash
fastmail-cli mailbox list
fastmail-cli mailbox create Receipts --parent PARENT_MAILBOX_ID
fastmail-cli mailbox delete MAILBOX_ID
```

### Calendar

Uses CalDAV, so it needs the same app password as Contacts.

```bash
fastmail-cli calendar list
fastmail-cli event create --calendar Family --title "Dentist" \
  --start 2026-03-04T14:30 --duration 45m --location "Main St"
```

### Mark as Read/Unread

```bash
# Mark as read
fastmail-cli mark-read EMAIL_ID

# Mark as unread
fastmail-cli mark-read EMAIL_ID --unread
```

### Download Attachments

```bash
# Download to current directory
fastmail-cli download EMAIL_ID

# Download to specific directory
fastmail-cli download EMAIL_ID --output ~/Downloads

# Extract text content as JSON (PDF, DOCX, DOC, TXT)
fastmail-cli download EMAIL_ID --format json

# Resize images to max 500KB
fastmail-cli download EMAIL_ID --max-size 500K
```

Text extraction uses [kreuzberg](https://github.com/kreuzberg-dev/kreuzberg) and supports 56 formats:

- **Documents**: PDF, DOC, DOCX, ODT, RTF
- **Spreadsheets**: XLS, XLSX, ODS, CSV, TSV
- **Presentations**: PPT, PPTX
- **eBooks**: EPUB, FB2
- **Markup**: HTML, XML, Markdown, RST, Org
- **Data**: JSON, YAML, TOML
- **Email**: EML, MSG
- **Archives**: ZIP, TAR, GZ, 7z
- **Academic**: BibTeX, LaTeX, Typst, Jupyter notebooks

### Reply to Email

```bash
# Reply to sender only
fastmail-cli reply EMAIL_ID --body "Thanks for your message"

# Reply all
fastmail-cli reply EMAIL_ID --body "Thanks everyone" --all

# Reply with additional CC/BCC
fastmail-cli reply EMAIL_ID --body "Response" --cc "boss@example.com"

# Markdown body: rendered to HTML, with the Markdown kept as the plain-text part
fastmail-cli reply EMAIL_ID --markdown --body "**Thanks** — see below."

# Reply from a specific identity
fastmail-cli reply EMAIL_ID --body "Thanks" --from "alias@yourdomain.com"
```

### Forward Email

```bash
fastmail-cli forward EMAIL_ID \
  --to "colleague@example.com" \
  --body "FYI - see below"

# Forward from a specific identity
fastmail-cli forward EMAIL_ID \
  --to "colleague@example.com" \
  --from "alias@yourdomain.com" \
  --body "FYI"
```

### Shell Completions

```bash
# Bash
fastmail-cli completions bash >> ~/.bashrc

# Zsh
fastmail-cli completions zsh >> ~/.zshrc

# Fish
fastmail-cli completions fish > ~/.config/fish/completions/fastmail-cli.fish
```

### Contacts

CRUD operations for Fastmail contacts via CardDAV. Requires an app password (API tokens don't work for CardDAV).

```bash
# Set credentials
export FASTMAIL_USERNAME="you@fastmail.com"
export FASTMAIL_APP_PASSWORD="your-app-password"

# List all contacts
fastmail-cli contacts list

# Search by name, email, or organization
fastmail-cli contacts search "alice"

# Create a new contact
fastmail-cli contacts create --name "Jane Doe" --email "jane@example.com" --organization "Acme Corp"

# Update an existing contact (only provided fields are changed)
fastmail-cli contacts update CONTACT_ID --organization "New Corp" --title "CEO"

# Delete a contact (requires -y confirmation)
fastmail-cli contacts delete CONTACT_ID -y
```

Generate an app password at [Fastmail Settings > Privacy & Security > Integrations > App passwords](https://app.fastmail.com/settings/security/devicekeys).

### Masked Email

Create disposable email addresses for signups. Requires Fastmail's masked email feature.

```bash
# List all masked emails
fastmail-cli masked list

# Create a new masked email
fastmail-cli masked create --domain "https://example.com" --description "Example Site"

# Create with custom prefix
fastmail-cli masked create --prefix "shopping" --description "Shopping sites"

# Enable/disable a masked email
fastmail-cli masked enable MASKED_EMAIL_ID
fastmail-cli masked disable MASKED_EMAIL_ID

# Delete (requires confirmation)
fastmail-cli masked delete MASKED_EMAIL_ID -y
```

## Output Format

All commands output JSON with this structure:

```json
{
  "success": true,
  "data": { ... },
  "message": "optional status message",
  "error": "error message if success=false"
}
```

### Parsing with jq

```bash
# Get unread count for INBOX
fastmail-cli list mailboxes | jq '.data[] | select(.role == "inbox") | .unreadEmails'

# List email subjects
fastmail-cli list emails | jq '.data.emails[].subject'

# Get email body
fastmail-cli get EMAIL_ID | jq -r '.data.bodyValues | to_entries[0].value.value'
```

## Claude Code Skills

If you're using [Claude Code](https://claude.ai/claude-code), this repo ships skills that teach agents how to use the CLI — no need to explain flags or workflows manually.

Copy the skills into your project's `.claude/skills/` directory (or anywhere Claude Code loads skills from), then invoke them:

```
/fastmail              # full command reference + common patterns
/fastmail/search       # search filters, date ranges, workflows
/fastmail/compose      # send, reply, forward, drafts, identities
/fastmail/conversations # list, get, thread, mark-read, triage
/fastmail/attachments  # download, raw vs json, text extraction
/fastmail/masked       # masked email CRUD
/fastmail/contacts     # CardDAV setup, list/search
```

Skills are in `.claude/skills/` in this repo. Each one includes concrete examples and agent-oriented workflow patterns.

## MCP Server (Claude Integration)

Run as an MCP server for use with Claude Desktop or other MCP clients:

```bash
fastmail-cli mcp
```

Configure in Claude Desktop's `claude_desktop_config.json`:

```json
{
  "mcpServers": {
    "fastmail": {
      "command": "mise",
      "args": ["x", "--", "fastmail-cli", "mcp"],
      "env": {
        "FASTMAIL_API_TOKEN": "your-token-here",
        "FASTMAIL_USERNAME": "you@fastmail.com",
        "FASTMAIL_APP_PASSWORD": "your-app-password"
      }
    }
  }
}
```

Username and app password are optional - only needed for contact search (CardDAV requires app password, API tokens don't work).

The MCP server exposes **2 tools** via a GraphQL interface:

- **`schema_sdl`** — returns the full GraphQL schema (SDL) so the LLM can discover all available operations
- **`graphql`** — executes any GraphQL query or mutation against the Fastmail API

This replaces the previous 18 individual tools with a composable interface. The LLM fetches the schema once, then constructs exactly the queries it needs — fetching multiple resources in a single round-trip, requesting only the fields it wants, and using typed arguments for filtering and pagination.

### Nested resolution

Queries support deep nesting so the LLM can get everything it needs in one hit:

```graphql
# Email with full attachment content in a single query
{
  email(id: "abc123") {
    subject
    from { name email }
    textBody
    attachments {
      name
      contentType
      size
      content { textContent base64Content }
    }
  }
}

# Entire thread with all emails and their attachments
{
  thread(emailId: "abc123") {
    total
    emails {
      subject
      from { email }
      textBody
      attachments { name size }
    }
  }
}
```

Attachment `content` is lazily resolved — only fetched when the field is included in the query. Omit it for fast metadata-only listings.

All operations are available as GraphQL queries and mutations: mailboxes, emails, search, threads, identities (with signatures), attachments (with text extraction and image resizing), contacts, masked email management, and send/reply/forward with the preview/confirm safety pattern.

Token can be set via `FASTMAIL_API_TOKEN` env var or config file.

## Debug Logging

Enable debug output with `RUST_LOG`:

```bash
RUST_LOG=debug fastmail-cli list mailboxes
```

## JMAP API

This CLI uses Fastmail's JMAP implementation. Capabilities are filtered dynamically based on your API token's permissions — read-only tokens work fine for listing/reading, while send and masked email operations require appropriate capabilities.

For more on JMAP: [jmap.io](https://jmap.io/)

## License

MIT
