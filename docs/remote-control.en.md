# Remote Control

[简体中文](remote-control.zh.md)

Remote Control lets you use a running miao window from another device. The
window executes tasks locally; your own Hub relays encrypted traffic between
that window and the Web or iOS client.

The current iOS client uses same-account access: sign the computer and the phone
into the same GitHub account on the Hub, and the phone discovers the computer
through mhub without a relay URL, QR code, pairing code or a separate first-device
approval. The computer still decides which Sessions it publishes, and every
request is checked against that local gate. A pairing invitation remains
available for older clients and for independently approved devices.

## Before you connect

- Use a current miao build with the in-process engine. The computer must run the
  Remote Control host for the window whose Sessions you want to use.
- Sign in to an account Hub over HTTPS. The hosted default is
  `https://hub.mtty.dev`; a build or an advanced setting can select another Hub.
- Use the native iOS client (iOS 17 or newer) or the Web client served from the
  Hub's origin. The Hub is separate from mtty.dev and is not a hosted service
  provided by this site.
- Keep the computer online. The computer makes an outbound connection to the
  Hub; Remote Control does not require exposing the local API or mapping an
  inbound port.

The repository contains [Hub setup and container instructions](../packages/engine-ts/remote-control/README.md),
a [Compose deployment](../packages/engine-ts/remote-control/deploy/README.md),
and the native [iOS client](../apps/ios/README.md).

## iOS: same-account access

1. On the computer, open **Remote Control** from mtty's top-right control and
   sign in with GitHub, then publish the Sessions or projects you intend to
   share. A headless host started with `miao serve --remote-host <control.json>`
   or `miao --remote-host <control.json>` uses its registration file instead.
2. On the iPhone or iPad, open the sidebar and turn on **Remote Control**. Sign
   in with the same GitHub account used by mtty. The app uses mhub, so the
   relay address stays empty and there is no QR scan.
3. Online computers appear automatically in the sidebar. Open a computer to see
   its published Sessions, grouped as still open or closed, then open a Session
   to read and operate it. A Session created from the phone appears on the
   computer as well.

This mode is authorized by the Hub account. The host checks that the account
attested by the Hub's connected envelope matches its own bound account, and the
client must prove possession of its device key; a client cannot join merely by
claiming an account. The grant exists only inside the encrypted channel, lasts
30 days and is renewed by reconnecting. Each request still passes the
computer's publication gate: turning sharing off makes the Session unavailable
immediately.

The account-mode grant covers reading, prompting, replying to permissions and
questions, interrupting, creating and renaming Sessions, and selecting the
model or agent. Provider configuration is a separate permission chosen on the
computer; permanent deletion is also a separate permission.

