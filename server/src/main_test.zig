//! The server over a loopback socket with real WebSocket clients, on an
//! in-memory database. Keys are generated here with std.crypto, and the
//! signed inputs are built here from the protocol's text, not with the
//! server's own helpers.
const std = @import("std");
const anole = @import("anole");
const m = @import("app");
const pb = m.pb;

const Ed25519 = std.crypto.sign.Ed25519;
const alloc = std.testing.allocator;
const Body = pb.ServerFrame.body_union;
const Tag = std.meta.Tag(Body);

const origin = "http://localhost:3000";
const hour_ms: i64 = std.time.ms_per_hour;
const long33: [33]u8 = @splat('a');
const long65: [65]u8 = @splat('x');

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

const Env = struct {
    state: m.App,
    app: m.Server,
    /// The bootstrap invite.
    code: []const u8,

    const Options = struct {
        public_origin: []const u8 = origin,
        web_dir: []const u8 = "no-such-web-dir",
        limits: m.Limits = .{},
    };

    fn init(self: *Env, opts: Options) !void {
        // Each test's bootstrap invite would print otherwise.
        std.testing.log_level = .err;
        self.state = .{ .gpa = alloc, .limits = opts.limits, .cfg = .{
            .public_origin = opts.public_origin,
            .database_path = ":memory:",
            .web_dir = opts.web_dir,
        } };
        self.app = try m.Server.init(alloc, .{ .executors = .exact(2) }, &self.state);
        self.code = (try m.setup(&self.app, &self.state)) orelse return error.NoBootstrapInvite;
        m.routes(&self.app, &self.state);
    }

    fn deinit(self: *Env) void {
        alloc.free(self.code);
        self.state.deinit(self.app.io());
        self.app.deinit();
    }

    /// Serves on a loopback port while `check(env)` runs, then stops.
    fn run(self: *Env, comptime check: fn (*Env) anyerror!void) !void {
        const Task = struct {
            fn go(e: *Env) !void {
                defer e.app.stop();
                try e.app.waitReady();
                try check(e);
            }
        };
        var task = try self.app.io().concurrent(Task.go, .{self});
        try self.app.listen("127.0.0.1:0");
        try task.await(self.app.io());
    }

    fn io(self: *Env) std.Io {
        return self.app.io();
    }

    fn advance(self: *Env, ms: i64) void {
        _ = self.state.clock_offset_ms.fetchAdd(ms, .monotonic);
    }

    fn connect(self: *Env) !*Client {
        return Client.open(self, null);
    }
};

/// `anole.http` does not export the client socket's type; take it from
/// `connectWebSocket`.
const WsClient = @typeInfo(@typeInfo(@TypeOf(anole.http.Client.connectWebSocket)).@"fn".return_type.?).error_union.payload;

const Client = struct {
    env: *Env,
    ws: WsClient,
    arena: std.heap.ArenaAllocator,
    nonce: [32]u8,
    next_id: u64 = 1,

    fn open(env: *Env, origin_header: ?[]const u8) !*Client {
        var url_buf: [64]u8 = undefined;
        const url = try std.fmt.bufPrint(&url_buf, "ws://127.0.0.1:{d}/v1/ws", .{env.app.addresses()[0].ip.getPort()});
        var http = anole.client(env.io()).http;
        var headers = try anole.http.Headers.init(alloc, 4);
        defer headers.deinit(alloc);
        if (origin_header) |o| try headers.put("Origin", o);
        const ws = try http.connectWebSocket(url, .{ .headers = &headers });
        const self = try alloc.create(Client);
        self.* = .{ .env = env, .ws = ws, .arena = .init(alloc), .nonce = undefined };
        const first = try self.recv();
        try std.testing.expectEqual(@as(u64, 0), first.request_id);
        const ch = try want(first.body.?, .challenge);
        try std.testing.expectEqual(@as(usize, 32), ch.nonce.len);
        @memcpy(&self.nonce, ch.nonce);
        return self;
    }

    fn deinit(self: *Client) void {
        self.ws.close(.normal, "") catch {};
        self.ws.deinit();
        self.arena.deinit();
        alloc.destroy(self);
    }

    fn sendFrame(self: *Client, frame: pb.ClientFrame) !void {
        var out: std.Io.Writer.Allocating = .init(alloc);
        defer out.deinit();
        try frame.encode(&out.writer, alloc);
        try self.ws.send(.binary, out.written());
    }

    /// The next frame (a push or a reply).
    fn recv(self: *Client) !pb.ServerFrame {
        const msg = try self.ws.receive();
        if (msg.type != .binary) return error.NotBinary;
        const a = self.arena.allocator();
        var reader: std.Io.Reader = .fixed(try a.dupe(u8, msg.data));
        return pb.ServerFrame.decode(&reader, a);
    }

    /// Sends a request and returns its reply's body.
    fn call(self: *Client, body: pb.ClientFrame.body_union) !Body {
        const id = self.next_id;
        self.next_id += 1;
        try self.sendFrame(.{ .request_id = id, .body = body });
        const f = try self.recv();
        try std.testing.expectEqual(id, f.request_id);
        return f.body orelse error.EmptyReply;
    }
};

/// The reply's payload when it has `tag`; otherwise prints it and fails.
fn want(body: Body, comptime tag: Tag) !@FieldType(Body, @tagName(tag)) {
    if (std.meta.activeTag(body) == tag) return @field(body, @tagName(tag));
    switch (body) {
        .@"error" => |e| std.debug.print("wanted {t}, got error {t}: {s}\n", .{ tag, e.code, e.message }),
        else => std.debug.print("wanted {t}, got {t}\n", .{ tag, std.meta.activeTag(body) }),
    }
    return error.TestUnexpectedResult;
}

