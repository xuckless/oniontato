//! Typed settings, from `.env` in development and the environment otherwise
//! (`anole.config`). Nothing here is secret.
const std = @import("std");
const anole = @import("anole");

pub const Config = struct {
    /// scheme://host[:port], no trailing slash. Signatures are bound to it,
    /// and a browser's `Origin` must equal it.
    public_origin: []const u8 = "http://localhost:3000",
    /// What `listen` binds: ":3000", "127.0.0.1:3000".
    listen: []const u8 = ":3000",
    database_path: []const u8 = "data/oniontato.db",
    /// The Flutter web build, served at / when the directory exists.
    web_dir: []const u8 = "../app/build/web",
    session_ttl_hours: u32 = 24,
};

pub fn load(init: std.process.Init) !Config {
    const cfg = try anole.config.load(Config, init, .{});
    try check(cfg);
    return cfg;
}

pub fn check(cfg: Config) !void {
    const o = cfg.public_origin;
    const host = if (std.mem.startsWith(u8, o, "https://"))
        o["https://".len..]
    else if (std.mem.startsWith(u8, o, "http://"))
        o["http://".len..]
    else
        "";
    const ok = host.len > 0 and std.mem.indexOfAny(u8, host, "/?# ") == null;
    if (!ok) {
        std.log.err("PUBLIC_ORIGIN must be scheme://host[:port] with no path or trailing slash", .{});
        return error.InvalidConfig;
    }
    if (cfg.session_ttl_hours == 0) {
        std.log.err("SESSION_TTL_HOURS must be at least 1", .{});
        return error.InvalidConfig;
    }
}

pub fn isHttps(cfg: Config) bool {
    return std.mem.startsWith(u8, cfg.public_origin, "https://");
}
