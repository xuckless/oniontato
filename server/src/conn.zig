//! One WebSocket: its session state, the frame loop and dispatch, and the
//! registry of signed-in sockets by device (for DeviceRevoked).
//!
//! Every socket runs its own loop (`serve`); Anole runs those loops on
//! several threads at once, so anything shared (`Registry`, the link table)
//! is behind a mutex, and another task only ever touches a `Conn` through
//! `send`, `close` (both safe beside the loop) and the atomic `revoked`.
const std = @import("std");
const anole = @import("anole");
const pb = @import("pb");
const main = @import("main.zig");
const db = @import("db.zig");
const auth = @import("auth.zig");
const register = @import("handlers/register.zig");
const invites = @import("handlers/invites.zig");
const profile = @import("handlers/profile.zig");
const devices = @import("handlers/devices.zig");
const link = @import("handlers/link.zig");
const keys = @import("handlers/keys.zig");

const App = main.App;
const log = std.log.scoped(.conn);

pub const Body = pb.ServerFrame.body_union;
pub const Code = pb.ErrorCode;

/// The largest frame a client may send: an avatar (512 KiB) and change.
pub const max_frame = 1024 * 1024;

pub fn fail(code: Code, message: []const u8) Body {
    return .{ .@"error" = .{ .code = code, .message = message } };
}

pub const ack: Body = .{ .ack = .{} };

/// Who a signed-in socket is.
pub const Me = struct {
    user_id: [16]u8,
    device_id: [32]u8,
};

pub const Conn = struct {
    app: *App,
    ws: *anole.websocket.Socket,
    io: std.Io,
    /// The client's address (`ratelimit.clientAddress`), for per-IP limits.
    ip_buf: [128]u8 = undefined,
    ip_len: usize = 0,
    /// The current Challenge; `nonce_used` once a sign-in consumed it.
    nonce: [32]u8 = undefined,
    nonce_used: bool = false,
    me: ?Me = null,
    /// Set by another task when this device is revoked; the loop then
    /// answers nothing more and waits for the close.
    revoked: std.atomic.Value(bool) = .init(false),

    pub fn ip(self: *const Conn) []const u8 {
        return self.ip_buf[0..self.ip_len];
    }

    /// The signed-in identity, unless the device was revoked meanwhile.
    pub fn signedIn(self: *const Conn) ?Me {
        if (self.revoked.load(.acquire)) return null;
        return self.me;
    }

    /// Encodes and sends one ServerFrame. Safe from any task.
    pub fn send(self: *Conn, gpa: std.mem.Allocator, frame: pb.ServerFrame) !void {
        var out: std.Io.Writer.Allocating = .init(gpa);
        defer out.deinit();
        try frame.encode(&out.writer, gpa);
        try self.ws.send(.binary, out.written());
    }
};

/// Signed-in sockets, by device. A short list scan: a family server has a
/// handful of sockets.
pub const Registry = struct {
    mutex: std.Io.Mutex = .init,
    conns: std.ArrayList(*Conn) = .empty,

    pub fn deinit(self: *Registry, gpa: std.mem.Allocator) void {
        self.conns.deinit(gpa);
    }

    pub fn add(self: *Registry, gpa: std.mem.Allocator, io: std.Io, c: *Conn) !void {
        self.mutex.lockUncancelable(io);
        defer self.mutex.unlock(io);
        try self.conns.append(gpa, c);
    }

    pub fn remove(self: *Registry, io: std.Io, c: *Conn) void {
        self.mutex.lockUncancelable(io);
        defer self.mutex.unlock(io);
        for (self.conns.items, 0..) |x, i| if (x == c) {
            _ = self.conns.swapRemove(i);
            return;
        };
    }

    /// Pushes DeviceRevoked to every socket of `device_id`, closes them and
    /// forgets them. Their loops see `revoked` and stop answering.
    pub fn revoke(self: *Registry, gpa: std.mem.Allocator, io: std.Io, device_id: []const u8) usize {
        self.mutex.lockUncancelable(io);
        defer self.mutex.unlock(io);
        var n: usize = 0;
        var i: usize = 0;
        while (i < self.conns.items.len) {
            const c = self.conns.items[i];
            const me = c.me orelse {
                i += 1;
                continue;
            };
            if (!std.mem.eql(u8, &me.device_id, device_id)) {
                i += 1;
                continue;
            }
            c.revoked.store(true, .release);
            c.send(gpa, .{ .request_id = 0, .body = .{ .device_revoked = .{ .device_id = device_id } } }) catch {};
            c.ws.close(.policy_violation, "device revoked") catch {};
            _ = self.conns.swapRemove(i);
            n += 1;
        }
        return n;
    }

    pub fn count(self: *Registry, io: std.Io) usize {
        self.mutex.lockUncancelable(io);
        defer self.mutex.unlock(io);
        return self.conns.items.len;
    }
};