fn wantError(body: Body, code: pb.ErrorCode) !void {
    switch (body) {
        .@"error" => |e| if (e.code != code) {
            std.debug.print("wanted error {t}, got {t}: {s}\n", .{ code, e.code, e.message });
            return error.TestUnexpectedResult;
        },
        else => {
            std.debug.print("wanted error {t}, got {t}\n", .{ code, std.meta.activeTag(body) });
            return error.TestUnexpectedResult;
        },
    }
}

/// An account key and a device key.
const Ident = struct {
    account: Ed25519.KeyPair,
    device: Ed25519.KeyPair,
    cert_buf: [64]u8 = undefined,
    sig_buf: [64]u8 = undefined,

    fn new(io: std.Io) Ident {
        var self: Ident = .{ .account = .generate(io), .device = .generate(io) };
        self.cert_buf = certBy(self.account, self.deviceId());
        return self;
    }

    /// Another device of the same account.
    fn sibling(self: *const Ident, io: std.Io) Ident {
        var other: Ident = .{ .account = self.account, .device = .generate(io) };
        other.cert_buf = certBy(other.account, other.deviceId());
        return other;
    }

    fn deviceId(self: *const Ident) []const u8 {
        return &self.device.public_key.bytes;
    }

    fn accountKey(self: *const Ident) []const u8 {
        return &self.account.public_key.bytes;
    }

    fn cert(self: *const Ident) pb.DeviceCert {
        return .{ .device_id = self.deviceId(), .cert = &self.cert_buf };
    }

    /// The device's signature over `nonce` for `signed_origin`.
    fn sign(self: *Ident, nonce: []const u8, signed_origin: []const u8) []const u8 {
        var buf: [256]u8 = undefined;
        const input = std.fmt.bufPrint(&buf, "oniontato-auth-v1\x00{s}\x00{s}", .{ signed_origin, nonce }) catch unreachable;
        self.sig_buf = (self.device.sign(input, null) catch unreachable).toBytes();
        return &self.sig_buf;
    }
};

fn certBy(account: Ed25519.KeyPair, device_id: []const u8) [64]u8 {
    var buf: [64]u8 = undefined;
    const input = std.fmt.bufPrint(&buf, "oniontato-device-cert-v1\x00{s}", .{device_id}) catch unreachable;
    return (account.sign(input, null) catch unreachable).toBytes();
}

fn registerAs(cl: *Client, id: *Ident, code: []const u8, username: []const u8) !Body {
    return cl.call(.{ .register = .{
        .invite_code = code,
        .username = username,
        .account_key = id.accountKey(),
        .device = id.cert(),
        .signature = id.sign(&cl.nonce, origin),
        .device_name = "Test Mac",
        .platform = .PLATFORM_MACOS,
        .display_name = "Test User",
    } });
}

fn authAs(cl: *Client, id: *Ident) !Body {
    return cl.call(.{ .authenticate = .{ .device_id = id.deviceId(), .signature = id.sign(&cl.nonce, origin) } });
}

/// A new invite from a signed-in client; the code is in its arena.
fn newInvite(cl: *Client) ![]const u8 {
    return (try want(try cl.call(.{ .create_invite = .{} }), .invite)).code;
}

/// A signed-in user on a fresh socket.
fn signedUp(env: *Env, id: *Ident, code: []const u8, username: []const u8) !*Client {
    const cl = try env.connect();
    errdefer cl.deinit();
    _ = try want(try registerAs(cl, id, code, username), .session);
    return cl;
}

/// Links `new_dev` to `owner`'s account and signs it in on its own socket.
fn linkDevice(env: *Env, owner: *Client, new_dev: *Ident, name: []const u8) !*Client {
    const waiting = try env.connect();
    errdefer waiting.deinit();
    var link_id: [16]u8 = undefined;
    env.io().random(&link_id);
    var hpke: [32]u8 = undefined;
    env.io().random(&hpke);
    _ = try want(try waiting.call(.{ .link_open = .{ .link_id = &link_id, .hpke_key = &hpke, .device_id = new_dev.deviceId(), .device_name = name, .platform = .PLATFORM_WEB } }), .link_open);
    _ = try want(try owner.call(.{ .link_offer = .{ .link_id = &link_id, .device = new_dev.cert(), .bundle = .{ .enc = "enc", .ciphertext = "sealed" } } }), .link_offer);
    _ = try want((try waiting.recv()).body.?, .link_offered);
    _ = try want(try authAs(waiting, new_dev), .session);
    return waiting;
}

// ---------------------------------------------------------------------------
// Register and invites
// ---------------------------------------------------------------------------

test "register with the bootstrap invite; used, revoked, expired and unknown invites are refused" {
    var env: Env = undefined;
    try env.init(.{});
    defer env.deinit();
    try env.run(struct {
        fn check(e: *Env) !void {
            var admin_id = Ident.new(e.io());
            const admin = try e.connect();
            defer admin.deinit();
            const s = try want(try registerAs(admin, &admin_id, e.code, "Admin_01"), .session);
            try std.testing.expectEqualStrings("admin_01", s.account.?.username);
            try std.testing.expect(s.account.?.is_admin);
            try std.testing.expectEqual(@as(usize, 16), s.account.?.user_id.len);
            try std.testing.expectEqualSlices(u8, admin_id.deviceId(), s.device_id);
            try std.testing.expectEqualSlices(u8, admin_id.accountKey(), s.account.?.account_key);
            try std.testing.expectEqual(@as(usize, 43), s.token.len);

            // Used.
            var other = Ident.new(e.io());
            const c2 = try e.connect();
            defer c2.deinit();
            try wantError(try registerAs(c2, &other, e.code, "other"), .ERROR_CODE_INVITE_INVALID);
            // Unknown.
            try wantError(try registerAs(c2, &other, "not-a-code", "other"), .ERROR_CODE_INVITE_INVALID);
            // Revoked.
            const revoked = try want(try admin.call(.{ .create_invite = .{} }), .invite);
            _ = try want(try admin.call(.{ .revoke_invite = .{ .invite_id = revoked.invite_id } }), .ack);
            try wantError(try registerAs(c2, &other, revoked.code, "other"), .ERROR_CODE_INVITE_INVALID);
            // Expired.
            const short = try want(try admin.call(.{ .create_invite = .{ .ttl_hours = 1 } }), .invite);
            e.advance(2 * hour_ms);
            try wantError(try registerAs(c2, &other, short.code, "other"), .ERROR_CODE_INVITE_INVALID);
            e.advance(-2 * hour_ms);

            // A good one: not an admin, and the invite is spent.
            const good = try newInvite(admin);
            const s2 = try want(try registerAs(c2, &other, good, "other"), .session);
            try std.testing.expect(!s2.account.?.is_admin);
            const c3 = try e.connect();
            defer c3.deinit();
            var third = Ident.new(e.io());
            try wantError(try registerAs(c3, &third, good, "third"), .ERROR_CODE_INVITE_INVALID);
        }
    }.check);
}

