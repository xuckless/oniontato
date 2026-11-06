//! Signing in: the challenge signature, device certificates and session
//! tokens (random, handed out once, stored as SHA-256 only).
const std = @import("std");
const pb = @import("pb");
const db = @import("db.zig");
const conn = @import("conn.zig");

const Ed25519 = std.crypto.sign.Ed25519;
const Sha256 = std.crypto.hash.sha2.Sha256;
const Conn = conn.Conn;
const Body = conn.Body;
const fail = conn.fail;

pub const auth_context = "oniontato-auth-v1";
pub const cert_context = "oniontato-device-cert-v1";

/// "oniontato-auth-v1" || 0x00 || origin || 0x00 || nonce
pub fn authInput(buf: []u8, origin: []const u8, nonce: []const u8) []const u8 {
    var w: std.Io.Writer = .fixed(buf);
    w.writeAll(auth_context ++ "\x00") catch unreachable;
    w.writeAll(origin) catch unreachable;
    w.writeByte(0) catch unreachable;
    w.writeAll(nonce) catch unreachable;
    return w.buffered();
}

/// "oniontato-device-cert-v1" || 0x00 || device_id
pub fn certInput(device_id: *const [32]u8) [cert_context.len + 1 + 32]u8 {
    return (cert_context ++ "\x00").* ++ device_id.*;
}

/// Whether `sig` is `public_key`'s Ed25519 signature over `msg`. Wrong
/// lengths are simply false.
pub fn verify(public_key: []const u8, sig: []const u8, msg: []const u8) bool {
    if (public_key.len != Ed25519.PublicKey.encoded_length or sig.len != Ed25519.Signature.encoded_length) return false;
    const pk = Ed25519.PublicKey.fromBytes(public_key[0..32].*) catch return false;
    Ed25519.Signature.fromBytes(sig[0..64].*).verify(msg, pk) catch return false;
    return true;
}

/// The account key's signature over the device id.
pub fn certValid(account_key: []const u8, device_id: []const u8, cert: []const u8) bool {
    if (device_id.len != 32) return false;
    const input = certInput(device_id[0..32]);
    return verify(account_key, cert, &input);
}

/// The device's signature over this socket's Challenge.
pub fn challengeValid(c: *const Conn, device_id: []const u8, sig: []const u8) bool {
    var buf: [512]u8 = undefined;
    if (c.app.cfg.public_origin.len > buf.len - 64) return false;
    return verify(device_id, sig, authInput(&buf, c.app.cfg.public_origin, &c.nonce));
}

pub fn hashToken(token: []const u8) [32]u8 {
    var out: [32]u8 = undefined;
    Sha256.hash(token, &out, .{});
    return out;
}

const b64 = std.base64.url_safe_no_pad;

/// A new random secret as base64url (no padding), in the arena.
pub fn randomCode(c: *Conn, arena: std.mem.Allocator, comptime n: usize) ![]const u8 {
    var raw: [n]u8 = undefined;
    c.io.random(&raw);
    const out = try arena.alloc(u8, b64.Encoder.calcSize(n));
    return b64.Encoder.encode(out, &raw);
}

pub fn account(u: db.User) pb.Account {
    return .{ .user_id = u.id, .username = u.username, .account_key = u.account_key, .is_admin = u.is_admin };
}

/// A new session for the device: the token goes to the client once, its
/// hash to the database. Signs the socket in.
pub fn startSession(c: *Conn, cx: *db.Ctx, user: db.User, device_id: []const u8) !Body {
    const token = try randomCode(c, cx.arena, 32);
    const now = c.app.nowMs(c.io);
    const expires_at = now + @as(i64, c.app.cfg.session_ttl_hours) * std.time.ms_per_hour;
    const hash = hashToken(token);
    _ = try c.app.db.exec(cx, "INSERT INTO sessions (token_hash, device_id, expires_at) VALUES (?, ?, ?)", .{ db.blob(&hash), db.blob(device_id), expires_at });
    try signIn(c, cx, user, device_id, now);
    return .{ .session = .{ .token = token, .expires_at = expires_at, .account = account(user), .device_id = device_id } };
}

/// Marks the socket signed in and registers it under its device.
pub fn signIn(c: *Conn, cx: *db.Ctx, user: db.User, device_id: []const u8, now: i64) !void {
    var me: conn.Me = undefined;
    @memcpy(&me.user_id, user.id[0..16]);
    @memcpy(&me.device_id, device_id[0..32]);
    const was = c.me;
    c.me = me;
    if (was == null) try c.app.registry.add(c.app.gpa, c.io, c);
    try db.touchDevice(c.app.db, cx, device_id, now);
}

pub fn authenticate(c: *Conn, cx: *db.Ctx, m: pb.Authenticate) !Body {
    if (c.me != null) return fail(.ERROR_CODE_CONFLICT, "already signed in");
    if (c.nonce_used) return fail(.ERROR_CODE_BAD_SIGNATURE, "the challenge was already used");
    if (m.device_id.len != 32) return fail(.ERROR_CODE_BAD_REQUEST, "device_id must be 32 bytes");
    // Unknown and revoked devices get the same answer as a bad signature.
    const dev = try db.device(c.app.db, cx, m.device_id) orelse return fail(.ERROR_CODE_UNAUTHENTICATED, "unknown device");
    if (dev.revoked_at != null) return fail(.ERROR_CODE_UNAUTHENTICATED, "unknown device");
    if (!challengeValid(c, m.device_id, m.signature)) return fail(.ERROR_CODE_BAD_SIGNATURE, "bad signature");
    const user = try db.userById(c.app.db, cx, dev.user_id) orelse return fail(.ERROR_CODE_UNAUTHENTICATED, "unknown device");
    if (!certValid(user.account_key, dev.device_id, dev.cert)) return fail(.ERROR_CODE_BAD_SIGNATURE, "device certificate does not verify");
    c.nonce_used = true;
    return startSession(c, cx, user, dev.device_id);
}

pub fn resumeSession(c: *Conn, cx: *db.Ctx, m: pb.ResumeSession) !Body {
    if (c.me != null) return fail(.ERROR_CODE_CONFLICT, "already signed in");
    if (m.token.len == 0 or m.token.len > 128) return fail(.ERROR_CODE_UNAUTHENTICATED, "invalid session");
    const hash = hashToken(m.token);
    const now = c.app.nowMs(c.io);
    const Row = struct { device_id: []const u8, expires_at: i64 };
    const row = try c.app.db.optional(Row, cx,
        \\SELECT s.device_id, s.expires_at FROM sessions s JOIN devices d ON d.device_id = s.device_id
        \\WHERE s.token_hash = ? AND d.revoked_at IS NULL
    , .{db.blob(&hash)}) orelse return fail(.ERROR_CODE_UNAUTHENTICATED, "invalid session");
    if (row.expires_at <= now) {
        _ = try c.app.db.exec(cx, "DELETE FROM sessions WHERE token_hash = ?", .{db.blob(&hash)});
        return fail(.ERROR_CODE_EXPIRED, "session expired");
    }
    const dev = try db.device(c.app.db, cx, row.device_id) orelse return fail(.ERROR_CODE_UNAUTHENTICATED, "invalid session");
    const user = try db.userById(c.app.db, cx, dev.user_id) orelse return fail(.ERROR_CODE_UNAUTHENTICATED, "invalid session");
    try signIn(c, cx, user, dev.device_id, now);
    return .{ .session = .{ .token = m.token, .expires_at = row.expires_at, .account = account(user), .device_id = dev.device_id } };
}
