//! Linking a new device. The new device's socket opens a link and waits;
//! a signed-in device of the account offers a certificate and a sealed
//! bundle; the server adds the device and relays the bundle (opaque bytes,
//! never inspected). Links live in memory only, tied to the waiting socket:
//! single use, 10 minutes.
const std = @import("std");
const pb = @import("pb");
const db = @import("../db.zig");
const conn = @import("../conn.zig");
const auth = @import("../auth.zig");
const devices = @import("devices.zig");
const App = @import("../main.zig").App;

const Body = conn.Body;
const fail = conn.fail;

pub const ttl_ms = 10 * std.time.ms_per_min;
/// More than a sealed LinkBundle needs (a seed, ids, a username).
const max_bundle = 16 * 1024;
const max_links = 1000;

const Pending = struct {
    link_id: [16]u8,
    device_id: [32]u8,
    name: []u8, // owned by the table
    platform: pb.Platform,
    expires_at: i64,
    waiter: *conn.Conn,
    /// An offer is being processed; a second one is refused.
    claimed: bool = false,
};

pub const Links = struct {
    mutex: std.Io.Mutex = .init,
    items: std.ArrayList(Pending) = .empty,

    pub fn deinit(self: *Links, gpa: std.mem.Allocator) void {
        for (self.items.items) |p| gpa.free(p.name);
        self.items.deinit(gpa);
    }

    fn find(self: *Links, link_id: []const u8) ?usize {
        for (self.items.items, 0..) |p, i| if (std.mem.eql(u8, &p.link_id, link_id)) return i;
        return null;
    }

    fn removeAt(self: *Links, gpa: std.mem.Allocator, i: usize) void {
        gpa.free(self.items.items[i].name);
        _ = self.items.swapRemove(i);
    }

    /// Drops expired links that no offer holds.
    fn sweep(self: *Links, gpa: std.mem.Allocator, now: i64) void {
        var i: usize = 0;
        while (i < self.items.items.len) {
            const p = self.items.items[i];
            if (!p.claimed and p.expires_at <= now) self.removeAt(gpa, i) else i += 1;
        }
    }

    pub fn count(self: *Links, io: std.Io) usize {
        self.mutex.lockUncancelable(io);
        defer self.mutex.unlock(io);
        return self.items.items.len;
    }
};

/// The socket is ending: its links go with it.
pub fn dropConn(app: *App, c: *conn.Conn) void {
    const links = &app.links;
    links.mutex.lockUncancelable(c.io);
    defer links.mutex.unlock(c.io);
    var i: usize = 0;
    while (i < links.items.items.len) {
        if (links.items.items[i].waiter == c) links.removeAt(app.gpa, i) else i += 1;
    }
}

pub fn open(c: *conn.Conn, cx: *db.Ctx, m: pb.LinkOpenRequest) !Body {
    const app = c.app;
    if (c.me != null) return fail(.ERROR_CODE_BAD_REQUEST, "a signed-in socket cannot wait for a link");
    if (!conn.allow(c, "link_open", c.ip(), app.limits.link_open)) return fail(.ERROR_CODE_RATE_LIMITED, "too many links; try again later");
    if (m.link_id.len != 16) return fail(.ERROR_CODE_BAD_REQUEST, "link_id must be 16 bytes");
    if (m.hpke_key.len != 32) return fail(.ERROR_CODE_BAD_REQUEST, "hpke_key must be 32 bytes");
    if (m.device_id.len != 32) return fail(.ERROR_CODE_BAD_REQUEST, "device_id must be 32 bytes");
    if (!conn.validName(m.device_name)) return fail(.ERROR_CODE_BAD_REQUEST, "device_name must be 1 to 64 characters");
    if (try db.deviceExists(app.db, cx, m.device_id)) return fail(.ERROR_CODE_CONFLICT, "that device is already registered");

    const now = app.nowMs(c.io);
    const expires_at = now + ttl_ms;
    const links = &app.links;
    links.mutex.lockUncancelable(c.io);
    defer links.mutex.unlock(c.io);
    links.sweep(app.gpa, now);
    if (links.find(m.link_id) != null) return fail(.ERROR_CODE_CONFLICT, "that link_id is in use");
    for (links.items.items) |p| if (std.mem.eql(u8, &p.device_id, m.device_id))
        return fail(.ERROR_CODE_CONFLICT, "that device is already waiting for a link");
    if (links.items.items.len >= max_links) return fail(.ERROR_CODE_RATE_LIMITED, "too many open links");
    // One link per waiting socket: a new one replaces the old.
    var i: usize = 0;
    while (i < links.items.items.len) {
        const p = links.items.items[i];
        if (p.waiter == c and !p.claimed) links.removeAt(app.gpa, i) else i += 1;
    }
    const name = try app.gpa.dupe(u8, m.device_name);
    errdefer app.gpa.free(name);
    var p: Pending = .{
        .link_id = undefined,
        .device_id = undefined,
        .name = name,
        .platform = m.platform,
        .expires_at = expires_at,
        .waiter = c,
    };
    @memcpy(&p.link_id, m.link_id);
    @memcpy(&p.device_id, m.device_id);
    try links.items.append(app.gpa, p);
    return .{ .link_open = .{ .expires_at = expires_at } };
}