test "register: username format, taken (case-insensitive), names and signatures" {
    var env: Env = undefined;
    try env.init(.{});
    defer env.deinit();
    try env.run(struct {
        fn check(e: *Env) !void {
            var alice_id = Ident.new(e.io());
            const alice = try signedUp(e, &alice_id, e.code, "Alice");
            defer alice.deinit();
            const code = try newInvite(alice);

            var id = Ident.new(e.io());
            const c = try e.connect();
            defer c.deinit();
            for ([_][]const u8{ "ab", "has space", "dash-ed", "ünï", &long33, "" }) |bad|
                try wantError(try registerAs(c, &id, code, bad), .ERROR_CODE_USERNAME_INVALID);
            try wantError(try registerAs(c, &id, code, "ALICE"), .ERROR_CODE_USERNAME_TAKEN);
            try wantError(try registerAs(c, &id, code, "alice"), .ERROR_CODE_USERNAME_TAKEN);

            // Display names.
            var req: pb.RegisterRequest = .{
                .invite_code = code,
                .username = "bob",
                .account_key = id.accountKey(),
                .device = id.cert(),
                .signature = id.sign(&c.nonce, origin),
                .device_name = "Mac",
                .display_name = "",
            };
            try wantError(try c.call(.{ .register = req }), .ERROR_CODE_BAD_REQUEST);
            req.display_name = &long65;
            try wantError(try c.call(.{ .register = req }), .ERROR_CODE_BAD_REQUEST);
            req.display_name = "Bob";

            // A certificate by another account key, and a signature over another nonce.
            const stranger = Ident.new(e.io());
            req.device = .{ .device_id = id.deviceId(), .cert = &stranger.cert_buf };
            try wantError(try c.call(.{ .register = req }), .ERROR_CODE_BAD_SIGNATURE);
            req.device = id.cert();
            var wrong_nonce: [32]u8 = @splat(7);
            var id2 = id;
            req.signature = id2.sign(&wrong_nonce, origin);
            try wantError(try c.call(.{ .register = req }), .ERROR_CODE_BAD_SIGNATURE);

            // None of that spent the invite.
            req.signature = id.sign(&c.nonce, origin);
            _ = try want(try c.call(.{ .register = req }), .session);
        }
    }.check);
}

test "invites: own list, all for admins only, revoke by creator or admin, ttl limits" {
    var env: Env = undefined;
    try env.init(.{});
    defer env.deinit();
    try env.run(struct {
        fn check(e: *Env) !void {
            var a_id = Ident.new(e.io());
            const a = try signedUp(e, &a_id, e.code, "admin");
            defer a.deinit();
            var b_id = Ident.new(e.io());
            const b = try signedUp(e, &b_id, try newInvite(a), "bob");
            defer b.deinit();

            const ia = try want(try a.call(.{ .create_invite = .{} }), .invite);
            try std.testing.expectEqual(168 * hour_ms, ia.expires_at - ia.created_at);
            try std.testing.expectEqualStrings("admin", ia.created_by);
            const ib = try want(try b.call(.{ .create_invite = .{ .ttl_hours = 720 } }), .invite);
            try wantError(try b.call(.{ .create_invite = .{ .ttl_hours = 721 } }), .ERROR_CODE_BAD_REQUEST);

            const own = try want(try b.call(.{ .list_invites = .{} }), .invites);
            try std.testing.expectEqual(@as(usize, 1), own.invites.items.len);
            try std.testing.expectEqualSlices(u8, ib.invite_id, own.invites.items[0].invite_id);
            try std.testing.expectEqualStrings("", own.invites.items[0].code); // never listed again
            try wantError(try b.call(.{ .list_invites = .{ .all = true } }), .ERROR_CODE_FORBIDDEN);

            // Every invite: the bootstrap one (used by admin), bob's (used), ia, ib.
            const every = try want(try a.call(.{ .list_invites = .{ .all = true } }), .invites);
            try std.testing.expectEqual(@as(usize, 4), every.invites.items.len);
            var used_by_bob = false;
            for (every.invites.items) |inv| if (std.mem.eql(u8, inv.used_by, "bob")) {
                used_by_bob = inv.used;
            };
            try std.testing.expect(used_by_bob);

            try wantError(try b.call(.{ .revoke_invite = .{ .invite_id = ia.invite_id } }), .ERROR_CODE_FORBIDDEN);
            _ = try want(try a.call(.{ .revoke_invite = .{ .invite_id = ib.invite_id } }), .ack);
            const ib2 = try want(try b.call(.{ .create_invite = .{} }), .invite);
            _ = try want(try b.call(.{ .revoke_invite = .{ .invite_id = ib2.invite_id } }), .ack);
            const listed = try want(try b.call(.{ .list_invites = .{} }), .invites);
            for (listed.invites.items) |inv| try std.testing.expect(inv.revoked);
            const unknown: [16]u8 = @splat(1);
            try wantError(try a.call(.{ .revoke_invite = .{ .invite_id = &unknown } }), .ERROR_CODE_NOT_FOUND);
        }
    }.check);
}