/// The life of one socket: Challenge, then one reply per frame.
pub fn serve(app: *App, ws: *anole.websocket.Socket, req: *anole.Request) !void {
    var c: Conn = .{ .app = app, .ws = ws, .io = req.io };
    const ip = anole.ratelimit.clientAddress(req, &c.ip_buf);
    // clientAddress may point into the request; keep a copy either way.
    if (ip.ptr != &c.ip_buf) {
        const n = @min(ip.len, c.ip_buf.len);
        std.mem.copyForwards(u8, c.ip_buf[0..n], ip[0..n]);
        c.ip_len = n;
    } else c.ip_len = ip.len;
    c.io.random(&c.nonce);

    // One arena per frame, reset between frames: the request's own arena
    // would grow for as long as the socket lives.
    var arena: std.heap.ArenaAllocator = .init(app.gpa);
    defer arena.deinit();

    defer {
        link.dropConn(app, &c);
        app.registry.remove(c.io, &c);
        if (c.me) |me| if (!c.revoked.load(.acquire)) {
            _ = arena.reset(.retain_capacity);
            var cx: db.Ctx = .{ .io = c.io, .arena = arena.allocator() };
            db.touchDevice(app.db, &cx, &me.device_id, app.nowMs(c.io)) catch {};
        };
    }

    try c.send(arena.allocator(), .{ .request_id = 0, .body = .{ .challenge = .{
        .nonce = &c.nonce,
        .server_time = app.nowMs(c.io),
    } } });

    while (try ws.next()) |msg| {
        if (c.revoked.load(.acquire)) continue; // closed for us; wait for the peer's close
        _ = arena.reset(.retain_capacity);
        var cx: db.Ctx = .{ .io = c.io, .arena = arena.allocator() };
        handleMessage(&c, &cx, msg) catch |err| switch (err) {
            error.Canceled, error.OutOfMemory => return err,
            // The socket is gone (a send failed): the next `next` ends the loop.
            else => log.debug("socket: {t}", .{err}),
        };
    }
}

fn handleMessage(c: *Conn, cx: *db.Ctx, msg: anole.websocket.Message) !void {
    const gpa = cx.arena;
    if (msg.type != .binary) return c.send(gpa, .{ .body = fail(.ERROR_CODE_BAD_REQUEST, "binary frames only") });
    var reader: std.Io.Reader = .fixed(msg.data);
    const frame = pb.ClientFrame.decode(&reader, gpa) catch |err| switch (err) {
        error.OutOfMemory => return err,
        else => return c.send(gpa, .{ .body = fail(.ERROR_CODE_BAD_REQUEST, "not a ClientFrame") }),
    };
    if (frame.request_id == 0) return c.send(gpa, .{ .body = fail(.ERROR_CODE_BAD_REQUEST, "request_id must not be 0") });
    const body = frame.body orelse return c.send(gpa, .{ .request_id = frame.request_id, .body = fail(.ERROR_CODE_BAD_REQUEST, "empty frame") });

    const reply = dispatch(c, cx, body) catch |err| switch (err) {
        error.Canceled, error.OutOfMemory => return err,
        else => blk: {
            // The error's name only: never the frame (it may hold secrets).
            log.err("{t} failed: {t}", .{ std.meta.activeTag(body), err });
            break :blk fail(.ERROR_CODE_INTERNAL, "internal error");
        },
    };
    try c.send(gpa, .{ .request_id = frame.request_id, .body = reply });
}

fn dispatch(c: *Conn, cx: *db.Ctx, body: pb.ClientFrame.body_union) !Body {
    switch (body) {
        .ping => return .{ .pong = .{ .server_time = c.app.nowMs(c.io) } },
        .authenticate => |m| return auth.authenticate(c, cx, m),
        .@"resume" => |m| return auth.resumeSession(c, cx, m),
        .register => |m| return register.register(c, cx, m),
        .link_open => |m| return link.open(c, cx, m),
        else => {},
    }
    const me = c.signedIn() orelse return fail(.ERROR_CODE_UNAUTHENTICATED, "sign in first");
    return switch (body) {
        .ping, .authenticate, .@"resume", .register, .link_open => unreachable,
        .create_invite => |m| invites.create(c, cx, me, m),
        .list_invites => |m| invites.list(c, cx, me, m),
        .revoke_invite => |m| invites.revoke(c, cx, me, m),
        .get_profile => |m| profile.get(c, cx, me, m),
        .update_profile => |m| profile.update(c, cx, me, m),
        .search_username => |m| profile.search(c, cx, me, m),
        .list_devices => |m| devices.list(c, cx, me, m),
        .rename_device => |m| devices.rename(c, cx, me, m),
        .revoke_device => |m| devices.revoke(c, cx, me, m),
        .link_offer => |m| link.offer(c, cx, me, m),
        .upload_key_packages => |m| keys.upload(c, cx, me, m),
        .key_package_count => |m| keys.count(c, cx, me, m),
    };
}

/// Takes one token from `key`'s bucket under `policy`; false when it is empty.
pub fn allow(c: *Conn, comptime prefix: []const u8, key: []const u8, policy: anole.ratelimit.Policy) bool {
    var buf: [192]u8 = undefined;
    const full = std.fmt.bufPrint(&buf, prefix ++ ":{s}", .{key}) catch return false;
    const r = c.app.limiter.limiter().take(full, 1, policy) catch return true;
    return r.allowed;
}

/// Unicode code points in `s`, or null when it is not UTF-8.
pub fn charCount(s: []const u8) ?usize {
    return std.unicode.utf8CountCodepoints(s) catch null;
}

/// 1..64 characters, and no control characters.
pub fn validName(s: []const u8) bool {
    const n = charCount(s) orelse return false;
    if (n < 1 or n > 64) return false;
    for (s) |b| if (b < 0x20 or b == 0x7f) return false;
    return true;
}