pub fn offer(c: *conn.Conn, cx: *db.Ctx, me: conn.Me, m: pb.LinkOfferRequest) !Body {
    const app = c.app;
    const dev = m.device orelse return fail(.ERROR_CODE_BAD_REQUEST, "device is required");
    const bundle = m.bundle orelse return fail(.ERROR_CODE_BAD_REQUEST, "bundle is required");
    if (bundle.enc.len == 0 or bundle.ciphertext.len == 0) return fail(.ERROR_CODE_BAD_REQUEST, "bundle is empty");
    if (bundle.enc.len + bundle.ciphertext.len > max_bundle) return fail(.ERROR_CODE_TOO_LARGE, "bundle is too large");
    if (m.link_id.len != 16) return fail(.ERROR_CODE_BAD_REQUEST, "link_id must be 16 bytes");
    const user = try db.userById(app.db, cx, &me.user_id) orelse return error.UserVanished;
    const now = app.nowMs(c.io);

    // Check and claim under the lock; the database work runs outside it.
    var claimed: Pending = undefined;
    {
        app.links.mutex.lockUncancelable(c.io);
        defer app.links.mutex.unlock(c.io);
        const i = app.links.find(m.link_id) orelse return fail(.ERROR_CODE_NOT_FOUND, "no such link");
        const p = &app.links.items.items[i];
        if (p.claimed) return fail(.ERROR_CODE_NOT_FOUND, "no such link");
        if (p.expires_at <= now) {
            app.links.removeAt(app.gpa, i);
            return fail(.ERROR_CODE_EXPIRED, "the link expired");
        }
        if (!std.mem.eql(u8, dev.device_id, &p.device_id)) return fail(.ERROR_CODE_BAD_REQUEST, "device_id differs from the link's");
        if (!auth.certValid(user.account_key, dev.device_id, dev.cert)) return fail(.ERROR_CODE_BAD_SIGNATURE, "device certificate does not verify");
        p.claimed = true;
        claimed = p.*;
        claimed.name = try cx.arena.dupe(u8, p.name);
    }
    // From here on the link is used up, whatever happens.
    errdefer _ = release(app, c.io, &claimed.link_id, null);

    const inserted = blk: {
        _ = app.db.exec(cx,
            \\INSERT INTO devices (device_id, user_id, cert, name, platform, created_at, last_seen_at)
            \\VALUES (?, ?, ?, ?, ?, ?, ?)
        , .{ db.blob(&claimed.device_id), db.blob(&me.user_id), db.blob(dev.cert), claimed.name, @as(i64, @intFromEnum(claimed.platform)), now, now }) catch |err| switch (err) {
            error.Conflict => break :blk false,
            else => |e| return e,
        };
        break :blk true;
    };
    if (!inserted) {
        _ = release(app, c.io, &claimed.link_id, null);
        return fail(.ERROR_CODE_CONFLICT, "that device is already registered");
    }

    const pushed = release(app, c.io, &claimed.link_id, .{
        .gpa = cx.arena,
        .frame = .{ .request_id = 0, .body = .{ .link_offered = .{ .link_id = m.link_id, .bundle = bundle } } },
    });
    if (!pushed) {
        // The new device left before it got the bundle: undo, so it can try again.
        _ = try app.db.exec(cx, "DELETE FROM devices WHERE device_id = ?", .{db.blob(&claimed.device_id)});
        return fail(.ERROR_CODE_NOT_FOUND, "the new device is no longer waiting");
    }
    const row = try db.device(app.db, cx, &claimed.device_id) orelse return error.DeviceVanished;
    return .{ .link_offer = .{ .device = devices.toDevice(row, &me.device_id) } };
}

const Push = struct { gpa: std.mem.Allocator, frame: pb.ServerFrame };

/// Removes a claimed link; with `push`, first sends it to the waiting
/// socket (under the lock, so the socket cannot end meanwhile). Whether
/// the link was still there and, with `push`, sent.
fn release(app: *App, io: std.Io, link_id: []const u8, push: ?Push) bool {
    app.links.mutex.lockUncancelable(io);
    defer app.links.mutex.unlock(io);
    const i = app.links.find(link_id) orelse return false;
    var ok = true;
    if (push) |p| app.links.items.items[i].waiter.send(p.gpa, p.frame) catch {
        ok = false;
    };
    app.links.removeAt(app.gpa, i);
    return ok;
}