// ---------------------------------------------------------------------------
// The socket and signing in
// ---------------------------------------------------------------------------

test "the socket: a foreign Origin is refused, ours accepted; text and junk frames are BAD_REQUEST" {
    var env: Env = undefined;
    try env.init(.{});
    defer env.deinit();
    try env.run(struct {
        fn check(e: *Env) !void {
            try std.testing.expectError(error.WebSocketUpgradeFailed, Client.open(e, "http://evil.example"));
            try std.testing.expectError(error.WebSocketUpgradeFailed, Client.open(e, "http://localhost:3001"));
            const c = try Client.open(e, origin);
            defer c.deinit();

            try c.ws.send(.text, "hello");
            try wantError((try c.recv()).body.?, .ERROR_CODE_BAD_REQUEST);
            try c.ws.send(.binary, "\xff\xff\xff\xff");
            try wantError((try c.recv()).body.?, .ERROR_CODE_BAD_REQUEST);
            try c.sendFrame(.{ .request_id = 5 }); // no body
            const empty = try c.recv();
            try std.testing.expectEqual(@as(u64, 5), empty.request_id);
            try wantError(empty.body.?, .ERROR_CODE_BAD_REQUEST);
            try c.sendFrame(.{ .request_id = 0, .body = .{ .ping = .{} } });
            try wantError((try c.recv()).body.?, .ERROR_CODE_BAD_REQUEST);

            const pong = try want(try c.call(.{ .ping = .{} }), .pong);
            try std.testing.expect(pong.server_time > 0);
            // Signed-in requests before signing in.
            try wantError(try c.call(.{ .list_devices = .{} }), .ERROR_CODE_UNAUTHENTICATED);
            try wantError(try c.call(.{ .create_invite = .{} }), .ERROR_CODE_UNAUTHENTICATED);
            try wantError(try c.call(.{ .key_package_count = .{} }), .ERROR_CODE_UNAUTHENTICATED);
        }
    }.check);
}

test "authenticate: bad signature, another origin, unknown device, replayed nonce; resume" {
    var env: Env = undefined;
    try env.init(.{});
    defer env.deinit();
    try env.run(struct {
        fn check(e: *Env) !void {
            var id = Ident.new(e.io());
            const first = try e.connect();
            defer first.deinit();
            const s = try want(try registerAs(first, &id, e.code, "ali"), .session);

            const c = try e.connect();
            defer c.deinit();
            var junk: [64]u8 = @splat(3);
            try wantError(try c.call(.{ .authenticate = .{ .device_id = id.deviceId(), .signature = &junk } }), .ERROR_CODE_BAD_SIGNATURE);
            try wantError(try c.call(.{ .authenticate = .{ .device_id = id.deviceId(), .signature = id.sign(&c.nonce, "http://evil.example") } }), .ERROR_CODE_BAD_SIGNATURE);
            var stranger = Ident.new(e.io());
            try wantError(try authAs(c, &stranger), .ERROR_CODE_UNAUTHENTICATED);
            // Another socket's nonce.
            try wantError(try c.call(.{ .authenticate = .{ .device_id = id.deviceId(), .signature = id.sign(&first.nonce, origin) } }), .ERROR_CODE_BAD_SIGNATURE);

            const ok = try want(try authAs(c, &id), .session);
            try std.testing.expectEqualStrings("ali", ok.account.?.username);
            try std.testing.expect(!std.mem.eql(u8, ok.token, s.token));
            _ = try want(try c.call(.{ .list_devices = .{} }), .devices);

            // The nonce is single use: the same signature again on this socket.
            const replay = try c.call(.{ .authenticate = .{ .device_id = id.deviceId(), .signature = &id.sig_buf } });
            try std.testing.expect(std.meta.activeTag(replay) == .@"error");
            // ... and on a socket of its own, signed over the old nonce.
            const c2 = try e.connect();
            defer c2.deinit();
            try wantError(try c2.call(.{ .authenticate = .{ .device_id = id.deviceId(), .signature = &id.sig_buf } }), .ERROR_CODE_BAD_SIGNATURE);

            // Resume.
            const r = try e.connect();
            defer r.deinit();
            try wantError(try r.call(.{ .@"resume" = .{ .token = "nope" } }), .ERROR_CODE_UNAUTHENTICATED);
            const resumed = try want(try r.call(.{ .@"resume" = .{ .token = s.token } }), .session);
            try std.testing.expectEqualStrings("ali", resumed.account.?.username);
            try std.testing.expectEqual(s.expires_at, resumed.expires_at);
            _ = try want(try r.call(.{ .get_profile = .{} }), .profile);

            // Past the 24 h TTL.
            e.advance(25 * hour_ms);
            const late = try e.connect();
            defer late.deinit();
            try wantError(try late.call(.{ .@"resume" = .{ .token = s.token } }), .ERROR_CODE_EXPIRED);
            try wantError(try late.call(.{ .@"resume" = .{ .token = s.token } }), .ERROR_CODE_UNAUTHENTICATED);
        }
    }.check);
}

// ---------------------------------------------------------------------------
// Profiles
// ---------------------------------------------------------------------------

