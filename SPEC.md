# Ventox session behavior specification

This file states the intended behavior of the parts of Ventox that are easy
to get wrong: server identity pinning and keyboard input. `STATUS.md` records
how much of it is implemented.

## Server identity

- A backend's certificate fingerprint is checked against pins filed for the
  connection address before authentication continues.
- Pins live in `$XDG_STATE_HOME/vento/known_hosts` (default
  `~/.local/state/vento/known_hosts`), in the same `<address> <fingerprint>`
  format as the existing Linux client. The file is shared by every wired
  backend: TigerVNC, LibVNC, Rust VNC, FreeRDP, IronRDP and SPICE.
- The pin key is the address as written, folded for case. A backend whose
  `About.pinning` names a network files the pin under `address@network`;
  RustDesk would use that rule when it is wired up.
- The first fingerprint seen for an address is a question. Trusting it pins
  the fingerprint.
- A later connection to the same address proceeds without a prompt while the
  fingerprint matches.
- A fingerprint that differs from the pin is always a question, worded as a
  change. Trusting it replaces the pin; it is never bypassed automatically.
- A fingerprint already pinned for another address is shown with the address
  it matches, and is still confirmed.
- A question that carries no usable certificate fingerprint cannot be pinned
  and is asked on every connection. This covers anonymous TLS, TigerVNC's
  RSA-AES host-key question, and RealVNC's security prompt.
- The decision rule is `api::trust`. A backend reports a fingerprint and
  applies the answer; it keeps no second pin store.
- Security prompts are blocking. They are not auto-dismissed or auto-accepted;
  a prompt that disappears without an answer would either hide a changed key
  or trust one silently.

## Keyboard input

- GPUI's Linux backends do not deliver key events for modifier keys; they
  report the modifier state. Shift is sent from that state: down when Shift
  becomes held and up when it is released, including a tap with no other key.
  This is what lets a Windows IME switch Chinese/English with Shift.
- Ctrl, Alt and Super are replayed around each key they modify instead of
  being held from their own presses. A local compositor chord (for example a
  Super shortcut) therefore cannot leak a lone Super or Alt tap to the far
  end. A modifier pressed alone does not reach the far end, except Shift.
- A key is identified by its logical name. A release finds its press even when
  Shift changed the character in between (`!` pressed, Shift released, `1`
  released), using the US-layout pair of the key.
- An auto-repeat uses the keysym recorded at the press, not one recomputed
  from the current modifier state. Its modifiers are already down at the far
  end and are not re-recorded.
- The far end's held keys are tracked. A release for a key that is not held is
  not sent.
- When the window loses focus, or a prompt takes the keyboard, every held key
  is released at the far end.
- When GPUI reports the modifier state at window activation, it becomes the
  new baseline; a modifier still held is not pressed again after a release-all.

## Limitations

- GPUI reports modifiers as booleans, so left and right Shift are the same
  key to the far end.
- GPUI filters Caps Lock and Num Lock key events and reports only the Caps
  Lock locked state. Neither lock key is forwarded, and Caps Lock is not
  synchronized with the far end.
- Pins are per address as written. One machine reached by name and by number
  has two pins unless the backend's pinning rule says otherwise.
