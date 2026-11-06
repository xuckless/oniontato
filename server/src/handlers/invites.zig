//! Invites: any signed-in user creates them; the creator or an admin
//! revokes. The code is shown once; the database keeps its SHA-256.
const std = @import("std");
const pb = @import("pb");
const db = @import("../db.zig");
const conn = @import("../conn.zig");
const auth = @import("../auth.zig");

const Body = conn.Body;
const fail = conn.fail;

pub const default_ttl_hours = 168;
pub const max_ttl_hours = 720;
pub const bootstrap_ttl_hours = 72;

pub fn hashCode(code: []const u8) [32]u8 {
    return auth.hashToken(std.mem.trim(u8, code, " \t\r\n"));
}

/// Inserts an invite and returns its code (20 random bytes, base64url).
/// `created_by` null is the bootstrap invite, whose redeemer becomes admin.
pub fn insert(d: *db.Client, cx: *db.Ctx, io: std.Io, created_by: ?[]const u8, now: i64, ttl_hours: u32) !struct { id: [16]u8, code: []const u8, expires_at: i64 } {
    var raw: [20]u8 = undefined;
    io.random(&raw);
    const b64 = std.base64.url_safe_no_pad;
    const code = try cx.arena.alloc(u8, b64.Encoder.calcSize(raw.len));
    _ = b64.Encoder.encode(code, &raw);
    var id: [16]u8 = undefined;
    io.random(&id);
    const hash = hashCode(code);
    const expires_at = now + @as(i64, ttl_hours) * std.time.ms_per_hour;
    const by: ?@import("anole").sqlite.Blob = if (created_by) |b| db.blob(b) else null;
    _ = try d.exec(cx, "INSERT INTO invites (id, code_hash, created_by, created_at, expires_at) VALUES (?, ?, ?, ?, ?)", .{ db.blob(&id), db.blob(&hash), by, now, expires_at });
    return .{ .id = id, .code = code, .expires_at = expires_at };
}

/// At startup with no users: a one-time admin invite, logged once.
/// Returns its code (tests redeem it), or null when there are users.
pub fn bootstrap(d: *db.Client, cx: *db.Ctx, io: std.Io, now: i64) !?[]const u8 {
    if (try db.userCount(d, cx) > 0) return null;
    const inv = try insert(d, cx, io, null, now, bootstrap_ttl_hours);
    // The one place an invite code is logged, by design: the first user needs it.
    std.log.warn("no users yet: the admin invite code (single use, {d} h) is {s}", .{ bootstrap_ttl_hours, inv.code });
    return inv.code;
}

pub fn create(c: *conn.Conn, cx: *db.Ctx, me: conn.Me, m: pb.CreateInviteRequest) !Body {
    const ttl: u32 = if (m.ttl_hours == 0) default_ttl_hours else m.ttl_hours;
    if (ttl < 1 or ttl > max_ttl_hours) return fail(.ERROR_CODE_BAD_REQUEST, "ttl_hours must be 1 to 720");
    const now = c.app.nowMs(c.io);
    const inv = try insert(c.app.db, cx, c.io, &me.user_id, now, ttl);
    const user = try db.userById(c.app.db, cx, &me.user_id) orelse return error.UserVanished;
    return .{ .invite = .{
        .invite_id = try cx.arena.dupe(u8, &inv.id),
        .code = inv.code,
        .created_at = now,
        .expires_at = inv.expires_at,
        .created_by = user.username,
    } };
}

const Row = struct {
    id: []const u8,
    created_at: i64,
    expires_at: i64,
    used_at: ?i64 = null,
    revoked_at: ?i64 = null,
    used_by: ?[]const u8 = null,
    created_by: ?[]const u8 = null,
};

const row_sql =
    \\SELECT i.id, i.created_at, i.expires_at, i.used_at, i.revoked_at,
    \\       u.username AS used_by, c.username AS created_by
    \\FROM invites i LEFT JOIN users u ON u.id = i.used_by LEFT JOIN users c ON c.id = i.created_by
;

pub fn list(c: *conn.Conn, cx: *db.Ctx, me: conn.Me, m: pb.ListInvitesRequest) !Body {
    const rows = if (m.all) blk: {
        const user = try db.userById(c.app.db, cx, &me.user_id) orelse return error.UserVanished;
        if (!user.is_admin) return fail(.ERROR_CODE_FORBIDDEN, "only admins list every invite");
        break :blk try c.app.db.all(Row, cx, row_sql ++ " ORDER BY i.created_at DESC LIMIT 1000", .{});
    } else try c.app.db.all(Row, cx, row_sql ++ " WHERE i.created_by = ? ORDER BY i.created_at DESC LIMIT 1000", .{db.blob(&me.user_id)});

    const out = try cx.arena.alloc(pb.Invite, rows.len);
    for (rows, out) |r, *o| o.* = .{
        .invite_id = r.id,
        .created_at = r.created_at,
        .expires_at = r.expires_at,
        .used = r.used_at != null,
        .revoked = r.revoked_at != null,
        .used_by = r.used_by orelse "",
        .created_by = r.created_by orelse "",
    };
    return .{ .invites = .{ .invites = .fromOwnedSlice(out) } };
}

pub fn revoke(c: *conn.Conn, cx: *db.Ctx, me: conn.Me, m: pb.RevokeInviteRequest) !Body {
    if (m.invite_id.len != 16) return fail(.ERROR_CODE_BAD_REQUEST, "invite_id must be 16 bytes");
    const Inv = struct { created_by: ?[]const u8 = null, used_at: ?i64 = null, revoked_at: ?i64 = null };
    const inv = try c.app.db.optional(Inv, cx, "SELECT created_by, used_at, revoked_at FROM invites WHERE id = ?", .{db.blob(m.invite_id)}) orelse
        return fail(.ERROR_CODE_NOT_FOUND, "no such invite");
    const mine = if (inv.created_by) |by| std.mem.eql(u8, by, &me.user_id) else false;
    if (!mine) {
        const user = try db.userById(c.app.db, cx, &me.user_id) orelse return error.UserVanished;
        if (!user.is_admin) return fail(.ERROR_CODE_FORBIDDEN, "only its creator or an admin can revoke an invite");
    }
    if (inv.used_at != null) return fail(.ERROR_CODE_CONFLICT, "the invite was already used");
    if (inv.revoked_at == null)
        _ = try c.app.db.exec(cx, "UPDATE invites SET revoked_at = ? WHERE id = ? AND revoked_at IS NULL", .{ c.app.nowMs(c.io), db.blob(m.invite_id) });
    return conn.ack;
}
