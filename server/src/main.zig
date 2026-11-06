//! Oniontato's server: accounts, devices and linking over one WebSocket
//! (protobuf frames, see ../protocol), and the web app on the same origin.
//!
//!   zig build run          # http://localhost:3000 (copy .env.example to .env)
//!   zig build test         # in-memory database, real WebSocket clients
const std = @import("std");
const anole = @import("anole");
pub const pb = @import("pb");
pub const config = @import("config.zig");
pub const db = @import("db.zig");
pub const conn = @import("conn.zig");
pub const auth = @import("auth.zig");
pub const web = @import("web.zig");
pub const migrations = @import("migrations.zig");
pub const invites = @import("handlers/invites.zig");
pub const link = @import("handlers/link.zig");

/// Keeps the runtime's per-thread lines out of a Debug build.
pub const std_options = anole.std_options;
// A panic is logged (message and stack trace) before the process aborts.
pub const panic = anole.panic;

pub const Limits = struct {
    /// RegisterRequest, per client address.
    register: anole.ratelimit.Policy = .{ .limit = 10, .window = .fromSeconds(3600) },
    /// LinkOpenRequest, per client address.
    link_open: anole.ratelimit.Policy = .{ .limit = 30, .window = .fromSeconds(3600) },
    /// SearchUsername, per account.
    search: anole.ratelimit.Policy = .{ .limit = 60, .window = .fromSeconds(60) },
};

/// The state every handler gets.
pub const App = struct {
    gpa: std.mem.Allocator,
    cfg: config.Config,
    db: *anole.sqlite.Client = undefined,
    limiter: anole.ratelimit.MemoryLimiter = undefined,
    limits: Limits = .{},
    registry: conn.Registry = .{},
    links: link.Links = .{},
    /// WEB_DIR, when it exists.
    web_dir: ?std.Io.Dir = null,
    /// Added to the clock: tests move time forward with it.
    clock_offset_ms: std.atomic.Value(i64) = .init(0),

    pub fn nowMs(self: *App, io: std.Io) i64 {
        return std.Io.Timestamp.now(io, .real).toMilliseconds() + self.clock_offset_ms.load(.monotonic);
    }

    pub fn deinit(self: *App, io: std.Io) void {
        self.registry.deinit(self.gpa);
        self.links.deinit(self.gpa);
        self.limiter.deinit();
        if (self.web_dir) |d| d.close(io);
    }
};

pub const Server = anole.Server(App);

/// After `Server.init`: the database (migrated), the limiter and WEB_DIR.
/// Returns the bootstrap invite's code when there are no users yet.
pub fn setup(app: *Server, state: *App) !?[]const u8 {
    state.db = try app.sqlite(state.cfg.database_path);
    state.limiter = .init(state.gpa, app.io(), .{});
    state.web_dir = web.openDir(app.io(), state.cfg.web_dir);
    var arena: std.heap.ArenaAllocator = .init(state.gpa);
    defer arena.deinit();
    var c: anole.db.Ctx = .{ .io = app.io(), .arena = arena.allocator() };
    _ = anole.db.migrate(state.db, &c, &migrations.all) catch |err| {
        if (anole.db.lastError(&c)) |e| std.log.err("migration failed: {s}", .{e.message});
        return err;
    };
    const code = try invites.bootstrap(state.db, &c, app.io(), state.nowMs(app.io()));
    return if (code) |s| try state.gpa.dupe(u8, s) else null;
}

/// GET /v1/ws: the one API endpoint.
fn socket(app: *App, req: *anole.Request, res: *anole.Response) !void {
    if (!anole.websocket.isUpgrade(req)) return res.fail(.upgrade_required, "this endpoint speaks WebSocket");
    // A browser must come from our own page; native clients send no Origin.
    if (req.headers.get("Origin")) |origin| {
        if (!std.mem.eql(u8, std.mem.trim(u8, origin, " \t"), app.cfg.public_origin))
            return res.fail(.forbidden, "origin not allowed");
    }
    var ws = (try anole.websocket.upgrade(req, res, .{
        // Checked above, exactly; the socket trusts no cookies anyway.
        .allowed_origins = .any,
        .max_message_size = conn.max_frame,
    })) orelse return res.fail(.bad_request, "");
    defer ws.deinit();
    try conn.serve(app, &ws, req);
}

/// Apart from `main` so that the tests serve the same routes.
pub fn routes(app: *Server, state: *App) void {
    app.use(web.middleware);
    _ = app.health(.{}); // /healthz and /readyz
    app.get("/v1/ws", socket);
    if (state.web_dir) |dir| app.static("/", dir, .{});
}

pub fn main(init: std.process.Init) !void {
    const cfg = try config.load(init);
    var state: App = .{ .gpa = init.gpa, .cfg = cfg };
    var app = try Server.init(init.gpa, .{}, &state);
    defer app.deinit();
    defer state.deinit(app.io());
    if (std.fs.path.dirname(cfg.database_path)) |dir|
        std.Io.Dir.cwd().createDirPath(app.io(), dir) catch |err| {
            std.log.err("cannot create {s}: {t}", .{ dir, err });
            return err;
        };
    if (try setup(&app, &state)) |code| init.gpa.free(code);
    if (state.web_dir == null) std.log.info("no web build at {s}: serving the API only", .{cfg.web_dir});
    app.use(anole.observe.AccessLog.init(.{}));
    routes(&app, &state);
    try app.listen(cfg.listen);
}
