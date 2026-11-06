//! Rows and the queries more than one handler needs. Every BLOB parameter
//! goes through `blob` (a `[]const u8` binds as TEXT, which a STRICT BLOB
//! column refuses).
const std = @import("std");
const anole = @import("anole");

pub const Client = anole.sqlite.Client;
pub const Ctx = anole.db.Ctx;

pub fn blob(data: []const u8) anole.sqlite.Blob {
    return .{ .data = data };
}

pub const User = struct {
    id: []const u8,
    username: []const u8,
    account_key: []const u8,
    display_name: []const u8,
    avatar: ?[]const u8 = null,
    avatar_mime: ?[]const u8 = null,
    is_admin: bool,
    created_at: i64,
    updated_at: i64,
};

pub const Device = struct {
    device_id: []const u8,
    user_id: []const u8,
    cert: []const u8,
    name: []const u8,
    platform: i64,
    created_at: i64,
    last_seen_at: i64,
    revoked_at: ?i64 = null,
};

const user_cols = "id, username, account_key, display_name, avatar, avatar_mime, is_admin, created_at, updated_at";
const device_cols = "device_id, user_id, cert, name, platform, created_at, last_seen_at, revoked_at";

pub fn userById(db: *Client, cx: *Ctx, id: []const u8) !?User {
    return db.optional(User, cx, "SELECT " ++ user_cols ++ " FROM users WHERE id = ?", .{blob(id)});
}

pub fn userByName(db: *Client, cx: *Ctx, username: []const u8) !?User {
    return db.optional(User, cx, "SELECT " ++ user_cols ++ " FROM users WHERE username = ?", .{username});
}

pub fn device(db: *Client, cx: *Ctx, device_id: []const u8) !?Device {
    return db.optional(Device, cx, "SELECT " ++ device_cols ++ " FROM devices WHERE device_id = ?", .{blob(device_id)});
}

/// The account's devices that are not revoked, oldest first.
pub fn activeDevices(db: *Client, cx: *Ctx, user_id: []const u8) ![]Device {
    return db.all(Device, cx, "SELECT " ++ device_cols ++ " FROM devices WHERE user_id = ? AND revoked_at IS NULL ORDER BY created_at, device_id", .{blob(user_id)});
}

pub fn deviceExists(db: *Client, cx: *Ctx, device_id: []const u8) !bool {
    return (try db.optional(i64, cx, "SELECT 1 FROM devices WHERE device_id = ?", .{blob(device_id)})) != null;
}

pub fn touchDevice(db: *Client, cx: *Ctx, device_id: []const u8, now: i64) !void {
    _ = try db.exec(cx, "UPDATE devices SET last_seen_at = ? WHERE device_id = ?", .{ now, blob(device_id) });
}

pub fn userCount(db: *Client, cx: *Ctx) !i64 {
    return db.one(i64, cx, "SELECT count(*) FROM users", .{});
}