Advanced options in the account sheet still accept another HTTPS Hub origin and
email/password sign-in. Same-account device enrollment, which lets one trusted
phone approve another, is described in the [iOS client README](../apps/ios/README.md#account-device-registration).

## Pairing invitation (legacy and independent approval)

Use this path when a host or client does not use same-account access, or when
the owner wants an explicit per-device grant:

1. In the computer's Remote Control dialog, create an invitation with the
   project or Session scope, allowed operations and expiration you intend to
   share.
2. Open the invitation in the remote client. Camera scanning and explicit link
   entry both start the pairing flow.
3. Compare the candidate device key and scope in the local window and approve
   it there. A transport connection is not automatic device trust.
4. Use the remote client's Session list and controls within that grant.

The dialog also lists pending pairings and approved devices. Reject an unwanted
pairing or revoke a device there. Revocation invalidates its grant and closes
its active channels. Turning off Remote Control closes that window's connection
while local work continues.

## The pending inbox on the phone

The sidebar's **Pending** section lists every Session waiting on you, each row
showing the Session title and the exact approval command or question. Tapping a
row jumps straight into that Session instead of opening them one by one. The
list comes from a single aggregate query and contains only Sessions inside the
current grant; a Session with nothing waiting never appears, and one whose
sharing is switched off disappears immediately.

It refreshes every ten seconds in the foreground and once when the sidebar
opens. Approvals and questions are still answered inside the Session; the inbox
only puts "what needs me" in front of you.

## Configure providers and models from the phone

A phone can enter a provider's API key, disconnect a stored credential, and
choose the default model new Sessions on that computer use.

1. On the computer, grant **allow provider and model configuration** during
   device authorization. The default is to leave it out, and the phone then
   shows no entry point for it.
2. On iOS, open **Providers and models** from the sidebar: connected providers
   can be disconnected, connectable ones accept an API key, and the default
   model is chosen under **New Sessions**.
3. Providers configured through environment variables, and OAuth providers that
   need a browser, stay a local action; the phone labels them as connectable
   only on the computer.

The key travels only over the encrypted channel and is stored by your computer.
The phone never displays a stored key and never writes it to local cache or the
operation ledger; the result is confirmed by re-reading the provider list.
Disconnecting removes only the stored credential and leaves other settings
alone.

## Sessions on the phone

The sidebar puts the phone's local agent and every remote computer in one
surface. The search field sends its term to the computer, so it searches the
whole catalogue instead of the page the phone happens to hold.

Each computer lists Sessions that are still open separately from closed ones.
Long-press a Session to **pin**, **unpin** or **permanently delete** it. Pinned
Sessions sort first. Permanent deletion removes the record from the computer and
cannot be undone, so it appears only when the owner granted **allow permanent
deletion of Sessions** on the computer, and the phone asks once more before
deleting. A Session whose turn is still running is never deleted; the phone asks
you to stop it first.

The menu also offers **archive** and **unarchive**. Archiving is temporary
storage: the Session is hidden from the list by default and the sidebar's
**show archived** toggle reveals it again. Archiving leaves the record intact,
so it needs no deletion authority. The sidebar has a new-Session action and
shows the computer's title header and current connection state.

## Chat, commands and attachments

### Reading and copying

Assistant replies stream into chat bubbles and render Markdown. Long-press a
message for the native selection sheet, or use **Copy last reply** in the
Session actions. The Session actions sheet also offers transcript export,
search, file changes, rename and Session sharing when the grant allows them.

### Slash commands

Typing `/` in the composer opens an alphabetical suggestion bar; the slash
button opens the same list. Suggestions combine the built-in commands with the
commands the host advertises. Tap one to insert `/name ` into the draft; nothing
runs until the message is sent.

### Models and agents

When the grant includes Session selection, the composer can open **Agent /
model**. The sheet lists the host's model and agent choices and explains the
**build** and **plan** modes, so a phone can switch the next turn without
returning to the computer. While a turn is running, the composer can queue the
input instead of steering the current turn.

### Photos, videos and files

The composer's `+` menu accepts photos and videos from the picker or arbitrary
files from the document picker:

- The photo picker accepts up to four items at a time and both images and
  videos; a message can carry up to eight attachments.
- A single attachment may be up to 2 GB. Images are downscaled to JPEG before
  upload; videos keep a thumbnail for the attachment strip.
- Large uploads use a direct LAN transfer when the phone can reach the
  computer's advertised upload endpoint, and otherwise travel through the
  encrypted WebSocket in bounded chunks. Uploads keep running briefly when the
  app enters the background, and progress is shown in the chat.
- Remove an attachment from its chip before sending; temporary picked files are
  deleted then.

### Voice input

Speech recognition needs microphone and speech permission plus an available
on-device recognizer. The microphone opens a recording panel with a live level
waveform, elapsed time and partial text. Cancel restores the draft captured at
the start, finish keeps it, and a pause or the maximum take length ends the take.
The recognizer language follows the system language unless chosen from the
microphone's long-press menu or the globe control, and that choice is
remembered. Recognition edits the draft only; the user confirms sending. System
keyboard dictation remains available when on-device recognition is unavailable.

## What happens when a window closes

Each normal miao invocation owns its execution and remote connection. Closing
that window ends both; background tasks and queued inputs do not keep it alive.
Independent windows share durable history but retain separate execution
ownership and connections. A remote reconnect keeps its selected window target;
it does not silently move to a different window on the same machine.

Reopening history is not automatic execution recovery. Continue interrupted
work explicitly. See [Runtime lifecycle](runtime.md) for ownership, updates and
the private `runtime access` integration bridge.

## Explicit server access

`miao serve` is a separate foreground HTTP API server. `miao attach <url>` and
`miao run --attach <url>` connect to the server you select; these are distinct
from Hub/device pairing. Its listening interface and authentication are
configured separately. See [Security](../SECURITY.md).

## Migrating from the old IM bridge

The old WeChat/QQ bridges, `miao remote` CLI and `remote.*` configuration are
removed. `/remote` remains a compatibility alias for the new Remote Control
dialog, not the old IM bridge. Use Remote Control with your Hub and a paired or
same-account client. This is device-based remote access, not an IM bot
migration; old chat commands and bot accounts do not carry over.

## Troubleshooting

- **No computer appears:** confirm the phone and computer use the same GitHub
  account and Hub, the computer is online, and its Remote Control host is
  running.
- **Computer online but no Sessions:** the computer has not published them.
  Publish the Session or project on the computer; a Hub login alone does not
  expose every Session.
- **Host offline:** keep the selected miao window or serve process open and
  explicitly enable its Remote Control connection; verify that the Hub is
  reachable over HTTPS.
- **Connected but no access:** check the local publication gate, the grant
  scope and expiration. For a pairing invitation, also check local device
  approval. Hub login, same-account scope and device grants are separate
  conditions in the legacy path.
- **Session owned by another window:** use the connection for that owner, or
  close it before explicitly continuing the Session elsewhere.
- **Upload does not finish:** keep the app in the foreground until the progress
  row completes; a background upload has only a short grace period. Large files
  need the advertised LAN endpoint or a working encrypted channel.
- **Connection lost during a write:** inspect the Session before retrying.
  Reconnection does not automatically repeat business requests or tool effects.

Availability follows the installed build. Source-only UI changes may not yet be
in the latest release; check the release notes before using preview features.

## Serving from `miao serve`

A resident engine and a TUI window can both host Remote Control.
`miao serve --remote-host <control.json>` passes this serve process's URL, token and a
fresh runtime identity to a sibling `miao-remote` through the environment and stops it
when serve exits. `miao --remote-host <control.json>` opens a loopback HTTP endpoint on
the window's own engine and starts the same sidecar against it. Both bind loopback only,
stop the host with the process that published it, and use independent runtime identities.

The TUI window must run the in-process engine (the default; do not set
`MIAO_TUI_EMBEDDED=0` or name `MIAO_ENGINE_BIN`). Otherwise the window says Remote
Control needs the in-process engine instead of pretending the host started.

Inside an mtty pane the window also reports the Runtime's `runtimeID` and `storage` as
its `runtime_context`; it clears that context when the window or host stops, so the pane
never attests a registration that no longer has a process behind it.

1. Register the host once:

   ```sh
   MIAO_REMOTE_CONTROL_CONFIG=~/.config/miao/remote-control/control.json \
   MIAO_HUB_URL=https://hub.example MIAO_HUB_EMAIL=you@example.com \
   MIAO_HUB_PASSWORD=… miao-remote register
   ```

   It registers the stable identity in `devices.json` with the Hub and writes
   `hubURL`/`hostToken` (mode 0600) to the configuration; the password stays in memory. A
   source checkout uses `bun run remote:register`.

2. The release archive puts `miao-remote` beside the `miao` executable. A source checkout
   builds it with `bun run build:remote` and places `dist/miao-remote` there. You can also
   point `MIAO_REMOTE_HOST_BIN` at it, or set
   `MIAO_REMOTE_HOST_SCRIPT=packages/engine-ts/remote-control/script/host.ts` and let the
   host run under `bun run`.
3. Write `control.json`:

   ```json
   { "hubURL": "https://hub.example", "hostToken": "…", "grantFile": "devices.json", "sessionIDs": ["ses_…"] }
   ```

   `grantFile` resolves beside the configuration. `sessionIDs` is the publication gate:
   only those Sessions appear in the device list, and every other Session method is
   refused. `accountID` binds the host to the same-account flow, and `publishAll` exposes
   every current Session. `allowLoopbackHTTP` is optional and exists for isolated tests.

4. Run `miao serve --remote-host ~/.config/miao/remote-control/control.json`; or run
   `miao --remote-host ~/.config/miao/remote-control/control.json` inside a TUI window to
   publish that window's engine to approved devices.
