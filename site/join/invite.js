// Reads the code of an invite link: base64url of the `InviteLink` protobuf (crates/protocol, account.proto). It is
// whatever somebody put in a link, so everything is checked and anything odd reads as no invite at all.
'use strict';

const LONGEST = 4096;
// InviteLink's fields that are read here: number to name and how often.
const FIELDS = { 1: ['addresses', 'many'], 2: ['org', 'one'], 3: ['code', 'one'], 4: ['serverKey', 'one'] };
const ORG = /^[a-z0-9-]{2,32}$/;
const ADDRESS = /^https?:\/\/[A-Za-z0-9.\-:[\]]{1,255}$/;

function fields(bytes) {
  let at = 0;
  const number = () => {
    let value = 0;
    for (let shift = 1; at < bytes.length && shift < 2 ** 35; shift *= 128) {
      const byte = bytes[at++];
      value += (byte % 128) * shift;
      if (byte < 128) return value;
    }
    throw new Error('cut');
  };
  const read = { addresses: [] };
  while (at < bytes.length) {
    const key = number();
    // Every field of an InviteLink is a string or a message: a length and that many bytes.
    if (key % 8 !== 2) throw new Error('kind');
    const length = number();
    if (length > bytes.length - at) throw new Error('cut');
    const value = bytes.subarray(at, (at += length));
    const known = FIELDS[Math.floor(key / 8)];
    if (known?.[1] === 'many') read[known[0]].push(value);
    else if (known) read[known[0]] = value;
  }
  return read;
}

/** The invite in `hash` (with or without its `#`): { code, org, addresses }, or null. */
function readInvite(hash) {
  const code = hash.replace(/^#/, '');
  if (code.length > LONGEST || !/^[A-Za-z0-9_-]+$/.test(code)) return null;
  try {
    const bytes = Uint8Array.from(atob(code.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0));
    const read = fields(bytes);
    const text = new TextDecoder('utf-8', { fatal: true });
    const org = text.decode(read.org);
    const addresses = read.addresses.map((value) => text.decode(value));
    const whole = read.code?.length && read.serverKey?.length === 32 && ORG.test(org)
      && addresses.every((address) => ADDRESS.test(address));
    return whole ? { code, org, addresses } : null;
  } catch {
    return null;
  }
}

if (typeof module !== 'undefined') module.exports = { readInvite };