test "profiles: get, update limits, exact case-insensitive search, search rate limit" {
    var env: Env = undefined;
    try env.init(.{ .limits = .{ .search = .{ .limit = 4, .window = .fromSeconds(60) } } });
    defer env.deinit();
    try env.run(struct {
        fn check(e: *Env) !void {
            var a_id = Ident.new(e.io());
            const a = try signedUp(e, &a_id, e.code, "alice");
            defer a.deinit();
            var b_id = Ident.new(e.io());
            const b = try signedUp(e, &b_id, try newInvite(a), "bob");
            defer b.deinit();

            const me = try want(try a.call(.{ .get_profile = .{} }), .profile);
            try std.testing.expectEqualStrings("alice", me.username);
            try std.testing.expectEqualStrings("Test User", me.display_name);
            try std.testing.expectEqualSlices(u8, a_id.accountKey(), me.account_key);

            const renamed = try want(try a.call(.{ .update_profile = .{ .display_name = "Alice A." } }), .profile);
            try std.testing.expectEqualStrings("Alice A.", renamed.display_name);
            try wantError(try a.call(.{ .update_profile = .{ .display_name = "" } }), .ERROR_CODE_BAD_REQUEST);
            try wantError(try a.call(.{ .update_profile = .{ .display_name = &long65 } }), .ERROR_CODE_BAD_REQUEST);

            const avatar = try alloc.alloc(u8, 512 * 1024 + 1);
            defer alloc.free(avatar);
            @memset(avatar, 0x89);
            try wantError(try a.call(.{ .update_profile = .{ .avatar = avatar, .avatar_mime = "image/png" } }), .ERROR_CODE_TOO_LARGE);
            try wantError(try a.call(.{ .update_profile = .{ .avatar = avatar[0..100], .avatar_mime = "image/gif" } }), .ERROR_CODE_BAD_REQUEST);
            const with = try want(try a.call(.{ .update_profile = .{ .avatar = avatar[0 .. 512 * 1024], .avatar_mime = "image/png" } }), .profile);
            try std.testing.expectEqual(@as(usize, 512 * 1024), with.avatar.len);
            try std.testing.expectEqualStrings("image/png", with.avatar_mime);
            try std.testing.expectEqualStrings("Alice A.", with.display_name);
            const cleared = try want(try a.call(.{ .update_profile = .{ .avatar = "" } }), .profile);
            try std.testing.expectEqual(@as(usize, 0), cleared.avatar.len);
            try std.testing.expectEqualStrings("", cleared.avatar_mime);

            const other = try want(try b.call(.{ .get_profile = .{ .username = "ALICE" } }), .profile);
            try std.testing.expectEqualStrings("Alice A.", other.display_name);
            try wantError(try b.call(.{ .get_profile = .{ .username = "nobody" } }), .ERROR_CODE_NOT_FOUND);

            const found = try want(try b.call(.{ .search_username = .{ .username = "AlIcE" } }), .search);
            const card = found.user orelse return error.TestUnexpectedResult;
            try std.testing.expectEqualStrings("alice", card.profile.?.username);
            try std.testing.expectEqual(@as(usize, 1), card.devices.items.len);
            try std.testing.expectEqualSlices(u8, a_id.deviceId(), card.devices.items[0].device_id);
            try std.testing.expectEqualSlices(u8, &a_id.cert_buf, card.devices.items[0].cert);
            try std.testing.expect((try want(try b.call(.{ .search_username = .{ .username = "alic" } }), .search)).user == null);
            try std.testing.expect((try want(try b.call(.{ .search_username = .{ .username = "nobody" } }), .search)).user == null);
            _ = try want(try b.call(.{ .search_username = .{ .username = "bob" } }), .search);
            try wantError(try b.call(.{ .search_username = .{ .username = "alice" } }), .ERROR_CODE_RATE_LIMITED);
            // Per account: alice still may.
            _ = try want(try a.call(.{ .search_username = .{ .username = "bob" } }), .search);
        }
    }.check);
}

// ---------------------------------------------------------------------------
// Devices
// ---------------------------------------------------------------------------

