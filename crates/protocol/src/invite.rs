//! The two forms of an invite link. Both end in the same code: base64url of an `InviteLink`.

/// Where the project's pages are: GitHub Pages now, a domain later.
pub const SITE: &str = "https://xuckless.github.io/oniontato/";
/// Whether those pages are there. Until they are, apps offer only the `oniontato://` form.
pub const SITE_IS_UP: bool = false;

/// What opens the app.
pub const APP: &str = "oniontato://join/";
/// What follows [`SITE`] in the form for somebody without the app. The code comes after the `#`, which a browser
/// keeps to itself.
const PAGE: &str = "join/#";

/// The code of an invite link of either form.
pub fn code(link: &str) -> Option<&str> {
    let link = link.trim();
    link.strip_prefix(APP)
        .or_else(|| link.strip_prefix(SITE)?.strip_prefix(PAGE))
}

/// The same invite as a link to the invite page. None: that is not an invite link.
pub fn web(link: &str) -> Option<String> {
    code(link).map(|code| format!("{SITE}{PAGE}{code}"))
}
