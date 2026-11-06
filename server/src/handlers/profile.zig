//! Profiles (plaintext on the server, by the user's choice) and exact
//! username search.
const std = @import("std");
const pb = @import("pb");
const db = @import("../db.zig");
const conn = @import("../conn.zig");
const register = @import("register.zig");

const Body = conn.Body;
const fail = conn.fail;

pub const max_avatar = 512 * 1024;
const avatar_types = [_][]const u8{ "image/png", "image/jpeg", "image/webp" };

pub fn toProfile(u: db.User) pb.Profile {
    return .{
        .username = u.username,
        .display_name = u.display_name,
        .avatar = u.avatar orelse "",
        .avatar_mime = u.avatar_mime orelse "",
        .account_key = u.account_key,
        .updated_at = u.updated_at,
    };
}

pub fn get(c: *conn.Conn, cx: *db.Ctx, me: conn.Me, m: pb.GetProfileRequest) !Body {
    const user = if (m.username.len == 0)
        try db.userById(c.app.db, cx, &me.user_id)
    else blk: {
        var buf: [32]u8 = undefined;
        const name = register.normalizeUsername(&buf, m.username) orelse break :blk null;
        break :blk try db.userByName(c.app.db, cx, name);
    };
    return .{ .profile = toProfile(user orelse return fail(.ERROR_CODE_NOT_FOUND, "no such user")) };
}

pub fn update(c: *conn.Conn, cx: *db.Ctx, me: conn.Me, m: pb.UpdateProfileRequest) !Body {
    if (m.display_name) |name| if (!conn.validName(name)) return fail(.ERROR_CODE_BAD_REQUEST, "display_name must be 1 to 64 characters");
    if (m.avatar) |avatar| if (avatar.len > 0) {
        if (avatar.len > max_avatar) return fail(.ERROR_CODE_TOO_LARGE, "the avatar is over 512 KiB");
        for (avatar_types) |t| {
            if (std.mem.eql(u8, m.avatar_mime, t)) break;
        } else return fail(.ERROR_CODE_BAD_REQUEST, "avatar_mime must be image/png, image/jpeg or image/webp");
    };
    const now = c.app.nowMs(c.io);
    {
        var tx = try c.app.db.begin(cx, .{});
        defer tx.deinit();
        if (m.display_name) |name|
            _ = try tx.exec(cx, "UPDATE users SET display_name = ?, updated_at = ? WHERE id = ?", .{ name, now, db.blob(&me.user_id) });
        if (m.avatar) |avatar| {
            if (avatar.len == 0) {
                _ = try tx.exec(cx, "UPDATE users SET avatar = NULL, avatar_mime = NULL, updated_at = ? WHERE id = ?", .{ now, db.blob(&me.user_id) });
            } else {
                _ = try tx.exec(cx, "UPDATE users SET avatar = ?, avatar_mime = ?, updated_at = ? WHERE id = ?", .{ db.blob(avatar), m.avatar_mime, now, db.blob(&me.user_id) });
            }
        }
        try tx.commit(cx);
    }
    const user = try db.userById(c.app.db, cx, &me.user_id) orelse return error.UserVanished;
    return .{ .profile = toProfile(user) };
}

pub fn search(c: *conn.Conn, cx: *db.Ctx, me: conn.Me, m: pb.SearchUsernameRequest) !Body {
    var key_buf: [32]u8 = undefined;
    const key = std.fmt.bufPrint(&key_buf, "{x}", .{&me.user_id}) catch unreachable;
    if (!conn.allow(c, "search", key, c.app.limits.search)) return fail(.ERROR_CODE_RATE_LIMITED, "too many searches; try again later");
    var buf: [32]u8 = undefined;
    const name = register.normalizeUsername(&buf, std.mem.trim(u8, m.username, " \t")) orelse return .{ .search = .{} };
    const user = try db.userByName(c.app.db, cx, name) orelse return .{ .search = .{} };
    const devs = try db.activeDevices(c.app.db, cx, user.id);
    const certs = try cx.arena.alloc(pb.DeviceCert, devs.len);
    for (devs, certs) |d, *o| o.* = .{ .device_id = d.device_id, .cert = d.cert };
    return .{ .search = .{ .user = .{ .profile = toProfile(user), .devices = .fromOwnedSlice(certs) } } };
}
