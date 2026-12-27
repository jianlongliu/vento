# Ventox implementation status

Current as of 2026-12-27. This describes the source tree, not the last
published release: the installed package does not contain these changes
until a new release is built.

## Implemented

- Server certificate pinning for every wired backend: TigerVNC, LibVNC, Rust
  VNC, FreeRDP, IronRDP and SPICE. `TrustNeeded` is checked against
  `~/.local/state/vento/known_hosts` before it reaches the prompt; a match
  answers silently, a first fingerprint is asked once and pinned on Trust, a
  changed fingerprint is asked about as a change.
- TigerVNC's RSA-AES host-key question (`Verify server key`) is pinned in the
  same store: its fingerprint is read from the question text, a matching key
  is silent, and a changed key is asked about as a change.
- The session toolbar sends Ctrl+Alt+Delete with its `Ctrl+Alt+Del` button
  while connected.
- The session toolbar hides itself after a few seconds or with its
  left-edge collapse chevron; while collapsed, a top-centre chevron handle
  expands it and the top-edge hover does not.
- The pin file and the decision rule are shared with the existing Linux
  client (`api::trust`), so one server reached through either client is one
  pin.
- Shift is forwarded from GPUI's modifier state, including a lone tap, so a
  Windows IME can switch Chinese/English over RDP.
- A release and an auto-repeat find their press across a Shift-name change
  (`!` to `1`), and the repeat resends the keysym recorded at the press.
- Held keys are released at the far end when the window loses focus or a
  prompt takes the keyboard.
- Ctrl, Alt and Super remain per-chord synthetic on purpose, so a local
  compositor shortcut does not leak a lone tap to the far end.

## Not implemented / known limitations

- Only `TrustNeeded` and TigerVNC's RSA-AES host-key question are pinnable.
  Anonymous TLS (`Unverified`) and RealVNC's security prompt carry no usable
  fingerprint for the shared store and are asked every time. RealVNC is not
  a GPUI connection type; RustDesk is saved but not wired up.
- Security prompts are blocking and are not auto-dismissed. This is
  deliberate; a changed fingerprint must not disappear on a timer.
- Left and right Shift are the same key to the far end.
- Caps Lock and Num Lock key events are filtered by GPUI and are not
  forwarded; Caps Lock is not synchronized.
- Pins are per address as written; a machine reached by name and by number
  has two pins unless its backend's pinning rule files them together.
- There is no Forget action in the GPUI client; remove the line from
  `known_hosts` to make the next connection ask again.

## Verification

- `cd linux-gpui && cargo test --bin ventox`: 48 tests pass, including the
  pin store round-trip, TigerVNC host-key fingerprint parsing, Ctrl+Alt+Del
  key sequence, card protocol-family watermarks, comment preservation, key
  mapping, Shift-pair lookup and chord-modifier tests.
- No live RDP or VNC server was used for this status. The session wiring is
  compile-checked and covered by the pure tests; the following checks need a
  real server.

### Manual checks

1. **Pin.** Connect to a server that presents a certificate. Accept the first
   prompt with Trust. Disconnect and connect again: no prompt. To simulate a
   changed key, replace the fingerprint in `~/.local/state/vento/known_hosts`
   for that address with `00`, connect again, and expect "Server key changed";
   re-trust or restore the entry.
2. **Shift tap.** Connect to a Windows desktop whose IME switches with Shift.
   Tap Shift once: the IME switches. Hold Shift, type a letter, release Shift:
   the letter is shifted and the following letters are not.
3. **Shift release across a name change.** Press `!` with Shift, release Shift
   before releasing `1`, then type lowercase letters. No letter is shifted.
4. **Focus loss.** Hold Shift, switch to another window and back, then type
   lowercase letters. The far end is not left with Shift down.
5. **VNC host key.** Connect to a TigerVNC RSA-AES server: the first
   `Verify server key` is a Trust prompt that pins the fingerprint in
   `known_hosts`; reconnect without a prompt. Change the pinned fingerprint to
   `00` and reconnect: "Server key changed".
6. **Ctrl+Alt+Del.** Connect over RDP to a Windows server, click
   `Ctrl+Alt+Del` in the toolbar, and expect the remote secure-desktop prompt.
7. **Toolbar.** Click the collapse chevron at the toolbar's left edge: only a
   small top-centre chevron handle remains and moving the pointer into the
   top edge does not reopen the toolbar. Click the handle: the toolbar
   returns; moving the pointer off it hides it after three seconds.
