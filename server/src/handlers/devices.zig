//! The account's devices: list, rename, revoke.
const std = @import("std");
const pb = @import("pb");
const db = @import("../db.zig");
const conn = @import("../conn.zig");

const Body = conn.Body;
const fail = conn.fail;

pub fn toDevice(d: db.Device, current: []const u8) pb.Device {
    return .{
        .device_id = d.device_id,
        .name = d.name,
        .platform = @enumFromInt(@as(i32, @intCast(d.platform))),
        .created_at = d.created_at,
        .last_seen_at = d.last_seen_at,
        .current = std.mem.eql(u8, d.device_id, current),
    };
}

pub fn list(c: *conn.Conn, cx: *db.Ctx, me: conn.Me, _: pb.ListDevicesRequest) !Body {
    const devs = try db.activeDevices(c.app.db, cx, &me.user_id);
    const out = try cx.arena.alloc(pb.Device, devs.len);
    for (devs, out) |d, *o| o.* = toDevice(d, &me.device_id);
    return .{ .devices = .{ .devices = .fromOwnedSlice(out) } };
}

pub fn rename(c: *conn.Conn, cx: *db.Ctx, me: conn.Me, m: pb.RenameDeviceRequest) !Body {
    if (!conn.validName(m.name)) return fail(.ERROR_CODE_BAD_REQUEST, "name must be 1 to 64 characters");
    const n = try c.app.db.exec(cx, "UPDATE devices SET name = ? WHERE device_id = ? AND user_id = ? AND revoked_at IS NULL", .{ m.name, db.blob(m.device_id), db.blob(&me.user_id) });
    if (n == 0) return fail(.ERROR_CODE_NOT_FOUND, "no such device");
    return conn.ack;
}

pub fn revoke(c: *conn.Conn, cx: *db.Ctx, me: conn.Me, m: pb.RevokeDeviceRequest) !Body {
    if (m.device_id.len != 32) return fail(.ERROR_CODE_BAD_REQUEST, "device_id must be 32 bytes");
    if (std.mem.eql(u8, m.device_id, &me.device_id)) return fail(.ERROR_CODE_BAD_REQUEST, "a device cannot revoke itself");
    {
        var tx = try c.app.db.begin(cx, .{});
        defer tx.deinit();
        const n = try tx.exec(cx, "UPDATE devices SET revoked_at = ? WHERE device_id = ? AND user_id = ? AND revoked_at IS NULL", .{ c.app.nowMs(c.io), db.blob(m.device_id), db.blob(&me.user_id) });
        if (n == 0) return fail(.ERROR_CODE_NOT_FOUND, "no such device");
        _ = try tx.exec(cx, "DELETE FROM sessions WHERE device_id = ?", .{db.blob(m.device_id)});
        _ = try tx.exec(cx, "DELETE FROM key_packages WHERE device_id = ?", .{db.blob(m.device_id)});
        try tx.commit(cx);
    }
    _ = c.app.registry.revoke(c.app.gpa, c.io, m.device_id);
    return conn.ack;
}