test "devices: list marks current, rename, revoke pushes DeviceRevoked, closes and ends the token" {
    var env: Env = undefined;
    try env.init(.{});
    defer env.deinit();
    try env.run(struct {
        fn check(e: *Env) !void {
            var a1 = Ident.new(e.io());
            const c1 = try e.connect();
            defer c1.deinit();
            _ = try want(try registerAs(c1, &a1, e.code, "ali"), .session);
            var a2 = a1.sibling(e.io());
            const c2 = try linkDevice(e, c1, &a2, "Browser");
            defer c2.deinit();

            // A token for a2, and KeyPackages that go with it.
            const t2 = try e.connect();
            defer t2.deinit();
            const s2 = try want(try authAs(t2, &a2), .session);
            var kps: std.ArrayList([]const u8) = .empty;
            try kps.append(c2.arena.allocator(), "kp-1");
            _ = try want(try c2.call(.{ .upload_key_packages = .{ .key_packages = kps } }), .key_package_count);

            const listed = try want(try c1.call(.{ .list_devices = .{} }), .devices);
            try std.testing.expectEqual(@as(usize, 2), listed.devices.items.len);
            for (listed.devices.items) |d| try std.testing.expectEqual(std.mem.eql(u8, d.device_id, a1.deviceId()), d.current);

            _ = try want(try c1.call(.{ .rename_device = .{ .device_id = a2.deviceId(), .name = "Laptop" } }), .ack);
            try wantError(try c1.call(.{ .rename_device = .{ .device_id = a2.deviceId(), .name = "" } }), .ERROR_CODE_BAD_REQUEST);
            const unknown: [32]u8 = @splat(9);
            try wantError(try c1.call(.{ .rename_device = .{ .device_id = &unknown, .name = "X" } }), .ERROR_CODE_NOT_FOUND);
            const renamed = try want(try c2.call(.{ .list_devices = .{} }), .devices);
            var saw = false;
            for (renamed.devices.items) |d| if (d.current) {
                try std.testing.expectEqualStrings("Laptop", d.name);
                try std.testing.expectEqual(pb.Platform.PLATFORM_WEB, d.platform);
                saw = true;
            };
            try std.testing.expect(saw);

            // Someone else's device, and our own current one.
            var b = Ident.new(e.io());
            const cb = try signedUp(e, &b, try newInvite(c1), "bob");
            defer cb.deinit();
            try wantError(try cb.call(.{ .revoke_device = .{ .device_id = a2.deviceId() } }), .ERROR_CODE_NOT_FOUND);
            try wantError(try cb.call(.{ .rename_device = .{ .device_id = a2.deviceId(), .name = "Mine" } }), .ERROR_CODE_NOT_FOUND);
            try wantError(try c1.call(.{ .revoke_device = .{ .device_id = a1.deviceId() } }), .ERROR_CODE_BAD_REQUEST);

            _ = try want(try c1.call(.{ .revoke_device = .{ .device_id = a2.deviceId() } }), .ack);
            // Both of a2's sockets hear it, then get a close.
            for ([_]*Client{ c2, t2 }) |victim| {
                const push = try victim.recv();
                try std.testing.expectEqual(@as(u64, 0), push.request_id);
                try std.testing.expectEqualSlices(u8, a2.deviceId(), (try want(push.body.?, .device_revoked)).device_id);
                const closing = try victim.ws.receive();
                try std.testing.expectEqual(anole.websocket.MessageType.close, closing.type);
            }
            try wantError(try c1.call(.{ .revoke_device = .{ .device_id = a2.deviceId() } }), .ERROR_CODE_NOT_FOUND);

            const after = try e.connect();
            defer after.deinit();
            try wantError(try after.call(.{ .@"resume" = .{ .token = s2.token } }), .ERROR_CODE_UNAUTHENTICATED);
            try wantError(try authAs(after, &a2), .ERROR_CODE_UNAUTHENTICATED);
            const left = try want(try c1.call(.{ .list_devices = .{} }), .devices);
            try std.testing.expectEqual(@as(usize, 1), left.devices.items.len);
            const search = try want(try cb.call(.{ .search_username = .{ .username = "ali" } }), .search);
            try std.testing.expectEqual(@as(usize, 1), search.user.?.devices.items.len);

            var arena: std.heap.ArenaAllocator = .init(alloc);
            defer arena.deinit();
            var cx: anole.db.Ctx = .{ .io = e.io(), .arena = arena.allocator() };
            try std.testing.expectEqual(@as(i64, 0), try e.state.db.one(i64, &cx, "SELECT count(*) FROM key_packages WHERE device_id = ?", .{anole.sqlite.Blob{ .data = a2.deviceId() }}));
            try std.testing.expectEqual(@as(i64, 0), try e.state.db.one(i64, &cx, "SELECT count(*) FROM sessions WHERE device_id = ?", .{anole.sqlite.Blob{ .data = a2.deviceId() }}));
        }
    }.check);
}

// ---------------------------------------------------------------------------
// Linking
// ---------------------------------------------------------------------------

test "linking: the full flow over two sockets; wrong device, bad cert, reuse and expiry refused" {
    var env: Env = undefined;
    try env.init(.{});
    defer env.deinit();
    try env.run(struct {
        fn check(e: *Env) !void {
            var a = Ident.new(e.io());
            const owner = try signedUp(e, &a, e.code, "ali");
            defer owner.deinit();

            var n = a.sibling(e.io());
            const waiting = try e.connect();
            defer waiting.deinit();
            const link_id: [16]u8 = @splat(0xab);
            const hpke: [32]u8 = @splat(0x11);
            const opened = try want(try waiting.call(.{ .link_open = .{ .link_id = &link_id, .hpke_key = &hpke, .device_id = n.deviceId(), .device_name = "Web", .platform = .PLATFORM_WEB } }), .link_open);
            try std.testing.expect(opened.expires_at > 0);
            // Bad sizes, a registered device, a link_id in use.
            try wantError(try waiting.call(.{ .link_open = .{ .link_id = "short", .hpke_key = &hpke, .device_id = n.deviceId(), .device_name = "Web" } }), .ERROR_CODE_BAD_REQUEST);
            const other = try e.connect();
            defer other.deinit();
            try wantError(try other.call(.{ .link_open = .{ .link_id = &@as([16]u8, @splat(1)), .hpke_key = &hpke, .device_id = a.deviceId(), .device_name = "Web" } }), .ERROR_CODE_CONFLICT);
            var o = a.sibling(e.io());
            try wantError(try other.call(.{ .link_open = .{ .link_id = &link_id, .hpke_key = &hpke, .device_id = o.deviceId(), .device_name = "Web" } }), .ERROR_CODE_CONFLICT);
            // Only signed in.
            try wantError(try other.call(.{ .link_offer = .{ .link_id = &link_id, .device = n.cert(), .bundle = .{ .enc = "e", .ciphertext = "c" } } }), .ERROR_CODE_UNAUTHENTICATED);

            const bundle: pb.SealedBox = .{ .enc = "encapsulated", .ciphertext = "opaque \x00\x01 bytes" };
            // Another device than the link's.
            try wantError(try owner.call(.{ .link_offer = .{ .link_id = &link_id, .device = o.cert(), .bundle = bundle } }), .ERROR_CODE_BAD_REQUEST);
            // A certificate from another account.
            const stranger = Ident.new(e.io());
            const forged = certBy(stranger.account, n.deviceId());
            try wantError(try owner.call(.{ .link_offer = .{ .link_id = &link_id, .device = .{ .device_id = n.deviceId(), .cert = &forged }, .bundle = bundle } }), .ERROR_CODE_BAD_SIGNATURE);
            try wantError(try owner.call(.{ .link_offer = .{ .link_id = &@as([16]u8, @splat(2)), .device = n.cert(), .bundle = bundle } }), .ERROR_CODE_NOT_FOUND);

            const offered = try want(try owner.call(.{ .link_offer = .{ .link_id = &link_id, .device = n.cert(), .bundle = bundle } }), .link_offer);
            try std.testing.expectEqualSlices(u8, n.deviceId(), offered.device.?.device_id);
            try std.testing.expectEqualStrings("Web", offered.device.?.name);
            try std.testing.expect(!offered.device.?.current);
            const push = try waiting.recv();
            try std.testing.expectEqual(@as(u64, 0), push.request_id);
            const got = try want(push.body.?, .link_offered);
            try std.testing.expectEqualSlices(u8, &link_id, got.link_id);
            try std.testing.expectEqualStrings(bundle.enc, got.bundle.?.enc);
            try std.testing.expectEqualStrings(bundle.ciphertext, got.bundle.?.ciphertext);
            // Single use.
            try wantError(try owner.call(.{ .link_offer = .{ .link_id = &link_id, .device = n.cert(), .bundle = bundle } }), .ERROR_CODE_NOT_FOUND);
            // The new device signs in to the same account.
            const s = try want(try authAs(waiting, &n), .session);
            try std.testing.expectEqualStrings("ali", s.account.?.username);
            try std.testing.expectEqual(@as(usize, 2), (try want(try owner.call(.{ .list_devices = .{} }), .devices)).devices.items.len);

            // Expiry: 10 minutes.
            const late = try e.connect();
            defer late.deinit();
            const late_id: [16]u8 = @splat(0xcd);
            _ = try want(try late.call(.{ .link_open = .{ .link_id = &late_id, .hpke_key = &hpke, .device_id = o.deviceId(), .device_name = "Late" } }), .link_open);
            e.advance(11 * std.time.ms_per_min);
            try wantError(try owner.call(.{ .link_offer = .{ .link_id = &late_id, .device = o.cert(), .bundle = bundle } }), .ERROR_CODE_EXPIRED);
            try wantError(try owner.call(.{ .link_offer = .{ .link_id = &late_id, .device = o.cert(), .bundle = bundle } }), .ERROR_CODE_NOT_FOUND);
        }
    }.check);
}

