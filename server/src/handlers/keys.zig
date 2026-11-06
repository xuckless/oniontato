//! MLS KeyPackages, uploaded ahead of time (opaque bytes; claiming arrives
//! in step 2).
const std = @import("std");
const pb = @import("pb");
const db = @import("../db.zig");
const conn = @import("../conn.zig");

const Body = conn.Body;
const fail = conn.fail;

pub const max_per_request = 100;
pub const max_size = 16 * 1024;
/// Unclaimed packages one device may hold.
pub const max_unclaimed = 1000;

fn unclaimed(c: *conn.Conn, cx: *db.Ctx, device_id: []const u8) !i64 {
    return c.app.db.one(i64, cx, "SELECT count(*) FROM key_packages WHERE device_id = ? AND claimed_at IS NULL", .{db.blob(device_id)});
}

fn reply(n: i64) Body {
    return .{ .key_package_count = .{ .count = @intCast(@max(0, n)) } };
}

pub fn upload(c: *conn.Conn, cx: *db.Ctx, me: conn.Me, m: pb.UploadKeyPackagesRequest) !Body {
    const items = m.key_packages.items;
    if (items.len > max_per_request) return fail(.ERROR_CODE_TOO_LARGE, "at most 100 KeyPackages per request");
    for (items) |kp| {
        if (kp.len == 0) return fail(.ERROR_CODE_BAD_REQUEST, "an empty KeyPackage");
        if (kp.len > max_size) return fail(.ERROR_CODE_TOO_LARGE, "a KeyPackage is over 16 KiB");
    }
    const now = c.app.nowMs(c.io);
    var tx = try c.app.db.begin(cx, .{});
    defer tx.deinit();
    const have = try tx.one(i64, cx, "SELECT count(*) FROM key_packages WHERE device_id = ? AND claimed_at IS NULL", .{db.blob(&me.device_id)});
    if (have + @as(i64, @intCast(items.len)) > max_unclaimed) return fail(.ERROR_CODE_TOO_LARGE, "too many unclaimed KeyPackages");
    for (items) |kp|
        _ = try tx.exec(cx, "INSERT INTO key_packages (device_id, data, created_at) VALUES (?, ?, ?)", .{ db.blob(&me.device_id), db.blob(kp), now });
    try tx.commit(cx);
    return reply(have + @as(i64, @intCast(items.len)));
}

pub fn count(c: *conn.Conn, cx: *db.Ctx, me: conn.Me, _: pb.KeyPackageCountRequest) !Body {
    return reply(try unclaimed(c, cx, &me.device_id));
}
