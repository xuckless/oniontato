//! RegisterRequest: a new account and its first device, with an invite.
const std = @import("std");
const pb = @import("pb");
const db = @import("../db.zig");
const conn = @import("../conn.zig");
const auth = @import("../auth.zig");
const invites = @import("invites.zig");

const Body = conn.Body;
const fail = conn.fail;

/// ^[a-z0-9_.]{3,32}$ after lowercasing; the lowercase form in `out`.
pub fn normalizeUsername(out: *[32]u8, raw: []const u8) ?[]const u8 {
    if (raw.len < 3 or raw.len > 32) return null;
    const name = std.ascii.lowerString(out[0..raw.len], raw);
    for (name) |ch| switch (ch) {
        'a'...'z', '0'...'9', '_', '.' => {},
        else => return null,
    };
    return name;
}

pub fn register(c: *conn.Conn, cx: *db.Ctx, m: pb.RegisterRequest) !Body {
    const app = c.app;
    if (c.me != null) return fail(.ERROR_CODE_CONFLICT, "already signed in");
    if (c.nonce_used) return fail(.ERROR_CODE_BAD_SIGNATURE, "the challenge was already used");

    var name_buf: [32]u8 = undefined;
    const username = normalizeUsername(&name_buf, m.username) orelse
        return fail(.ERROR_CODE_USERNAME_INVALID, "usernames are 3 to 32 of a-z, 0-9, _ and .");
    if (!conn.validName(m.display_name)) return fail(.ERROR_CODE_BAD_REQUEST, "display_name must be 1 to 64 characters");
    if (!conn.validName(m.device_name)) return fail(.ERROR_CODE_BAD_REQUEST, "device_name must be 1 to 64 characters");
    if (m.account_key.len != 32) return fail(.ERROR_CODE_BAD_REQUEST, "account_key must be 32 bytes");
    const dev = m.device orelse return fail(.ERROR_CODE_BAD_REQUEST, "device is required");
    if (dev.device_id.len != 32 or dev.cert.len != 64) return fail(.ERROR_CODE_BAD_REQUEST, "device_id must be 32 bytes and cert 64");
    if (!auth.certValid(m.account_key, dev.device_id, dev.cert)) return fail(.ERROR_CODE_BAD_SIGNATURE, "device certificate does not verify");
    if (!auth.challengeValid(c, dev.device_id, m.signature)) return fail(.ERROR_CODE_BAD_SIGNATURE, "bad signature");

    // Counted here, where an attempt reaches the invites: what guessing codes costs.
    if (!conn.allow(c, "register", c.ip(), app.limits.register)) return fail(.ERROR_CODE_RATE_LIMITED, "too many attempts; try again later");

    const now = app.nowMs(c.io);
    const code_hash = invites.hashCode(m.invite_code);
    var user_id: [16]u8 = undefined;
    c.io.random(&user_id);

    {
        var tx = try app.db.begin(cx, .{});
        defer tx.deinit(); // rolls back unless committed
        const Inv = struct { id: []const u8, bootstrap: bool };
        const inv = try tx.optional(Inv, cx,
            \\SELECT id, created_by IS NULL AS bootstrap FROM invites
            \\WHERE code_hash = ? AND used_at IS NULL AND revoked_at IS NULL AND expires_at > ?
        , .{ db.blob(&code_hash), now }) orelse return fail(.ERROR_CODE_INVITE_INVALID, "the invite is unknown, used, revoked or expired");
        if (try tx.optional(i64, cx, "SELECT 1 FROM users WHERE username = ?", .{username}) != null)
            return fail(.ERROR_CODE_USERNAME_TAKEN, "that username is taken");
        if (try tx.optional(i64, cx, "SELECT 1 FROM users WHERE account_key = ?", .{db.blob(m.account_key)}) != null)
            return fail(.ERROR_CODE_CONFLICT, "that account key is already registered");
        if (try tx.optional(i64, cx, "SELECT 1 FROM devices WHERE device_id = ?", .{db.blob(dev.device_id)}) != null)
            return fail(.ERROR_CODE_CONFLICT, "that device is already registered");

        _ = try tx.exec(cx,
            \\INSERT INTO users (id, username, account_key, display_name, is_admin, created_at, updated_at)
            \\VALUES (?, ?, ?, ?, ?, ?, ?)
        , .{ db.blob(&user_id), username, db.blob(m.account_key), m.display_name, inv.bootstrap, now, now });
        _ = try tx.exec(cx,
            \\INSERT INTO devices (device_id, user_id, cert, name, platform, created_at, last_seen_at)
            \\VALUES (?, ?, ?, ?, ?, ?, ?)
        , .{ db.blob(dev.device_id), db.blob(&user_id), db.blob(dev.cert), m.device_name, @as(i64, @intFromEnum(m.platform)), now, now });
        // The WHERE repeats the checks, so two redeemers cannot both win.
        const n = try tx.exec(cx, "UPDATE invites SET used_by = ?, used_at = ? WHERE id = ? AND used_at IS NULL AND revoked_at IS NULL", .{ db.blob(&user_id), now, db.blob(inv.id) });
        if (n != 1) return fail(.ERROR_CODE_INVITE_INVALID, "the invite is unknown, used, revoked or expired");
        try tx.commit(cx);
    }

    const user = try db.userById(app.db, cx, &user_id) orelse return error.UserVanished;
    c.nonce_used = true;
    return auth.startSession(c, cx, user, dev.device_id);
}