test "linking: a link ends with its socket" {
    var env: Env = undefined;
    try env.init(.{});
    defer env.deinit();
    try env.run(struct {
        fn check(e: *Env) !void {
            var a = Ident.new(e.io());
            const owner = try signedUp(e, &a, e.code, "ali");
            defer owner.deinit();
            var n = a.sibling(e.io());
            const link_id: [16]u8 = @splat(0x42);
            const hpke: [32]u8 = @splat(0x11);
            {
                const waiting = try e.connect();
                defer waiting.deinit();
                _ = try want(try waiting.call(.{ .link_open = .{ .link_id = &link_id, .hpke_key = &hpke, .device_id = n.deviceId(), .device_name = "Web" } }), .link_open);
            }
            // The close reaches the server asynchronously.
            var tries: usize = 0;
            while (e.state.links.count(e.io()) != 0) : (tries += 1) {
                if (tries > 200) return error.LinkNotDropped;
                try e.io().sleep(.fromMilliseconds(5), .awake);
            }
            try wantError(try owner.call(.{ .link_offer = .{ .link_id = &link_id, .device = n.cert(), .bundle = .{ .enc = "e", .ciphertext = "c" } } }), .ERROR_CODE_NOT_FOUND);
        }
    }.check);
}

// ---------------------------------------------------------------------------
// KeyPackages and rate limits
// ---------------------------------------------------------------------------

test "key packages: upload limits and the unclaimed count" {
    var env: Env = undefined;
    try env.init(.{});
    defer env.deinit();
    try env.run(struct {
        fn check(e: *Env) !void {
            var a = Ident.new(e.io());
            const c = try signedUp(e, &a, e.code, "ali");
            defer c.deinit();
            const ar = c.arena.allocator();
            try std.testing.expectEqual(@as(u32, 0), (try want(try c.call(.{ .key_package_count = .{} }), .key_package_count)).count);

            var three: std.ArrayList([]const u8) = .empty;
            for ([_][]const u8{ "a", "b", "c" }) |kp| try three.append(ar, kp);
            try std.testing.expectEqual(@as(u32, 3), (try want(try c.call(.{ .upload_key_packages = .{ .key_packages = three } }), .key_package_count)).count);

            var many: std.ArrayList([]const u8) = .empty;
            for (0..101) |_| try many.append(ar, "kp");
            try wantError(try c.call(.{ .upload_key_packages = .{ .key_packages = many } }), .ERROR_CODE_TOO_LARGE);
            many.items.len = 100;
            try std.testing.expectEqual(@as(u32, 103), (try want(try c.call(.{ .upload_key_packages = .{ .key_packages = many } }), .key_package_count)).count);

            const big = try ar.alloc(u8, 16 * 1024 + 1);
            @memset(big, 1);
            var one: std.ArrayList([]const u8) = .empty;
            try one.append(ar, big);
            try wantError(try c.call(.{ .upload_key_packages = .{ .key_packages = one } }), .ERROR_CODE_TOO_LARGE);
            one.items[0] = big[0 .. 16 * 1024];
            try std.testing.expectEqual(@as(u32, 104), (try want(try c.call(.{ .upload_key_packages = .{ .key_packages = one } }), .key_package_count)).count);
            one.items[0] = "";
            try wantError(try c.call(.{ .upload_key_packages = .{ .key_packages = one } }), .ERROR_CODE_BAD_REQUEST);
            try std.testing.expectEqual(@as(u32, 104), (try want(try c.call(.{ .key_package_count = .{} }), .key_package_count)).count);
        }
    }.check);
}

