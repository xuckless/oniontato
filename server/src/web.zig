//! The Flutter web build, served from WEB_DIR at / on the same origin as
//! the API, and the security headers every response carries.
const std = @import("std");
const anole = @import("anole");
const App = @import("main.zig").App;
const config = @import("config.zig");

/// The page's Content-Security-Policy: one place to tune it.
pub const csp = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; " ++
    "img-src 'self' data: blob:; connect-src 'self'; worker-src 'self' blob:; frame-ancestors 'none'; " ++
    "base-uri 'self'; object-src 'none'";

pub const hsts = "max-age=31536000; includeSubDomains";
const cache_immutable = "public, max-age=31536000, immutable";
const cache_revalidate = "no-cache";

/// Opens WEB_DIR when it exists (null otherwise: the API runs alone).
pub fn openDir(io: std.Io, path: []const u8) ?std.Io.Dir {
    const dir = std.Io.Dir.cwd().openDir(io, path, .{}) catch return null;
    return dir;
}

fn pathOf(req: *const anole.Request) []const u8 {
    const url = req.url;
    return url[0 .. std.mem.indexOfAny(u8, url, "?#") orelse url.len];
}

/// The API's own paths, which never fall back to the page.
fn isApi(path: []const u8) bool {
    return std.mem.eql(u8, path, "/v1") or std.mem.startsWith(u8, path, "/v1/") or
        std.mem.eql(u8, path, "/healthz") or std.mem.eql(u8, path, "/readyz");
}

/// A file name with a content hash in it (`main.3f2a9c1b.js`,
/// `chunk-0123abcd.wasm`): a segment of 8 or more hex digits.
pub fn isHashed(path: []const u8) bool {
    const base = path[(std.mem.lastIndexOfScalar(u8, path, '/') orelse return false) + 1 ..];
    var it = std.mem.tokenizeAny(u8, base, ".-_");
    while (it.next()) |seg| {
        if (seg.len < 8) continue;
        for (seg) |ch| {
            if (!std.ascii.isHex(ch)) break;
        } else return true;
    }
    return false;
}

/// Global middleware: security headers on every response, cache headers
/// on the page's files, and the SPA fallback (an unknown non-API GET gets
/// index.html).
pub fn middleware(app: *App, req: *anole.Request, res: *anole.Response, next: anole.Next) !void {
    try res.header("Cross-Origin-Opener-Policy", "same-origin");
    try res.header("Cross-Origin-Embedder-Policy", "require-corp");
    try res.header("Content-Security-Policy", csp);
    try res.header("X-Content-Type-Options", "nosniff");
    try res.header("Referrer-Policy", "no-referrer");
    if (config.isHttps(app.cfg)) try res.header("Strict-Transport-Security", hsts);

    const path = pathOf(req);
    const page = app.web_dir != null and !isApi(path) and (req.method == .get or req.method == .head);
    if (page) try res.header("Cache-Control", if (isHashed(path)) cache_immutable else cache_revalidate);

    next.call() catch |err| {
        if (page and err == error.NotFound) return index(app, res);
        return err;
    };
    if (page and res.status == .not_found) return index(app, res);
}

fn index(app: *App, res: *anole.Response) !void {
    // Whatever the 404 wrote goes.
    try res.resetBody();
    res.status = .ok;
    try res.header("Cache-Control", cache_revalidate);
    _ = res.sendFile(app.web_dir.?, "index.html", .{}) catch |err| switch (err) {
        error.FileNotFound => return error.NotFound,
        else => |e| return e,
    };
    res.content_type = .html;
}
