# Windows resolves no name under "localhost" by itself, as Linux and macOS do. These are the ones tests/e2e looks up.
# CI runs this; on a Windows computer of your own, run it once as administrator.
$names = 'relay', 'home.relay', 'old', 'new', 'releases', 'quick', 'box', 'moved'
$names | ForEach-Object { "127.0.0.1 $_.localhost" } | Add-Content "$env:SystemRoot\System32\drivers\etc\hosts"