test "rate limits: register and link_open per address" {
    var env: Env = undefined;
    try env.init(.{ .limits = .{
        .register = .{ .limit = 2, .window = .fromSeconds(3600) },
        .link_open = .{ .limit = 1, .window = .fromSeconds(3600) },
    } });
    defer env.deinit();
    try env.run(struct {
        fn check(e: *Env) !void {
            var id = Ident.new(e.io());
            const c = try e.connect();
            defer c.deinit();
            try wantError(try registerAs(c, &id, "bad", "ali"), .ERROR_CODE_INVITE_INVALID);
            try wantError(try registerAs(c, &id, "bad", "ali"), .ERROR_CODE_INVITE_INVALID);
            const c2 = try e.connect(); // same address, another socket
            defer c2.deinit();
            try wantError(try registerAs(c2, &id, e.code, "ali"), .ERROR_CODE_RATE_LIMITED);

            const hpke: [32]u8 = @splat(0x11);
            var n = Ident.new(e.io());
            _ = try want(try c.call(.{ .link_open = .{ .link_id = &@as([16]u8, @splat(1)), .hpke_key = &hpke, .device_id = n.deviceId(), .device_name = "Web" } }), .link_open);
            var n2 = Ident.new(e.io());
            try wantError(try c2.call(.{ .link_open = .{ .link_id = &@as([16]u8, @splat(2)), .hpke_key = &hpke, .device_id = n2.deviceId(), .device_name = "Web" } }), .ERROR_CODE_RATE_LIMITED);
        }
    }.check);
}

// ---------------------------------------------------------------------------
// The web app
// ---------------------------------------------------------------------------

fn expectSecurityHeaders(res: anytype) !void {
    try res.expectHeader("Cross-Origin-Opener-Policy", "same-origin");
    try res.expectHeader("Cross-Origin-Embedder-Policy", "require-corp");
    try res.expectHeader("Content-Security-Policy", m.web.csp);
    try res.expectHeader("X-Content-Type-Options", "nosniff");
    try res.expectHeader("Referrer-Policy", "no-referrer");
}

test "web: security headers, cache headers, SPA fallback; /v1 never falls back" {
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const tio = std.testing.io;
    try tmp.dir.writeFile(tio, .{ .sub_path = "index.html", .data = "<!doctype html><title>Oniontato</title>" });
    try tmp.dir.writeFile(tio, .{ .sub_path = "main.dart.js", .data = "console.log(1)" });
    try tmp.dir.createDirPath(tio, "assets");
    try tmp.dir.writeFile(tio, .{ .sub_path = "assets/app.0123abcd.js", .data = "hashed" });
    var path_buf: [128]u8 = undefined;
    const web_dir = try std.fmt.bufPrint(&path_buf, ".zig-cache/tmp/{s}", .{tmp.sub_path});

    var env: Env = undefined;
    try env.init(.{ .web_dir = web_dir });
    defer env.deinit();
    try std.testing.expect(env.state.web_dir != null);
    var t = try anole.testing.client(&env.app);
    defer t.deinit();

    {
        var res = try t.get("/", .{});
        defer res.deinit();
        try res.expectStatus(.ok);
        try res.expectBody("<!doctype html><title>Oniontato</title>");
        try expectSecurityHeaders(&res);
        try res.expectHeader("Cache-Control", "no-cache");
        try std.testing.expect(res.header("Strict-Transport-Security") == null);
    }
    {
        var res = try t.get("/main.dart.js", .{});
        defer res.deinit();
        try res.expectStatus(.ok);
        try res.expectBody("console.log(1)");
        try res.expectHeader("Cache-Control", "no-cache");
        try expectSecurityHeaders(&res);
    }
    {
        var res = try t.get("/assets/app.0123abcd.js", .{});
        defer res.deinit();
        try res.expectStatus(.ok);
        try res.expectHeader("Cache-Control", "public, max-age=31536000, immutable");
    }
    for ([_][]const u8{ "/chats/42", "/settings?tab=devices", "/.env" }) |spa| {
        var res = try t.get(spa, .{});
        defer res.deinit();
        try res.expectStatus(.ok);
        try res.expectBody("<!doctype html><title>Oniontato</title>");
        try res.expectHeader("Cache-Control", "no-cache");
        try expectSecurityHeaders(&res);
    }
    {
        var res = try t.get("/v1/nothing", .{});
        defer res.deinit();
        try res.expectStatus(.not_found);
        try expectSecurityHeaders(&res);
    }
    {
        var res = try t.get("/v1/ws", .{});
        defer res.deinit();
        try res.expectStatus(.upgrade_required);
    }
    {
        var res = try t.get("/healthz", .{});
        defer res.deinit();
        try res.expectStatus(.ok);
        try expectSecurityHeaders(&res);
    }
}

test "web: HSTS when the public origin is https; no web dir serves the API alone" {
    var env: Env = undefined;
    try env.init(.{ .public_origin = "https://chat.example.com" });
    defer env.deinit();
    try std.testing.expect(env.state.web_dir == null);
    var t = try anole.testing.client(&env.app);
    defer t.deinit();
    {
        var res = try t.get("/healthz", .{});
        defer res.deinit();
        try res.expectStatus(.ok);
        try res.expectHeader("Strict-Transport-Security", m.web.hsts);
        try expectSecurityHeaders(&res);
    }
    {
        var res = try t.get("/somewhere", .{});
        defer res.deinit();
        try res.expectStatus(.not_found);
    }
}

test "the bootstrap invite is made only while there are no users" {
    var env: Env = undefined;
    try env.init(.{});
    defer env.deinit();
    var arena: std.heap.ArenaAllocator = .init(alloc);
    defer arena.deinit();
    var cx: anole.db.Ctx = .{ .io = env.io(), .arena = arena.allocator() };
    try std.testing.expectEqual(@as(i64, 1), try env.state.db.one(i64, &cx, "SELECT count(*) FROM invites WHERE created_by IS NULL", .{}));
    // As if a user existed: no new one.
    _ = try env.state.db.exec(&cx, "INSERT INTO users (id, username, account_key, display_name, created_at, updated_at) VALUES (?, 'x', ?, 'X', 0, 0)", .{ anole.sqlite.Blob{ .data = &@as([16]u8, @splat(1)) }, anole.sqlite.Blob{ .data = &@as([32]u8, @splat(2)) } });
    try std.testing.expect(try m.invites.bootstrap(env.state.db, &cx, env.io(), 0) == null);
}
